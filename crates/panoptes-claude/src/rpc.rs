//! One `claude -p` child process and its LF-framed stream JSON.
//!
//! Claude Code's stream input is a conversation, not a command protocol: a
//! prompt is written as a user message and everything else the process has to
//! say arrives as records. The only exchange with an answer is the interrupt,
//! which the CLI acknowledges with a `control_response` naming its request id.

use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Context;
use panoptes_harness::{EventSink, HarnessError, HarnessEvent};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{Mutex, mpsc, oneshot, watch};

use crate::locate::ClaudeInstall;
use crate::map::EventMapper;

/// How long the CLI gets to answer an interrupt.
const INTERRUPT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long the CLI gets to exit after stdin closes before it is killed.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(3);
/// How long output still in the pipe is read after the process has exited.
const DRAIN_AFTER_EXIT: Duration = Duration::from_millis(500);
const STDERR_TAIL: usize = 4096;

/// Claude Code's tools that only read the workspace. A read-only session may
/// not have the others: `Bash`, `Edit` and `Write` all change files.
const READ_ONLY_DISALLOWED: &str = "Bash,Edit,Write,MultiEdit,NotebookEdit";

/// The requests waiting for their `control_response`, by request id. `None`
/// once the process's stdout has closed: no answer can arrive after that.
type Pending = Arc<Mutex<Option<HashMap<String, oneshot::Sender<Value>>>>>;

/// `None` while the process runs; `Some(code)` once it has exited, where
/// `code` is `None` if it was ended by a signal.
type ExitState = Option<Option<i32>>;

/// The CLI's stdin as a channel: `Some` while it is open. Dropping the sender
/// in it closes stdin, the CLI's signal to shut down.
type StdIn = Arc<std::sync::Mutex<Option<mpsc::UnboundedSender<Vec<u8>>>>>;

/// Whether the process starts a conversation or continues one.
pub struct SessionStart<'a> {
    pub id: &'a str,
    pub resume: bool,
}

/// What the process needs to start.
pub struct Spawn<'a> {
    pub install: &'a ClaudeInstall,
    pub cwd: &'a Path,
    pub session: SessionStart<'a>,
    pub read_only: bool,
    pub instructions: Option<&'a str>,
    pub events: EventSink,
    pub mapper: EventMapper,
}

pub struct RpcProcess {
    /// Dropping the sender closes the CLI's stdin. Holding the cell rather
    /// than the sender keeps that close possible from anywhere.
    stdin: StdIn,
    pending: Pending,
    next_id: AtomicU64,
    /// Sending (or dropping) this kills the process.
    kill: std::sync::Mutex<Option<oneshot::Sender<()>>>,
    exit: watch::Receiver<ExitState>,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn encode(record: &Value) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(record).expect("JSON values always serialize");
    bytes.push(b'\n');
    bytes
}

async fn wait_for_exit(exit: &mut watch::Receiver<ExitState>, limit: Duration) -> ExitState {
    match tokio::time::timeout(limit, exit.wait_for(Option::is_some)).await {
        Ok(Ok(state)) => *state,
        _ => None,
    }
}

impl RpcProcess {
    pub fn spawn(request: Spawn<'_>) -> anyhow::Result<Self> {
        let Spawn {
            install,
            cwd,
            session,
            read_only,
            instructions,
            events,
            mapper,
        } = request;
        let mut command = Command::new(&install.program);
        // The recorded invocation. `--verbose` is what `--print` requires for
        // stream JSON, `--include-partial-messages` is what produces the text
        // deltas, and `--replay-user-messages` is what gives a prompt the id
        // its session row has.
        command.args([
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--replay-user-messages",
        ]);
        if session.resume {
            command.args(["--resume", session.id]);
        } else {
            // Pre-assigning the id names the session file before the first
            // turn, which is what lets the adapter report a locator and read
            // history from the start.
            command.args(["--session-id", session.id]);
        }
        if read_only {
            command.args(["--disallowed-tools", READ_ONLY_DISALLOWED]);
        }
        if let Some(instructions) = instructions {
            command.args(["--append-system-prompt", instructions]);
        }
        // The model is the user's own choice in Claude Code's settings, so
        // this adapter never names one.
        let mut child = command
            .current_dir(cwd)
            .env("PATH", &install.path_env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("Could not start {}", install.program.display()))?;

        let mut stdin = child.stdin.take().context("claude stdin")?;
        let stdout = child.stdout.take().context("claude stdout")?;
        let mut stderr = child.stderr.take().context("claude stderr")?;

        let (stdin_tx, mut stdin_rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let stdin_cell = Arc::new(std::sync::Mutex::new(Some(stdin_tx)));
        tokio::spawn(async move {
            while let Some(record) = stdin_rx.recv().await {
                if stdin.write_all(&record).await.is_err() || stdin.flush().await.is_err() {
                    break;
                }
            }
        });

        let (kill_tx, kill_rx) = oneshot::channel::<()>();
        let (exit_tx, exit_rx) = watch::channel::<ExitState>(None);
        tokio::spawn(async move {
            let status = tokio::select! {
                status = child.wait() => status,
                _ = kill_rx => {
                    let _ = child.start_kill();
                    child.wait().await
                }
            };
            let _ = exit_tx.send(Some(status.ok().and_then(|status| status.code())));
        });

        let stderr_tail = Arc::new(std::sync::Mutex::new(String::new()));
        let stderr_done = {
            let stderr_tail = stderr_tail.clone();
            tokio::spawn(async move {
                let mut buffer = [0u8; 4096];
                while let Ok(read) = stderr.read(&mut buffer).await {
                    if read == 0 {
                        break;
                    }
                    let mut tail = stderr_tail.lock().unwrap();
                    tail.push_str(&String::from_utf8_lossy(&buffer[..read]));
                    if tail.len() > STDERR_TAIL {
                        let mut cut = tail.len() - STDERR_TAIL;
                        while !tail.is_char_boundary(cut) {
                            cut += 1;
                        }
                        tail.drain(..cut);
                    }
                }
            })
        };

        let pending: Pending = Arc::new(Mutex::new(Some(HashMap::new())));
        {
            let pending = pending.clone();
            let mut exit = exit_rx.clone();
            let mut exited = exit_rx.clone();
            tokio::spawn(async move {
                // Stdout normally closes when the CLI exits. A tool process
                // that inherited the pipe can hold it open, so the exit also
                // ends the reading, after a moment to drain what is left.
                tokio::select! {
                    () = read_stdout(stdout, &pending, &events, mapper) => {}
                    () = async {
                        let _ = exited.wait_for(Option::is_some).await;
                        tokio::time::sleep(DRAIN_AFTER_EXIT).await;
                    } => {}
                }
                // The CLI is gone or going. Dropping the waiters fails every
                // outstanding request.
                pending.lock().await.take();
                let code = wait_for_exit(&mut exit, SHUTDOWN_GRACE).await.flatten();
                let _ = tokio::time::timeout(Duration::from_secs(1), stderr_done).await;
                let stderr_tail = stderr_tail.lock().unwrap().clone();
                let _ = events.send(HarnessEvent::Exited { code, stderr_tail });
            });
        }

        Ok(Self {
            stdin: stdin_cell,
            pending,
            next_id: AtomicU64::new(1),
            kill: std::sync::Mutex::new(Some(kill_tx)),
            exit: exit_rx,
        })
    }

    async fn forget(&self, id: &str) {
        if let Some(pending) = self.pending.lock().await.as_mut() {
            pending.remove(id);
        }
    }

    /// Writes one record to the CLI. Returns `false` once stdin is closed.
    fn write(&self, record: &Value) -> bool {
        self.stdin
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|stdin| stdin.send(encode(record)).is_ok())
    }

