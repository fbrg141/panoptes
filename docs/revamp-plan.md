# Revamp execution board

The task board for the current direction, [Focus on a Pi-based multi-repo,
multi-agent cockpit](decisions.md#focus-on-a-pi-based-multi-repo-multi-agent-cockpit).
Everything here is decided: the board holds tasks, not questions. Durable
behaviour moves to [domain-model.md](domain-model.md) as it lands, and this
file is deleted when the board is empty. Issue status and milestones stay in
GitHub; this file is the swarm's working agreement, not an issue tracker.

## Swarm protocol

| Role | Model | Owns |
|---|---|---|
| Orchestrator | Kimi | This board: picks and chops tasks, delegates, merges, pushes, ticks boxes. Never implements. |
| Implementer | DeepSeek Flash | One task at a time in its own subagent: code, tests, `sh scripts/check.sh`. |
| Reviewer | GLM | One review subagent per finished task, before the push. |

- **One implementer task in flight at a time.** Branch protection is off and
  work lands straight on main, so a second concurrent writer has no branch to
  protect it.
- **The loop:** orchestrator picks the smallest unticked task → implementer
  builds it → `sh scripts/check.sh` passes → reviewer approves against the
  task text and [AGENTS.md](../AGENTS.md) → orchestrator pushes to main and
  ticks the box in the same push. `sh scripts/smoke.sh` after any
  `panoptes-pi` or `panoptes-claude` change.
- **Chopped small.** A task whose diff grows past roughly 300 changed lines
  goes back on the board, split into two or more.
- **No open decisions.** A task that seems to need one is stopped and brought
  back to the owner with the question written down.
- The rules that gate every diff are [AGENTS.md](../AGENTS.md): harness
  details stay in adapters, the event model is the contract, style only
  through the design system, schema changes are appended migrations, a
  feature flag's name never changes, status words are exactly Running,
  Waiting, Failed and Done.

## Phase 0 — fresh start (done)

- [x] Direction narrowed and recorded: [decisions.md](decisions.md), [bets.md](bets.md),
  [domain-model.md](domain-model.md), [AGENTS.md](../AGENTS.md).
- [x] PR #360 (compatible dependency group) merged.
- [x] `serde_json` ≥ 1.0.157 for RUSTSEC-2026-0649 and RUSTSEC-2026-0650;
  no other vulnerable crates in the lock.
- [x] Branches whose content is on main deleted, local and remote; worktree
  lanes under `~/Panoptes/lanes` left alone.
- [x] CI green on main.

## Phase 1 — graduate recovery

The checkpoint and undo machinery is built; this phase makes it the default.

1. [x] Graduate `turn_undo`: flip the compiled default on, refresh the Labs
   copy, update [domain-model.md](domain-model.md), and test the graduated
   default resolves without a row.
2. [x] Answer #383 and #384 from the `panoptes-claude` fixtures: prove or
   disprove a read-only session's write paths, and a control request's wait
   behaviour, and record the findings on the issues. Docs only.
3. [x] Spike the agent rewind tool, half a day, written answer on this board:
   how Pi exposes a client tool through RPC (an extension shipped with
   Panoptes, if the RPC has no tool registration), and name the choice in
   task 4's notes.

   **Answer: RPC registers no tools; ship an extension and serve it over the
   extension-UI channel.** Pi 1.8.0's RPC has no command that registers a
   tool. `docs/rpc.md` names four record families (stdin command, stdout
   response, session event, extension-UI record) and `docs/rpc-commands.md`
   lists every command; `dist/modes/rpc/rpc-types.d.ts` (`RpcCommand`, line
   14) agrees. The model's tools come from Pi itself: the built-ins, `--tools`,
   and what loaded extensions add with `pi.registerTool()`. The only
   extension-to-host protocol channel for a request and its answer is the
   extension-UI subprotocol
   (`docs/rpc-extension-ui.md`): `select`, `confirm`, `input` and `editor` emit
   an `extension_ui_request` and block for an `extension_ui_response` with the
   same `id`; `setStatus`, `notify` and the rest are one-way. Panoptes already
   ships extension files per session (`crates/panoptes-pi/src/approvals.js`,
   `controls.js`), so the route is one more, `panoptes-pi/src/rewind.js`,
   written by `rpc.rs::extension()` and passed with `--extension`.

   Evidence paths are relative to the installed package root,
   `~/.pi/agent/install/releases/1.8.0/node_modules/@earendil-works/pi-coding-agent/`
   (`~/.pi/agent/bin/pi --version` → 1.8.0).

   **Message flow** (validated end to end on 1.8.0 with a throwaway probe under
   `/tmp/panoptes-spike`, run as `pi --mode rpc --no-session --tools
   agent_rewind_probe --extension /tmp/panoptes-spike/probe.js` and driven by a
   small JSONL client):

   1. `rewind.js` registers `agent_rewind` at load with `pi.registerTool()`:
      a `turn` and a short `why` parameter, a `promptSnippet`, and
      `promptGuidelines` that name the tool. It loads only for writable
      sessions, and only when `agent_rewind` is on.
   2. The model calls it. Pi emits `tool_execution_start`, runs the `tool_call`
      hooks, then `execute(toolCallId, params, signal, onUpdate, ctx)`. Whether
      a consent dialog comes first depends on the user's Pi permission
      extension asking about a `tool_call` for this tool; it is not a gate
      Panoptes owns. When it does ask, the probe confirmed it is an ordinary
      `select`: `approvals.js` tags it and Panoptes shows it through the
      existing approval path, and the tool executes only after it is allowed.
   3. `execute` calls `ctx.ui.setStatus("panoptes.rewind", toolCallId)`, then
      `ctx.ui.input("panoptes.rewind", JSON.stringify({toolCallId, params}),
      {signal, timeout})`. The tag is the dialog's `title`; the JSON is its
      `placeholder`, which is the field Pi emits an `input` dialog's text in
      (it has no `message`). Pi writes the status and then the `input`
      request. The dialog's `id` is Pi's; `toolCallId` is what ties the request
      to the model's call.
   4. `rpc.rs::read_stdout` hands the records to `EventMapper::ui_request`. A
      new branch consumes the `panoptes.rewind` tag, parses the request JSON
      from the dialog's `placeholder`, and maps the `input` to a neutral tool
      request instead of a `Question`. Without that branch the transcript
      shows a phantom dialog and nobody answers it.
   5. Core serves the request from the existing `undo::plan_revert` and
      `undo::apply_plan` machinery and answers
      `session.answer(id, Answer::ToolResult { result })`, where `result` is
      the typed neutral `ClientToolResult` (rewound counts, or a refusal with
      its reason), never raw JSON. The adapter serializes that value into the
      extension's JSON and writes an `extension_ui_response` with the same
      `id` and that JSON as its `value` to Pi's stdin with
      `RpcProcess::notify`.
   6. Pi resolves the dialog; `execute` parses the JSON and returns
      `{content: [{type: "text", text: <summary>}], details: {...}}`, or the
      same with `isError: true`. Pi emits `tool_execution_end` and the
      `toolResult` message, and the model continues.

   **Constraints the wiring must honour.**

   - A dialog asked from `session_start` cannot be answered. The RPC stdin
     reader is attached only after startup (`rpc-mode.js`, `detachInput`), so
     the answer is not read until the handler returns, and the handler waits
     for the answer. The probe's 3 s timeout fired while its immediate answer
     sat unread: the extension got `undefined`. Ask only from `execute` or a
     command, after startup.
   - `execute` has no timeout of its own, and `input` is the only dialog that
     answers with free text and takes both a `signal` and a `timeout` (`select`
     and `confirm` take both but answer with a fixed choice), so `execute`
     passes its signal and either no `timeout` or one safely above the
     service's own bound on serving the request (each worktree's plan and write
     are several `LANE_GIT_TIMEOUT` Git calls). A timeout that fires first
     makes Pi delete its pending request (`createDialogPromise`'s cleanup in
     `rpc-mode.js`), so a late answer is dropped; an abort settles the dialog
     the same way. Neither can cancel a write core has already begun: it runs
     to its end, and a partial write still keeps its restore point through
     `PartialWrite` and `record_undo`. A missing or cancelled answer must
     become an error tool result, never a hang.
   - `editor` takes neither a `timeout` nor a `signal` in RPC mode, so `input`
     is the one dialog that can carry a JSON answer and be settled by a
     deadline. `setStatus`, `notify` and `setWidget` are one-way.
   - One tag slot: map the tagged dialog only when the method is `input` and
     the title is `panoptes.rewind`, and drop the tag on any other dialog (the
     shape `ui_request` already uses for approvals). Register the tool with
     `executionMode: "sequential"` so two rewinds cannot overlap.
   - The answer is one string. Request and result travel as JSON text; keep
     both small (a turn and a why in, a short summary or an error out) and
     carry no file contents.

   **Rejected alternative.** A Unix socket or local HTTP channel between the
   extension and core would carry structured JSON without a dialog underneath,
   but it adds a transport to bind, secure and tear down per session, while the
   extension-UI channel already has framing, backpressure and request
   correlation. One tool does not justify a second transport.

   This spike changed no production code, fixture, dependency or schema; the
   probes live outside the repository.
