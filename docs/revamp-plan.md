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
3. [ ] Spike the agent rewind tool, half a day, written answer on this board:
   how Pi exposes a client tool through RPC (an extension shipped with
   Panoptes, if the RPC has no tool registration), and name the choice in
   task 4's notes.
4. [ ] `agent_rewind`: the neutral tool type in `panoptes-harness`, wired
   through `panoptes-pi` the way the spike chose, served by core's existing
   rewind plan, behind the flag. Then graduate it as in task 1.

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