    /// Writes a prompt. There is no answer to wait for: the turn's records
    /// arrive on the stream. `NotRunning` means the process is gone, so the
    /// prompt certainly was not sent.
    pub async fn prompt(&self, record: &Value) -> anyhow::Result<()> {
        if self.pending.lock().await.is_none() {
            return Err(not_running());
        }
        if self.write(record) {
            Ok(())
        } else {
            Err(not_running())
        }
    }

    /// Asks the CLI to stop the turn in flight. It answers with the request
    /// id, and the turn then ends as aborted.
    pub async fn interrupt(&self) -> anyhow::Result<()> {
        let id = format!("panoptes-{}", self.next_id.fetch_add(1, Ordering::Relaxed));
        let (tx, rx) = oneshot::channel();
        match self.pending.lock().await.as_mut() {
            Some(pending) => pending.insert(id.clone(), tx),
            None => return Err(not_running()),
        };
        let request = json!({
            "type": "control_request", "request_id": id, "request": {"subtype": "interrupt"},
        });
        if !self.write(&request) {
            self.forget(&id).await;
            return Err(not_running());
        }
        match tokio::time::timeout(INTERRUPT_TIMEOUT, rx).await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(_)) => Err(HarnessError::exited(
                "Claude Code exited before answering the interrupt",
            )
            .into()),
            Err(_) => {
                self.forget(&id).await;
                Err(
                    HarnessError::timed_out("Claude Code did not answer the interrupt in time")
                        .into(),
                )
            }
        }
    }

    /// Closes stdin and gives the CLI a moment to exit cleanly before killing
    /// it. An aborted session exits 1, as recorded: that is the CLI's own
    /// report of the interrupted turn, not a failed shutdown.
    pub async fn shutdown(&self) {
        self.stdin.lock().unwrap().take();
        let mut exit = self.exit.clone();
        if wait_for_exit(&mut exit, SHUTDOWN_GRACE).await.is_none() {
            if let Some(kill) = self.kill.lock().unwrap().take() {
                let _ = kill.send(());
            }
            wait_for_exit(&mut exit, SHUTDOWN_GRACE).await;
        }
    }
}

fn not_running() -> anyhow::Error {
    HarnessError::not_running("Claude Code is not running").into()
}

async fn read_stdout(
    stdout: tokio::process::ChildStdout,
    pending: &Pending,
    events: &EventSink,
    mut mapper: EventMapper,
) {
    // Split strictly on LF bytes: U+2028 and U+2029 are valid inside JSON
    // strings and must not end a record.
    let mut stdout = BufReader::new(stdout);
    let mut line = Vec::new();
    loop {
        line.clear();
        match stdout.read_until(b'\n', &mut line).await {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let record = line.strip_suffix(b"\n").unwrap_or(&line);
        let record = record.strip_suffix(b"\r").unwrap_or(record);
        let Ok(record) = serde_json::from_slice::<Value>(record) else {
            continue;
        };
        if record["type"] == "control_response" {
            if let Some(id) = record["response"]["request_id"].as_str()
                && let Some(waiter) = pending.lock().await.as_mut().and_then(|p| p.remove(id))
            {
                let _ = waiter.send(record);
            }
            continue;
        }
        for event in mapper.map(record, now_ms()) {
            let _ = events.send(event);
        }
    }
}
