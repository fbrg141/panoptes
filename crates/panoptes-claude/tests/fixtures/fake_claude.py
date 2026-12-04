#!/usr/bin/env python3
"""A stand-in for `claude -p --input-format stream-json --output-format
stream-json` that replays the recorded transcripts in `fixtures/`.

Every record it writes comes from a recording, except the three replies at the
end of the list below: the adapter has behaviour of its own (which flags it
passes, what it sends for images, what it does with a process that dies) that
no recording covers, and those prompts report it.

Prompts select behaviour by their exact text:

  "Reply with exactly: hello from the probe"
      replays `stream_text.jsonl`
  "Read hello.txt in the current directory and reply with its exact contents, nothing else."
      replays `tool_read.jsonl`
  "Now reply with exactly: second"
      replays `resume.jsonl`
  "Count slowly from 1 to 200, one number per line, and write a short sentence
   about each number. Do not use any tools."
      replays `interrupt.jsonl`, answering the adapter's interrupt with its own
      request id
  "argv"     replies with the flags it was started with, and a note per flag
             the adapter must not pass
  "images"   replies with the content blocks it was given
  "crash"    writes to stderr and exits 7 before answering
  other      replies with "echo: <prompt>" in the recorded shapes

The session file: Claude Code files a session under
`~/.claude/projects/<encoded cwd>/<id>.jsonl`. A stand-in cannot write to the
user's real folder, so it writes `<cwd>/.claude-fake-projects/...`, and the
tests point the adapter's projects folder there.
"""

import json
import os
import re
import sys

FIXTURES = os.path.dirname(os.path.abspath(__file__))
PROJECTS = ".claude-fake-projects"


def argument(name):
    return sys.argv[sys.argv.index(name) + 1] if name in sys.argv else None


resume = argument("--resume")
session_id = argument("--session-id") or resume
if session_id is None:
    sys.stderr.write("fake claude: no --session-id or --resume\n")
    sys.exit(9)

CWD = os.path.realpath(os.getcwd())
SESSION_FILE = os.path.join(
    CWD, PROJECTS, re.sub(r"[^A-Za-z0-9]", "-", CWD), session_id + ".jsonl"
)

if resume is not None and not os.path.exists(SESSION_FILE):
    sys.stderr.write(f"fake claude: nothing to resume at {SESSION_FILE}\n")
    sys.exit(9)

counter = 0
aborted = False


def send(record):
    sys.stdout.write(json.dumps(record, ensure_ascii=False) + "\n")
    sys.stdout.flush()


def next_uuid():
    global counter
    counter += 1
    return f"00000000-0000-4000-8000-{counter:012d}"


