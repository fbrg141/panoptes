# Decisions

The durable choices that shape Panoptes, and why. Change one deliberately and
record the change here. Entries marked superseded describe the product before
the [watchroom pivot](#read-do-not-drive-the-watchroom); they stay for their
reasons, and the code they describe is readable at the `pre-pivot` tag.

## The lean mono look

*Decided 2026-12-18. Supersedes [No visual identity](#no-visual-identity).*

Panoptes gets the look settled on 2026-12-03 back, sized to the watchroom:
black and bone, IBM Plex Mono for the chrome and Inter for prose, and the
optic as the one status mark.

- **Palette.** Black `#000000` and bone `#F1EDE4`, with greys between them;
  the light appearance inverts the two. Blue `#2A38FF` only for the selection
  bar (2 px, at the left of the selected row or node) and the one primary
  action on a screen. Red `#F2453A` (`#C8352B` on bone) only for failure.
  Everything lives in `theme.rs`.
- **Type.** IBM Plex Mono for labels, controls, counts, commands and paths;
  Inter for titles and sentences meant to be read. Both are bundled under the
  SIL Open Font License (`crates/panoptes-app/assets/fonts`, licences beside
  them); Inter is subset to Latin.
- **The optic.** A sphere of contour lines in five states (running, waiting,
  idle, done, failed), ported from the reference shader to the CPU in
  `optic.rs`, because GPUI has no custom shaders. Each optic is drawn once
  per state, size and appearance and cached. The watchroom uses two states: a
  repository is *done* once it was scanned and *idle* until then; the welcome
  hero shows a still *running* optic. An optic never says a check passed.
- **Why now.** The owner asked for it after seeing the screens in this
  language side by side with the plain look.
- **Still out.** The logo, the app icon and the branded .dmg stay removed.

## No session integration for now

*Decided 2026-12-09. Narrows [Read, do not drive: the
watchroom](#read-do-not-drive-the-watchroom).*

Panoptes no longer reads agent sessions. The Pi adapter (`panoptes-pi`), the
neutral session types (`panoptes-harness`), the folder index built from
session folders, session ownership and counts, the sidebar's running
sessions and the status dot are removed, with the fake Pi session folder in
`fixtures/`. What is left is projects, their folder trees and each
repository's check board.

- **Why.** The check boards are the part worth building next; session
  integration can come back once they prove useful, designed for what is
  needed then rather than kept alive in the meantime.
- **What changed for the user.** New project no longer lists the folders Pi
  sessions ran in. Add folders (⌘O) opens the system folder picker instead.
  The sidebar shows each project's folder count and tree, and nothing about
  sessions.
- **What stays.** The test fixtures, now the `panoptes-fixtures` crate.
- **Where to find the old code.** The commit before this one.

## No visual identity

*Decided 2026-12-09. Superseded 2026-12-18 by [The lean mono
look](#the-lean-mono-look).*

Panoptes is a tool for its owner's daily work first, so it carries no brand.
The logo, the optic, the custom palette and fonts, the app icon and the
branded .dmg window are removed.

- **Why.** A brand is effort spent on how the tool looks to others before it
  has proved useful to the one person using it. Plain system defaults keep
  attention on what it shows.
- **What it looks like now.** The system font, with the system monospace
  font for commands and paths; neutral greys that follow the system's light
  or dark appearance; the platform's usual blue for primary actions. The
  app uses macOS's generic icon and ships in a plain .dmg.
- **Where to find the old look.** The commit before this one;
  `git show <commit>^:crates/panoptes-app/assets/tokens.json` and so on.

## Read, do not drive: the watchroom

*Decided 2026-12-08. Supersedes [Focus on a Pi-based multi-repo, multi-agent
cockpit](#focus-on-a-pi-based-multi-repo-multi-agent-cockpit) and with it
every entry below about driving Pi, lanes, checkpoints, undo, claim checks,
the composer, feature flags and the SQLite store.*

Panoptes was cut down from an agent driver and orchestrator to a read-only
watchroom. It reads Pi's sessions and the checks each repository already runs
on itself (git hooks, CI workflows, agent docs and manifest scripts) and shows
them per project: a sidebar of projects, sessions and folder trees, and a
check board per repository. It never starts, drives or changes an agent, a
repository or a check.

- **Why.** Driving Pi meant owning its processes, a second copy of its
  conversation UI, git refs in the user's repositories, a store that had to
  migrate safely and a second harness to keep honest, and each step of the
  cockpit plan added more of them. Reading leaves only the questions a
  watcher needs answered (which sessions run, where, and what each
  repository checks) and none of those failure modes. The scope, what was
  kept and what was cut were in the build plan, `swarm-plan.md`, removed
  once it was built.
- **What went.** Everything that drove an agent, wrote to a repository or
  served another harness: the RPC client, lanes and worktrees, per-turn
  checkpoints and undo, claim checks, the composer, the SQLite store,
  feature flags, the Claude Code adapter and the smoke test against a real
  Pi. They are deleted, not parked; the store from earlier versions is no
  longer read. Running checks and flagging agent claims are out of scope.
- **What stayed.** The name and the repository, with no renames; Pi's
  session listing; the manifest parsers; the design system and window
  shell; and the repository's own gates (`scripts/check.sh`, the
  escape-route check, hooks and CI).
- **Read-only is enforced.** `scripts/check-readonly.sh` fails the build when
  non-test code names a process or a file-writing call, except the project
  store, a JSON file written atomically.
- **Where to find the old code.** The tree before the cut is tagged
  `pre-pivot` (commit `9b7d51d`); `git show pre-pivot:<path>` reads any
  deleted file.

## Focus on a Pi-based multi-repo, multi-agent cockpit

*Superseded 2026-12-08 by [Read, do not drive: the
watchroom](#read-do-not-drive-the-watchroom).*

*Decided 2026-12-07 (#385). Narrows [Let agents loose without
fear](#let-agents-loose-without-fear): the promise and its principles hold; the
tracks are cut. Supersedes that decision's lazy-fork step, its thin
second-harness phase and its lean mono look.*

Panoptes stays **one product in one repository**, optimised for sustained daily
use by its owner rather than hypothetical adoption or stars. Direction changes
are justified only by evidence from daily use recorded in the observation
log (`docs/bets.md` at `pre-pivot`), never by a feature quota. Reusable logic
stays as tested modules in this repository; a standalone extraction (say
`agent-undo` or `pi-top`) is considered only when the capability is useful
alone, stable through real use, independently requested, owned and documented,
and extracting it would not slow the workflow that produced it.

**Build now:**

- **Multi-repo workspaces.** Real checkouts and explicitly read-only folders,
  one durable workspace rather than routine task worktrees — the `workspaces`
  step, unchanged.
- **Multi-agent visibility with Pi.** The parent/child session tree, current
  activity, pending approvals and the Running/Waiting/Failed/Done optics,
  observation only. This promotes the parked read-only view of harness-owned
  subagents (#227) into the core.
- **Trust and recovery.** Per-turn checkpoints, single-turn undo, restoration
  and conflict handling — `turn_undo` and `agent_rewind`, already landing.
- **Silent claim checks.** The `claim_checks` step, unchanged.
- **Safe parallelism without lazy forks.** Agents run in parallel across the
  repositories of one workspace freely. Two writers in one repository get
  separate worktrees or one-writer-per-checkout serialisation; no session is
  ever moved or forked invisibly. "Worktrees become rare" survives as rare,
  not gone: a same-repository collision is the one remaining reason to make
  one.

**Deferred, without deleting code or findings:**

- **The Claude adapter.** The crate stays in the workspace, registered in no
  harness picker, and its stream-contract tests keep running in
  `sh scripts/check.sh`, so the [neutral harness
  boundary](#keep-a-neutral-harness-boundary) keeps a second proof point
  instead of quietly becoming Pi-shaped. The read-only-safety questions #383
  and #384 are answered from its fixtures while they are fresh; #380, #381
  and #382 wait with the adapter.
- **Lazy forks and invisible relocation,** until a written go-ahead backed by
  observed collision frequency, exactly as the original decision required.
- **Panoptes-owned subagents.** Harness-owned ones are observed, per the
  visibility step above.
- **The lean mono look** (`lean_look`). A broad redesign needs an observed
  workflow problem behind it, by this decision's own rule; the flag stays dark
  until one is recorded.
- **New harnesses, repositories or distribution channels** for speculative
  adoption.

The feature-flag and dark-launch safeguards are unchanged: every deferred step
keeps its flag off by default, and data a feature wrote stays readable when its
flag goes off.

## Let agents loose without fear

*Superseded 2026-12-08 by the [watchroom
pivot](#read-do-not-drive-the-watchroom).*

*Decided 2026-12-03 at the bet review. Narrowed 2026-12-07 by [Focus on a
Pi-based multi-repo, multi-agent
cockpit](#focus-on-a-pi-based-multi-repo-multi-agent-cockpit), which defers
lazy forks, the thin second harness adapter, the lean mono look and
Panoptes-owned subagents. Supersedes [Observe Pi; do not
orchestrate agents](#observe-pi-do-not-orchestrate-agents), [Make the lane the
unit of work](#make-the-lane-the-unit-of-work) and [Review the product
direction after real use](#review-the-product-direction-after-real-use).*

Panoptes narrows to one promise: **let agents loose on your whole project,
without fear**. It rests on three things, all built on the per-turn checkpoint
layer that already exists:

- **Nothing is permanent:** any single agent turn can be undone.
- **One workspace over all your repos:** sessions run in your real checkouts.
- **Silence means the agent's claims held:** claims like "tests pass" are
  checked quietly; only a false claim shows anything.

### Principles

- **Absence of friction.** If ignoring a feature costs the user nothing, it
  stays. If it makes the user do something first, it is out. No setup forms, no
  required steps, no configuration that must be filled in.
- **Observe and offer; never enforce agent behaviour.** Panoptes watches,
  records and offers. It never blocks a run, never instructs the agent, never
  injects text into the agent's context unless the user sends it. The one hard
  rule is **read-only folders**, which the user sets.
- **Silence is the default.** A true claim, a clean run and a calm workspace
  look like nothing.
- **Remove before adding.** Each step deletes something: lanes become
  workspaces, worktrees become rare, cleanup goes away.
- **Missing evidence stays visible.** An unavailable snapshot or check is
  shown as unavailable, never as empty or passing.

### The steps in order

1. **Single-turn undo.** Undo any one turn (say turn 4 of 12) from its
   checkpoint. Later turns, other sessions and the user's own edits stay. The
   result docks above the input; ⌘Z restores. The agent gains the same
   checkpoints as a rewind tool it *may* call to go back to where a wrong
   idea came in, with a short why, carrying the user's edits along. The
   agent's choice, never forced.
2. **Workspaces replace lanes.** One long-lived multi-repo workspace —
   folders, some read-only, set up once — with one main agent to start and
   more on demand, sharing the main checkout. Side agents nest in a tree under
   the agent that spawned them, collapsed by default, each with one status
   optic showing the most urgent state in its subtree.
3. **Silent claim checks.** When the agent claims "tests pass" or "it
   builds", the repo's own commands run on that turn's exact code, across the
   repos touched. True: nothing shown. False: one claim row and a failed
   optic in the window and menu bar. Never blocks. Results go to the user
   first; one keystroke forwards them to the agent, never automatically.
4. **Lazy forks.** Parallel sessions in one checkout. On a write collision,
   the session moves at a turn boundary to a private copy taken from the
   checkpoint before the overlap, invisibly to the agent. Merge back: 3-way,
   then structure-aware, then an agent combining both intents; the user
   accepts or undoes. Then Panoptes subagents, started by any parent on any
   harness or model, and harness subagents observed.

The build goes in two phases: first undo, claim checks and a thin second
harness adapter, then agent rewind, the lean mono look (pure black and bone,
IBM Plex Mono chrome, colour only in the optics) and workspaces; lazy forks
follow after a written go-ahead. Out of scope: remote execution,
auto-merge to base branches, Panoptes subagents before fork spawning, any
app-owned copy of harness sessions, cloud sync, telemetry that leaves the
machine.

## One Rust app with a GPUI UI

*Decided 2026-11-20; superseded the earlier Tauri and React direction.*

Panoptes is one Rust app: `panoptes-core` owns backend behaviour without a UI
dependency, and `panoptes-app` renders it with GPUI. This gives the app one
language and type system, with no webview or IPC layer. The rewrite was a
deliberate product and maintenance choice, not a response to a measured
performance problem.

- Logic stays outside views, in the core or tested app models.
- GPUI comes through an exactly pinned `gpui-kit`; upgrades follow the
  [dependency policy](dependencies.md).
- Colours and fonts live in `src/theme.rs` and shared components in
  `src/ds.rs`; icons live in `src/design_assets.rs`. Views use those rather
  than defining their own. (The vendored design-tool export was removed by
  [No visual identity](#no-visual-identity).)

## Drive `pi --mode rpc`, not Pi's Node SDK

*Superseded 2026-12-08 by the [watchroom
pivot](#read-do-not-drive-the-watchroom): Panoptes reads Pi's session files
and starts no process.*

*Decided 2026-11-04.*

The SDK requires Node, which would force a sidecar that effectively rebuilds
Pi's RPC mode. RPC is intended for custom user interfaces, is maintained
upstream, and uses the user's installed Pi, settings, logins and extensions.
Each open session has its own `pi --mode rpc --session <file>` process, giving
crash isolation and independent parallel sessions.

Capabilities that only the SDK exposes would need a small sidecar or an
upstream RPC addition; neither justifies coupling the core to Node.

## Keep a neutral harness boundary

*Decided 2026-11-04. Superseded by [No session integration for
now](#no-session-integration-for-now): there are no harness crates left.*

Panoptes may support other harnesses later. The app and core therefore use
`panoptes-harness` types for sessions, messages, blocks, questions and events;
each harness has an adapter crate. The interface is loosely shaped like Zed's
Agent Client Protocol, but follows Panoptes' needs rather than copying a
protocol.

Harness conversations stay in the harness's own storage. Panoptes stores only
the organisation and metadata it adds, referencing conversations by harness
identity. Pi-specific protocol and file details remain inside `panoptes-pi`.

*Revised 2026-12-08 by the [watchroom
pivot](#read-do-not-drive-the-watchroom): the boundary holds, but it now
carries only session listing (`SessionInfo`, `SessionState`,
`SessionSource`). Messages, events and the `panoptes-claude` adapter are
gone.*

## Store Panoptes metadata in SQLite

*Superseded 2026-12-08 by the [watchroom
pivot](#read-do-not-drive-the-watchroom): the only stored data is the project
list, a JSON file.*

*Decided 2026-11-06.*

Projects, lanes, session records and preferences cannot be rebuilt from harness
conversations, so their integrity matters. SQLite provides transactions,
relationships and integrity checks without another service.

Schema changes are append-only migrations using SQLite's `user_version`. Each
migration runs in an `IMMEDIATE` transaction, checks foreign keys before
commit, and is preceded by a backup. A damaged, locked, newer or unmigratable
store stops the app with an error instead of silently starting empty. Debug
builds use separate stores and lane folders so unshipped migrations never touch
installed-app data.

## Observe Pi; do not orchestrate agents

*Decided 2026-11-11 (#225). Superseded 2026-12-03 by [Let agents loose
without fear](#let-agents-loose-without-fear), which gives Panoptes-owned
subagents and an agent-initiated rewind tool.*

Panoptes is a minimal desktop app for observing and presenting an agent's work.
It does not plan tasks, delegate work or coordinate a team of agents. Harness
conversations remain in harness files, and lanes remain plain git worktrees and
branches.

This keeps the core small, preserves compatibility with Pi's CLI, and avoids
multiplying process, lock and cleanup failure modes. Value comes from making
work understandable rather than adding autonomy. Multi-agent coordination,
Panoptes-owned subsessions, deferred unattended approvals and cross-lane
coordination were rejected under this direction.

Showing a harness-owned subagent read-only is visibility, not orchestration:
the harness retains its lifecycle and execution control. A later product track
may broaden session scope to projects or groups, but the user initiates that
work and the harness still executes it. The proposed sequence is recorded in
`docs/bets.md` (at `pre-pivot`); it is not a commitment to implementation
before #226.

Until the bet review on 2026-12-05, GitHub issue intake is bug-only. Existing
feature issues and milestones are planning artefacts, not approved work. New
feature ideas go to the observation log (`docs/bets.md` at `pre-pivot`),
except for a small fix for pain recorded there during daily use.

The bet review closed this on 2026-12-03: the direction is now to let agents
loose without fear. The narrow observer stance above holds no more. The
[watchroom pivot](#read-do-not-drive-the-watchroom) went further back than
this: Panoptes now observes only, and drives no session at all.

## Make the lane the unit of work

*Superseded 2026-12-08 by the [watchroom
pivot](#read-do-not-drive-the-watchroom): a project is now a set of
folders, and Panoptes makes no worktrees.*

*Decided 2026-11-07; revised for retained session history on 2026-11-19.
Superseded 2026-12-03 by [Let agents
loose without fear](#let-agents-loose-without-fear), whose workspace model
replaces lanes as the unit of work.*

A project wraps a local git repository. A lane owns a task, branch, worktree
and session history. The lane survives any individual conversation and is the
durable unit the user organises and reviews.

- **One live session, one writer.** A lane retains earlier sessions but runs at
  most one harness process. `/new` and `/resume` stop the current process before
  opening another; an earlier conversation can also be viewed read-only.
  Parallel work happens in separate lanes, without cross-lane coordination.
- **One worktree in the UI, room in the model.** Storage permits multiple
  worktrees per lane, but creation currently makes one. This does not commit
  Panoptes to multi-repo lanes.
- **A fresh worktree by default.** A lane normally uses a new worktree and a
  `panoptes/<lane>` branch. Using the project's main checkout is an explicit,
  clearly marked alternative.
- **Archiving protects work.** Clean worktrees can be removed. Dirty work must
  be committed, stashed or saved as a restorable checkpoint. Branches and
  harness conversations are not deleted by archiving.
- **The word is “lane”.** “Workspace” already has conflicting meanings in VS
  Code, Zed and Cargo.

Nested groups, multi-repo creation and Panoptes-owned subsessions are not part
of the **current** model. The third proposed track in `docs/bets.md` (at
`pre-pivot`) would deliberately revisit groups and scoped sessions after #226,
with explicit per-repository boundaries. Any Pi subagent presentation remains
observational and read-only.

## Review lanes from git trees

*Superseded 2026-12-08 by the [watchroom
pivot](#read-do-not-drive-the-watchroom).*

*Lane review decided with #203; base readiness added with #210.*

The tree, not the agent's account or edit-tool records, is the source of truth
for review. Tree snapshots include shell edits and untracked files and work for
active and archived lanes. The review pane is read-only and always names its
comparison.

Each worktree resolves its own merge-base and tree range. Hunk requests carry
lane, project, path and range identities so future multiple-worktree rendering
cannot mix equal paths from different repositories. App models own selection,
expansion, caching and request generations; views only render.

Base freshness and merge previews are also read-only. A preview may report
clean, named conflicts or unavailable; failure never looks like a clean merge.
It does not fetch, rebase, move refs, or touch HEAD, the real index, stash or
config.

## Keep per-turn checkpoints on plain git

*Superseded 2026-12-08 by the [watchroom
pivot](#read-do-not-drive-the-watchroom).*

*Decided 2026-11-07; implemented with #204.*

A writable lane run records before and after tree snapshots as commits under
`refs/panoptes/lanes/<lane>/turns/`. These durable boundaries support later
turn review, attribution and recovery without changing the user's repository
state.

- Turn identity belongs to the lane; trees and refs belong to each worktree.
  There is no claim of atomic snapshots across repositories.
- Immediate prompts have exact before boundaries. Queued prompts refresh theirs
  when the run actually starts and are marked observed. Steering does not create
  a turn. Missing snapshots are explicitly unavailable, never empty diffs.
- Snapshots leave HEAD, the branch, real index, stash and config untouched.
  Ignored files stay excluded, large files are retained, and unsafe nested
  repositories fail loudly.
- Store intent precedes git refs. Startup reconciles interrupted turns, adopts
  valid generated refs, recovers readable worktrees, and removes only generated
  orphans.
- An undo records its intent in `turn_undos` before it writes
  `refs/panoptes/lanes/<lane>/undo/<id>`, one row per turn and worktree, so a
  rewind of several turns is one act and an interrupted undo leaves a record
  rather than an unexplained tree. The row keeps the tree the turn started
  from and the tree the undo left, because restoring merges later work back
  into the first.
- The transcript offers the removal on the turn itself and previews it in a
  dock above the composer rather than in a modal, because the message that
  follows is what the undo is for. The offer names what goes, which later
  turns and the user's own edits stay, and the files a conflict names; it
  claims only what the preview proves, so unknown counts read as unavailable
  and "your edits" appears only when an edit is shown to survive. A turn is
  undone in every worktree of its lane or in none: a conflict writes nothing
  and is shown as the paths instead of a button. The undone state is read from
  the record, so it survives a reload rather than living only in the window
  that made it.
- A removal is answered where it is reported: ⌘Z takes back the newest undo the
  lane still has in place, and a note puts what it wrote in the composer for
  the user to edit and send. The key is the app's only while the composer
  holds no draft, since a field with text in it keeps ⌘Z for its own history;
  nothing is sent on the user's behalf, and the dock waits for the next prompt
  actually sent rather than closing on its own, because that message is the
  one the removal was made for.
- Snapshot failures are recorded and do not block the user's prompt.

Jujutsu was rejected because its workspace, operation and bookmark models would
add another dependency and interfere with ordinary git tooling while duplicating
what a few git plumbing operations already provide.

## Review the product direction after real use

*Decided 2026-11-07; proposed track recorded 2026-11-27, pending #226.
Superseded 2026-12-03 by [Let agents loose without fear](#let-agents-loose-without-fear):
the review happened then and chose that direction instead of the proposed
track.*

A dependable worktree-per-task spine is necessary but not a differentiator.
Panoptes will confirm, reject or extend one coherent product direction from
observed daily use rather than build several partial bets.

The proposed order is **depth first, completeness second, breadth third**:
reviewable lanes, read-only visibility into harness-owned subagents, then
project groups and user-initiated sessions at group, project or lane scope. The
evidence and boundaries are in `docs/bets.md` (at `pre-pivot`). The proposed
track was dropped when the review concluded on 2026-12-03.

## Keep composer behaviour close to Pi

*Superseded 2026-12-08 by the [watchroom
pivot](#read-do-not-drive-the-watchroom): there is no composer.*

Model and thinking level belong to the session, as in Pi, and apply from the
next message. Enter steers a running agent; Option+Enter queues a follow-up.
Images are sent inline, while other files become `@path` mentions for the agent
to read with its own tools. Slash commands expose capabilities that Pi can run
through a normal RPC prompt; terminal-only commands are not offered.

These choices avoid maintaining a second model, attachment or command system
that can drift from the harness.

## Ship unfinished steps behind feature flags

*Superseded 2026-12-08 by the [watchroom
pivot](#read-do-not-drive-the-watchroom).*

*Decided 2026-12-03.*

Half-finished work lands dark. Each step of the revamp is guarded by a named
feature flag that is off by default, and a flag that is off changes nothing: no
new processes, git refs, rows or interface. Turning it on is a switch in the
settings panel's Labs tab, or `PANOPTES_FEATURES` in the environment, so a run
can try a step without leaving it on for the next. The environment wins for the
run, then the stored row, then the compiled default.

A flag's name is a stable contract between the store, the environment, the
service and the UI, so a shipped name is never renamed. A name this build does
not know, in the environment or in the table, is reported once and ignored: a
stale shell variable must not stop the app, and a row written by a newer build
must not be dropped. Data a feature wrote stays readable when its flag is
turned off; only the interface it guards goes away. Each phase ends with a
graduate task that flips the default to on, and a later cleanup removes the
flag and its dead code.

## Count the revamp's evidence by UTC week

*Superseded 2026-12-08 by the [watchroom
pivot](#read-do-not-drive-the-watchroom).*

*Decided 2026-12-04.*

The Diagnostics pane's Revamp section counts the revamp's own actions from the
event log: sessions started, runs (turns), undos, restores and conflicted
undos, per week. Those numbers are the evidence the phase 1 review is compiled
from, so they have to mean the same thing everywhere. A week starts on Monday
at 00:00 UTC.

The log is written in UTC days, so a UTC week never separates a line from the
day file it came in, and one log gives the same table on every machine and
across a daylight-saving change. A local week would move rows over the seam for
one user and not another, which makes the evidence harder to compare rather
than more personal.

Only counts are kept: the fold reads a line's event name and timestamp, never
its other fields, so a review can be compiled without reading anything the user
said. A measure is added to the section only when the service writes its event,
which is why rewinds and claim checks are absent until they log.
