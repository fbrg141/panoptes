# Recorded Claude Code fixtures

Real headless output from Claude Code 2.1.332 on macOS, recorded for CC1's
fake harness. `scripts/check.sh` never runs the real `claude`; these files
are replayed instead.

Each `.jsonl` file is one JSON object per line, in the order the CLI wrote
it. They are sanitised, not synthesised: every event, field name, content
block and event order was observed. Identifiers, paths, model names, usage
numbers and dates were replaced with fixed values; see "Sanitising" below.

## Command

```sh
claude -p \
  --input-format stream-json \
  --output-format stream-json \
  --verbose \
  --include-partial-messages \
  --replay-user-messages \
  --model haiku
```

`--model haiku` is probe-only: Panoptes leaves the user's model choice
alone. No permission flag was passed; the user's own settings applied.
`input-format` and `output-format` only work with `-p`, and `stream-json`
output requires `--verbose` (the CLI exits 1 without it).
`--include-partial-messages` is what produces the `stream_event` records;
`--replay-user-messages` echoes the prompt with `"isReplay": true`.
`--resume <session id>` keeps the same session id and does not replay prior
messages on stdout; history comes from the session file.

## Files

| File | Scenario | What it covers |
|---|---|---|
| `stream_text.jsonl` | "Reply with exactly: hello from the probe" | `system/init`, `system/status`, replayed user message, `stream_event` deltas (`thinking_delta`, `signature_delta`, `text_delta`), per-block `assistant` records, `message_delta`/`message_stop`, final `result` |
| `tool_read.jsonl` | "Read hello.txt … and reply with its exact contents" | `input_json_delta` fragments, a `tool_use` block (`Read`), the `user` record carrying its `tool_result`, then the final text turn |
| `resume.jsonl` | second prompt with `--resume <id>` from `tool_read` | same `session_id`, no history replay, replayed user id equal to the history row's `uuid` |
| `interrupt.jsonl` | a long answer, interrupted after the first text delta | control request/response, partial text, `[Request interrupted by user]` row, `result` with `terminal_reason: "aborted_streaming"` |
| `history.jsonl` | the on-disk session file behind `tool_read` and `resume` | conversation rows, a repeated `message.id` across two assistant rows, tool blocks, `last-prompt` rows and one attachment row |

## Event envelope

The CLI writes several record families, all LF-delimited:

- `system` with `subtype: "init"` is emitted **before every turn** in a
  long-lived process, not once per process. `session_id` stays the same;
  only the record's `uuid` changes. Treat it as "turn starting".
  Environment-specific init fields are emptied; the remaining fields and
  their order are as recorded. See Sanitising.
- `system` with `subtype: "status"` reports `status: "requesting"`.
  `thinking_tokens` records are advisory estimates.
- `user` records carry a message (`text` for a prompt or a replayed prompt,
  `tool_result` for a tool result) and an `isReplay` flag when the CLI is
  echoing stdin. A tool result has `tool_use_id`, `content` and `is_error`.
- `stream_event` wraps one Anthropic stream event:
  `{"type":"stream_event","event":{…},"api_message_id":…,"session_id":…,"uuid":…,"parent_tool_use_id":null}`.
  `event.type` is `message_start`, `content_block_start`,
  `content_block_delta`, `content_block_stop`, `message_delta` or
  `message_stop`. Delta types are `thinking_delta`, `signature_delta`,
  `text_delta` and `input_json_delta`; `input_json_delta.partial_json`
  fragments concatenate to the tool input.
- `assistant` records are **per content block**, not cumulative: one record
  for the thinking block, another for the text block, both with the same
  `message.id` and usage. Append by `message.id`; do not replace the message
  with each record. `message.stop_reason` is null in these records; the
  `message_delta` record and the history row carry the real stop reason.
- `result` ends a turn. `subtype: "success"` with `is_error: false` is a
  normal settle; `subtype: "error_during_execution"` with
  `terminal_reason: "aborted_streaming"` is an interrupted run and has no
  `result` text; the partial `assistant` record that was cut off carries
  `aborted: true`. `subtype: "success"` can still carry `is_error: true` (an
  authentication failure did in an earlier probe), so decide errors from
  `is_error` and `terminal_reason`, not `subtype`. `result_index` counts
  results in the process; `num_turns` counts the model turns behind this
  result, so a prompt that used a tool reports 2. Usage and cost are in
  `usage` and `modelUsage`.
- Interrupt: write
  `{"type":"control_request","request_id":"…","request":{"subtype":"interrupt"}}`
  on stdin. The CLI answers with a `control_response` carrying the same
  `request_id` and `response: {"still_queued": []}`, then ends the turn.

## Session file

Sessions live in `~/.claude/projects/<encoded cwd>/<session id>.jsonl`. The
directory is the absolute cwd with every non-alphanumeric byte replaced by
`-` (a `.` becomes `-` too, so `.work` becomes `--work`). The file is
append-only, mode 0600, one JSON object per line.

Conversation rows are `type: "user"` and `type: "assistant"` with `uuid`,
`parentUuid`, `sessionId`, `timestamp`, `cwd`, `gitBranch`, `version`,
`isSidechain`, `userType` and `message`. The `uuid` is the row id; for
assistant rows it equals the live stream record's `uuid`, while
`message.id` is the API message id. With `--replay-user-messages` the
streamed prompt's `uuid` equals the stored prompt row's `uuid`.

Assistant rows hold `tool_use` blocks and user rows hold `tool_result`
blocks. A turn's assistant output can span several rows sharing one
`message.id` (one per content block). Other row types (`attachment`,
`custom-title`, `ai-title`, `last-prompt`, `system`, `queue-operation`, …)
are bookkeeping; unknown types must be ignored. `isSidechain: true` marks
subagent rows. The fixture keeps the conversation rows, the `last-prompt`
rows and one `date` attachment to exercise skipping.

## Permissions

No permission flag was passed; the user's own settings applied. A `Read`
call ran without a prompt. A separate `Write` probe that the settings did
not allow was denied in headless mode and the host was never asked: no
`control_request` appeared. The denial shows up as
`system` with `subtype: "permission_denied"`, a `tool_result` with
`is_error: true`, and the `result`'s `permission_denials` list; the same
`tool_result` record carries `tool_result_meta` with
`permission_decision: {"decision":"reject","source":"config"}`.
`--permission-prompts` defaults to `host` according to `claude --help`,
but this run produced no host request, so the `can_use_tool`
request/response shape remains unrecorded. CC1 must treat an error tool
result as a failed call and must not wait for an approval that will not
come.

## Sanitising

Replaced with fixed values, keeping every id relationship:
session ids, event/row uuids, message ids, tool ids, request ids, paths,
timestamps, model names, usage and cost numbers, and the date.

Removed or emptied:
- user-configured plugins, skills, slash commands, agents, capabilities and
  MCP connectors (the recorded run had account-level connectors);
- hook lifecycle records and command-list records (user configuration);
- rate-limit records (account plan state);
- `credential_expires_at` from `result`;
- all attachment rows except one `date` row.

`input_json_delta` fragments were rejoined, the path sanitised, and the
object split again over the same number of records, so the fragments still
concatenate to the recorded tool input. The `tools` list is trimmed to
`Bash`, `Edit`, `Read`, `Write`.

No credentials, account details, personal paths or real user session
content are present. The recorded files were checked with `grep` for
account, path and credential markers before committing.