def stamp():
    global counter
    counter += 1
    return "2026-01-01T00:00:{:02}.{:03}Z".format(counter // 100, counter % 100)


def transcript(name):
    with open(os.path.join(FIXTURES, name), encoding="utf-8") as handle:
        return [json.loads(line) for line in handle if line.strip()]


HISTORY = []


def history_rows():
    if not HISTORY:
        HISTORY.extend(transcript("history.jsonl"))
    return HISTORY


def stream_event(event):
    return {
        "type": "stream_event",
        "event": event,
        "session_id": session_id,
        "parent_tool_use_id": None,
        "uuid": next_uuid(),
        "api_message_id": event.get("message", {}).get("id"),
    }


def derived_rows(records):
    """Rows for a transcript whose stored file CC0 did not record.

    The row shape is the recorded one and the ids are the stream's own, so the
    adapter's live and stored paths name the same messages. `stream_text.jsonl`
    is the case: the recording kept its stream but not its session file.
    """
    stops = {}
    for record in records:
        if record.get("type") == "stream_event":
            event = record.get("event", {})
            if event.get("type") == "message_delta":
                stops[record.get("api_message_id")] = event.get("delta", {}).get("stop_reason")
    rows = []
    for record in records:
        if record.get("parent_tool_use_id") is not None or not record.get("uuid"):
            continue
        kind = record.get("type")
        if kind == "assistant":
            message = dict(record["message"])
            message["stop_reason"] = stops.get(message.get("id"))
            rows.append(
                {
                    "type": "assistant",
                    "sessionId": session_id,
                    "cwd": CWD,
                    "uuid": record["uuid"],
                    "timestamp": record.get("timestamp"),
                    "message": message,
                }
            )
        elif kind == "user":
            rows.append(
                {
                    "type": "user",
                    "sessionId": session_id,
                    "cwd": CWD,
                    "uuid": record["uuid"],
                    "timestamp": record.get("timestamp"),
                    "message": record["message"],
                }
            )
    return rows


def session_rows(records):
    """The rows this turn leaves in the session file.

    Where CC0 recorded the stored file (`history.jsonl`), the recorded rows are
    used as they are, including the bookkeeping rows the adapter has to skip.
    """
    recorded = history_rows()
    uuids = {record.get("uuid") for record in records if record.get("uuid")}
    last = max(
        (index for index, row in enumerate(recorded) if row.get("uuid") in uuids),
        default=-1,
    )
    if last < 0:
        return derived_rows(records)
    selected = []
    for index, row in enumerate(recorded):
        kind = row.get("type")
        if kind in ("user", "assistant"):
            if row.get("uuid") in uuids:
                selected.append(row)
        elif index < last:
            # Attachments and prompt markers, to exercise the adapter skipping
            # what is not conversation.
            selected.append(row)
    return selected


def write_rows(records):
    """The turn's rows, appended before the result as the real CLI writes them
    while the turn runs. Compact JSON, as Claude Code writes its session."""
    rows = session_rows(records)
    os.makedirs(os.path.dirname(SESSION_FILE), exist_ok=True)
    with open(SESSION_FILE, "a", encoding="utf-8") as handle:
        for row in rows:
            row = dict(row)
            row["sessionId"] = session_id
            if "cwd" in row:
                row["cwd"] = CWD
            handle.write(json.dumps(row, separators=(",", ":")) + "\n")


def answer_interrupt():
    line = sys.stdin.readline()
    if not line:
        sys.stderr.write("fake claude: stdin closed before the interrupt\n")
        sys.exit(9)
    request = json.loads(line)
    if request.get("type") != "control_request":
        sys.stderr.write("fake claude: expected a control_request\n")
        sys.exit(9)
    if request.get("request", {}).get("subtype") != "interrupt":
        sys.stderr.write("fake claude: expected an interrupt\n")
        sys.exit(9)
    # The recorded answer, with the adapter's own request id.
    send(
        {
            "type": "control_response",
            "response": {
                "subtype": "success",
                "request_id": request["request_id"],
                "response": {"still_queued": []},
            },
        }
    )


def play(name):
    """Replays one recorded transcript, as this session."""
    global aborted
    rows = transcript(name)
    for row in rows:
        if "session_id" in row:
            row["session_id"] = session_id
        if row.get("type") == "control_response":
            answer_interrupt()
            continue
        if row.get("type") == "result":
            # The rows are on disk before the turn settles, as the real CLI
            # writes them while the turn runs.
            write_rows(rows)
            if row.get("terminal_reason") == "aborted_streaming":
                aborted = True
        send(row)


def describe(content):
    parts = []
    for block in content:
        kind = block.get("type")
        if kind == "image":
            parts.append("image:" + str(block.get("source", {}).get("media_type")))
        else:
            parts.append(str(kind))
    return ",".join(parts)


def echo(prompt, content, reply):
    """One turn in the recorded shapes, for a prompt no recording has."""
    send(
        {
            "type": "system",
            "subtype": "init",
            "cwd": CWD,
            "session_id": session_id,
            "tools": ["Bash", "Edit", "Read", "Write"],
            "mcp_servers": [],
            "model": "claude-test-model",
            "permissionMode": "default",
            "claude_code_version": "2.1.332",
            "uuid": next_uuid(),
        }
    )
    send(
        {
            "type": "system",
            "subtype": "status",
            "status": "requesting",
            "session_id": session_id,
            "uuid": next_uuid(),
        }
    )
    prompt_uuid = next_uuid()
    send(
        {
            "type": "user",
            "session_id": session_id,
            "parent_tool_use_id": None,
            "uuid": prompt_uuid,
            "timestamp": stamp(),
            "isReplay": True,
            "message": {"role": "user", "content": content},
        }
    )
    message_id = "msg_echo_" + next_uuid()[-12:]
    send(
        stream_event(
            {
                "type": "message_start",
                "message": {
                    "id": message_id,
                    "role": "assistant",
                    "model": "claude-test-model",
                    "content": [],
                    "usage": {"input_tokens": 10, "output_tokens": 20},
                },
            }
        )
    )
    send(
        stream_event(
            {
                "type": "content_block_start",
                "index": 0,
                "content_block": {"type": "text", "text": ""},
            }
        )
    )
    send(
        stream_event(
            {
                "type": "content_block_delta",
                "index": 0,
                "delta": {"type": "text_delta", "text": reply},
            }
        )
    )
    reply_uuid = next_uuid()
    reply_time = stamp()
    send(
        {
            "type": "assistant",
            "session_id": session_id,
            "parent_tool_use_id": None,
            "uuid": reply_uuid,
            "timestamp": reply_time,
            "request_id": "req_fake",
            "message": {
                "id": message_id,
                "role": "assistant",
                "model": "claude-test-model",
                "content": [{"type": "text", "text": reply}],
                "stop_reason": None,
                "usage": {"input_tokens": 10, "output_tokens": 20},
            },
        }
    )
    send(stream_event({"type": "content_block_stop", "index": 0}))
    send(
        stream_event(
            {
                "type": "message_delta",
                "delta": {"stop_reason": "end_turn", "stop_sequence": None},
                "usage": {"input_tokens": 10, "output_tokens": 20},
            }
        )
    )
    send(stream_event({"type": "message_stop"}))
    turn_rows = [
        {
            "type": "user",
            "sessionId": session_id,
            "cwd": CWD,
            "uuid": prompt_uuid,
            "timestamp": "2026-01-01T00:00:00.000Z",
            "message": {"role": "user", "content": content},
        },
        {
            "type": "assistant",
            "sessionId": session_id,
            "cwd": CWD,
            "uuid": reply_uuid,
            "timestamp": reply_time,
            "apiBlockIndex": 0,
            "message": {
                "id": message_id,
                "role": "assistant",
                "model": "claude-test-model",
                "content": [{"type": "text", "text": reply}],
                "stop_reason": "end_turn",
                "usage": {"input_tokens": 10, "output_tokens": 20},
            },
        },
    ]
    os.makedirs(os.path.dirname(SESSION_FILE), exist_ok=True)
    with open(SESSION_FILE, "a", encoding="utf-8") as handle:
        for row in turn_rows:
            handle.write(json.dumps(row, separators=(",", ":")) + "\n")
    send(
        {
            "type": "result",
            "subtype": "success",
            "is_error": False,
            "terminal_reason": "completed",
            "stop_reason": "end_turn",
            "result": reply,
            "session_id": session_id,
            "uuid": next_uuid(),
            "begun_message_ids": [message_id],
            "permission_denials": [],
            "usage": {"input_tokens": 10, "output_tokens": 20},
            "result_index": 0,
            "num_turns": 1,
        }
    )


def answer(prompt, content):
    if prompt.startswith("Reply with exactly: hello from the probe"):
        play("stream_text.jsonl")
    elif prompt.startswith("Read hello.txt in the current directory"):
        play("tool_read.jsonl")
    elif prompt.startswith("Now reply with exactly: second"):
        play("resume.jsonl")
    elif prompt.startswith("Count slowly from 1 to 200"):
        play("interrupt.jsonl")
    elif prompt == "argv":
        echo(prompt, content, "flags=" + " ".join(sys.argv[1:]))
    elif prompt == "images":
        echo(prompt, content, "blocks=" + describe(content))
    elif prompt == "crash":
        sys.stderr.write("fake claude crashed\n")
        sys.stderr.flush()
        sys.exit(7)
    else:
        echo(prompt, content, f"echo: {prompt}")


while True:
    line = sys.stdin.readline()
    if not line:
        break
    command = json.loads(line)
    if command.get("type") == "control_request":
        # An interrupt that arrives while no turn runs: answer it and wait.
        send(
            {
                "type": "control_response",
                "response": {
                    "subtype": "success",
                    "request_id": command.get("request_id"),
                    "response": {"still_queued": []},
                },
            }
        )
        continue
    if command.get("type") != "user":
        continue
    message = command.get("message", {})
    content = message.get("content", [])
    if isinstance(content, str):
        content = [{"type": "text", "text": content}]
    text = "".join(
        block.get("text", "") for block in content if isinstance(block, dict)
    )
    answer(text, content)

sys.exit(1 if aborted else 0)