4. [ ] `agent_rewind`: the neutral tool type in `panoptes-harness`, wired
   through `panoptes-pi` the way the spike chose, served by core's existing
   rewind plan, behind the flag. Then graduate it as in task 1.

   **Route, from task 3.** A Panoptes-shipped Pi extension registers the tool
   and serves it through the RPC extension-UI channel: a tagged `setStatus`
   followed by `ui.input`, answered with `extension_ui_response`. No new
   transport, and no RPC tool registration to wait for.

   - **Harness (`panoptes-harness`).** Add the neutral types and request:
     `ClientTool::AgentRewind` (the only variant now),
     `ClientToolRequest { id, tool_call_id, tool, input }`, carried as
     `HarnessEvent::ClientToolRequest { request }`, and the typed
     `ClientToolResult` that answers it: `Rewound { turns, worktrees, files }`
     (counts only) or `Refused { reason }`, the two things the model has to
     know. `Answer::ToolResult { result: ClientToolResult }` carries it. The
     typed value stops at the adapter, which alone writes the extension's
     JSON, so core keeps no ad hoc wire schema. `StartSession` grows
     `client_tools: Vec<ClientTool>` (empty by default), so core decides which
     tools a session gets. The model's call still streams as an ordinary
     `ToolCall` from `tool_execution_*`; `tool_call_id` ties the request to it,
     and the UI adds no tool state of its own.
   - **Adapter (`panoptes-pi`).** Add `crates/panoptes-pi/src/rewind.js`
     beside `approvals.js` and `controls.js`, written by the same `extension()`
     helper and passed with `--extension` only when `client_tools` is non-empty
     and the session is writable. Register `agent_rewind` with `turn` and `why`
     parameters, a `promptSnippet`, guidelines that name the tool, and
     `executionMode: "sequential"`; `execute` does the tag-plus-`ui.input`
     round trip and returns the JSON answer as text, or an error result. Map
     the tagged dialog in `map/dialogs.rs`, and write the answer in
     `AgentSession::answer`: `Answer::ToolResult`'s `ClientToolResult` is
     serialized there into the extension's JSON and becomes the
     `extension_ui_response`.
   - **Core.** Ask `flag_enabled(Feature::AgentRewind)` when opening the
     session and pass `client_tools` accordingly. Serve the request in the
     forwarder's event loop, giving it the rewind handle it needs as it
     already holds `turns`. Serving it keeps the session Running, not Waiting:
     a client tool request is neither a question nor an approval, so the
     status tracker never folds it into `questions`; and a reopened window's
     replay need not include it, because the tracker replays only the run's
     start and the questions and approvals still waiting, while core answers
     this request itself. The tool runs mid-run, so it cannot use
     `Service::undo_turn`, whose `refuse_live_run` rejects a live lane. Add a
     sibling rewind entry that takes the same `registry.lane_lifecycle(lane_id)`
     lock as `undo_turn`, held across planning and writing, so an archive,
     restore or delete cannot move the worktrees mid-rewind. It reuses
     `undo.rs`'s `plan_revert` (already taking several `(before, after)`
     pairs), `PlanJob`, `plan_all` and `write_all`, and the `record_undo`
     path, which must grow the kind, group and `why` the store already supports
     in `NewUndo`: one group per rewind, `UndoKind::Rewind`, the short `why`
     stored as the reason. Answer every request, refusals included. Log a
     `turnRewound` event with counts only (no paths) for the Diagnostics
     measure.
   - **Constraints.** A rewind of several turns needs the lane's settled turns
     from the target onward; the in-flight turn has no `after_tree` until
     `RunSettled`, so its changes are the plan's `current_tree` and stay, and
     may conflict. When the hosting turn settles after a rewind, its
     `after_tree` is the rewound tree, so a later single-turn undo of that
     hosting turn would put the rewound work back; task 4 must test that
     consequence. The approval is not a guaranteed gate: the user's Pi
     permission extension may ask about a `tool_call` for the tool, and when it
     does, that dialog is the ordinary approval and no second consent is
     asked; when it does not, the tool runs without one. Read-only sessions
     never load the extension. Extend `fake_pi.py` with a `rewind` prompt that
     emits the tagged status and `input`, answers it, and returns the result as
     the tool call's output, and have the smoke example start its session with
     the tool: `scripts/smoke.sh` is then the one place the real Pi proves the
     extension still loads and answers.

