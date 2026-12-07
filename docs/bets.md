# Product bet review

*Opened 2026-11-07. Proposed track recorded 2026-11-27. Decided 2026-12-03:
outcome recorded in [decisions.md](decisions.md) as [Let agents loose without
fear](decisions.md#let-agents-loose-without-fear). Narrowed 2026-12-07 by
[decisions.md](decisions.md) as [Focus on a Pi-based multi-repo, multi-agent
cockpit](decisions.md#focus-on-a-pi-based-multi-repo-multi-agent-cockpit): step
4 waits for a written go-ahead, and multi-agent visibility with Pi joins the
core.*

The review concluded from the observation log below and from daily use, not
from the amount of work already invested. It rejected the proposed track and
confirmed a narrower, bolder direction.

## Outcome

The proposed track — reviewable lanes, then harness-owned subagent visibility,
then project groups and scoped sessions — is replaced by four steps, in order:

1. **Single-turn undo.** Any one agent turn can be undone from its checkpoint;
   later turns, other sessions and the user's own edits stay. The agent may
   rewind itself to an earlier checkpoint when it sees a wrong idea come in.
2. **Workspaces replace lanes.** One long-lived workspace over several real
   checkouts, some read-only, with one main agent and more on demand; worktrees
   become rare. Panoptes subagents nest in a tree under their parents.
3. **Silent claim checks.** Claims like "tests pass" are verified against that
   turn's exact code with the repo's own commands. A true claim shows nothing;
   a false one is the loudest thing on screen. Never blocks the run.
4. **Lazy forks.** Parallel sessions share one checkout until they collide on
   a write, when one moves to a private copy at a turn boundary, invisibly to
   the agent; merging back is offered, never forced.

The principles that bind every step are in
[decisions.md](decisions.md#let-agents-loose-without-fear): absence of
friction, observe and offer without enforcing agent behaviour, silence as the
default, remove before adding, and missing evidence stays visible. Durable
behaviour will be recorded in [domain-model.md](domain-model.md) as the steps
land.

## Observation log

Record moments worth remembering with a date and the direction they support.
New feature ideas get an issue once they fit a step above; record them here
first when the fit is unclear.

| Date | What happened | Points to |
|---|---|---|
| 2026-11-12 | A session in lane A created lane B and did all of B's work itself. B looked empty and nothing tied its diff to the conversation. Attribution of edits, shell commands included, across lanes is prototyped on the `bet1-lane-attribution` branch | 1 |
| 2026-11-13 | A project whose repository moved can only be cleared away (delete its lanes, remove it, add it again), which loses the lanes' history. Pointing the project at the new path would keep it (#84) | none |
| 2026-11-14 | Worktrees pile up because every lane has its own. Letting a lane run in the main checkout for quick one-off tasks would keep that workflow open without a worktree. Clearing finished lanes is tracked as a fix (#264) | none |
| 2026-11-14 | Reusing worktrees from a pool across lanes was considered and not built: it brings back leftover files, stale branches and checkpoints tied to the wrong lane, and needs an "is it clean?" check the audit already called fragile | none |
| 2026-11-17 | Slash commands are essential in daily use: without them, Pi's prompt templates, skills and extension commands can't be found or run from the composer. Taken as a daily-use fix ahead of the review (#273) | none |
| 2026-11-25 | Picking a model while composing a prompt came up: the composer's model menu needs the mouse or a detour to the session header. Shapes considered: focusing the existing model picker with focus restored to the composer on close (the picker's `return_focus` already does this), or a Panoptes-side `/model` command. Either way the scope is the session's model from the next message, as in Pi — not a second model control that can drift. The first shape was taken on 2026-11-26 (below) | none |
| 2026-11-25 | With projects from different contexts (work, personal) in one Lanes tree, asked for saved view filters over the list: chips like All / work / personal, each filter a set of project ids the user picks, stored as an app preference and applied to the sidebar (and cheaply to ⌘P and new-lane creation). Explicitly not groups (#21, dropped): no nesting, no many-to-many, no per-filter instructions or model defaults — those stay parked. Grouping as folders remains a separate, larger idea for later | none |
| 2026-11-26 | Taken ahead of the review as a daily-use fix (like #273): the model menu opens from the composer with ⌘M, reusing the existing picker and its focus return; the lane filters stay parked for the review | none |
| 2026-11-27 | Product direction agreed as a proposed track, still subject to #226: reviewable lanes first, harness-owned subagent visibility second, then project groups and user-initiated sessions at group, project or lane scope. The harness keeps execution control; Panoptes keeps observation, context and review | track |
| 2026-11-27 | GitHub planning was reconciled into one public, repository-linked Project with four milestones. Existing feature issues were refreshed but remain `Parked`; Status controls commitment, milestones group proposed outcomes, and closed issues were archived from the active board | planning |
| 2026-12-07 | Daily use showed the value is in watching and answering several agents over several repos and taking a bad turn back out — not in speculative forks, a second harness or a new look. The track was narrowed accordingly (#385): parallel work across repos without lazy forks, Claude parked but tested, lean look dark until an observed problem justifies it, subagent visibility promoted to core | direction |