## Phase 2 — multi-agent visibility with Pi

Observation only; the harness keeps execution control. Builds on today's
lane structures and survives the workspace change.

5. [ ] Subagent relation as a neutral type in `panoptes-harness` (or
   `HarnessEvent::Raw` first, if the shape is unclear), mapped by the Pi
   adapter from Pi's own session records. Read-only.
6. [ ] The session tree in the sidebar: harness subagents nested under
   their parent, collapsed by default; one status optic per subtree showing
   the most urgent state in it.
7. [ ] One answers surface: each session's current activity, its pending
   approvals and its last activity in one list, with an approval answerable
   from any child's row.
8. [ ] Log the visibility events to the event log so the Revamp section
   counts them, then update the Diagnostics measures.

## Phase 3 — workspaces over several repositories

The structural change, landed after the things that fill it are proven.

9. [ ] Store: a workspace row (name, folders, per-folder read-only flag) as an
   appended migration; several repositories belong to one workspace.
10. [ ] Service: a session runs in the workspace's real checkout; a read-only
    folder refuses to open a writer at open time, never mid-run.
11. [ ] The one-writer rule: a checkout admits one live writer; a second
    session on the same repository is offered a worktree lane or waits. The
    offer is shown, never a silent move.
12. [ ] UI: the workspace switcher replaces project-scoped lanes in the
    sidebar, keeping lane semantics inside one workspace.
13. [ ] Graduate `workspaces` and rewrite the lane story in
    [domain-model.md](domain-model.md).

## Phase 4 — silent claim checks

Needs the multi-repo model: a claim is checked across every repository the
turn touched.

14. [ ] Store: per-repository check command(s) in project settings, default
    none; no command means unavailable, never passing.
15. [ ] Detection: a conservative phrase list matched against a settled
    turn's assistant messages ("tests pass", "it builds", "lint clean",
    "typecheck clean"); only what matches runs a check.
16. [ ] Runner: the repository's own command on the turn's exact snapshot
    tree, a ten-minute timeout, one in flight per repository, never blocking
    the run. A true claim shows nothing; a false one is one claim row and a
    failed optic in the window and menu bar.
17. [ ] Forwarding: one keystroke puts the failed check's output in the
    composer as a draft for the user to edit and send. Never automatic.
18. [ ] Graduate `claim_checks`, log the measures, and update
    [domain-model.md](domain-model.md).

## Parked with the direction

`lazy_forks` and `lean_look` stay dark until the direction names them;
`comment_marks` has no step. The Claude adapter stays unregistered (#380,
#381, #382) with its tests running. Panoptes-owned subagents, and any
standalone extraction, wait for the extraction gate.
