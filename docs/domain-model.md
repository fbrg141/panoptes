# Domain model

The current Panoptes model: what the app owns, how the pieces relate, and the
rules that protect work. The reasons behind these choices are in
[decisions.md](decisions.md). The proposed product direction is in
[bets.md](bets.md); GitHub issues, milestones and the linked Project own
delivery work and its status, rather than this document.

## Principles

- **The harness owns conversations. Panoptes owns organisation.** Messages stay
  in harness storage. Projects, lanes, session records, tags, profiles and
  preferences live in Panoptes and work through harness-neutral types.
- **The lane is the durable unit.** It retains its worktree, branch, task and
  conversations when any one session closes.
- **Rust owns behaviour; views render.** The service determines lane state,
  membership, lifecycle and session status. Pure app models own testable UI
  state.
- **Missing evidence stays visible.** Failed snapshots, diffs or merge previews
  are unavailable, not silently empty or successful.

## Entities

```mermaid
graph TD
  P[Project] -->|has| L[Lane]
  L -->|owns| W[Worktree]
  L -->|retains| S[Session]
  S -->|references| H[(Harness session)]
  L -->|records| T[Turn]
  T -->|snapshots| W
```

### Project

A local git repository registered in Panoptes.

| Field | Meaning |
|---|---|
| `id`, `name` | Panoptes identity and display name |
| `repo` | Path of the main checkout |
| `baseBranch` | Base for new lanes, defaulting to the repository's default branch |
| `copyFiles` | Untracked files copied into new worktrees, initially `.env` |
| `setup` | Optional command run in a new worktree |

Project settings belong to the project. Moving between views never changes its
behaviour.

### Lane

One line of work on a project: its task, branch, worktree and session history.

| Field | Meaning |
|---|---|
| `id`, `name` | Panoptes identity and the slug used in generated paths |
| `project` | Owning project |
| `task` | The user's description of the work |
| `branch` | The lane branch |
| `worktrees` | Project id, path and main-checkout flag for each worktree |
| `state` | `active` or `archived` |

The service and UI currently create one worktree per lane. Storage keeps a
one-to-many relationship so the review and checkpoint contracts can use stable
`(lane, project)` worktree identities without assuming paths are unique.

A normal worktree lives at `~/Panoptes/lanes/<lane>/<repo>` on a
`panoptes/<lane>` branch. Debug builds use `~/Panoptes/dev/lanes`. Files in
`copyFiles` are copied rather than linked, allowing each worktree to have its
own local configuration. Their current values are preserved across archive and
restore; other ignored files are not captured.

A lane may explicitly use the project's main checkout instead. Panoptes neither
creates nor removes that checkout, and the choice is visible in the UI.

### Session

One conversation, run by one harness, within a lane's history.

| Field | Meaning |
|---|---|
| `id` | Panoptes identity, assigned before the harness starts |
| `harnessRef` | Harness name, harness session id and adapter-owned locator |
| `lane` | Owning lane |
| `parent` | Parent conversation for a nested harness session, when supported |
| `title` | Panoptes title, falling back to the harness title or first message |
| `tags`, `pinned`, `archived` | Panoptes organisation |

A session record references a harness conversation; it never copies or rewrites
it. A lane retains many records over time but permits only one live writer.
`/new` starts a fresh conversation in the same lane, and `/resume` reopens one
of that lane's earlier records. Opening an earlier record as a preview is
read-only; sending from it stops the live session and resumes the previewed
conversation.

Changing the live session is refused while the agent streams, waits for a
question or approval, or has queued messages. Read-only previews and raw
harness sessions do not take lane checkpoints.

The service, not the UI, determines status:

| Status | Meaning |
|---|---|
| Running | The agent is working |
| Waiting | The agent needs an answer to a question or approval |
| Failed | The process ended unexpectedly or the last run errored |
| Done | Idle and ready for another prompt |

A process that has started but not run is `idle` on the wire and has no status
word. A closed process has no live status; its conversation can be reopened.

### Tag

A flat label on a session. Tags do not form a hierarchy or alter harness
behaviour.

### Profile

A named, reusable setup for a new session. Model, thinking level and additional
instructions are optional; empty fields preserve harness defaults. A new-lane
form applies a profile before its first prompt and permits individual overrides.

Additional instructions are appended to, never substituted for, the harness's
system prompt. They are stored on the session record and restored when its
process resumes. Editing a profile later does not change existing sessions.

### Model preferences

Favourite and hidden model ids are Panoptes presentation preferences. Ordered
favourites lead the model picker; hidden models are omitted from pickers but
remain configured in the harness and valid for existing sessions and profiles.
Neither preference changes harness defaults or CLI behaviour.

## Navigation

The sidebar has two views:

- **Lanes** is a collapsible hierarchy of projects, active lanes and their
  retained sessions. Running or pinned sessions remain in their lane. Archived
  lanes and sessions have expandable archive views.
- **All sessions** is a flat, reverse-chronological list of every harness
  conversation found on disk, including terminal-started conversations and
  those already associated with lanes.

Adopting an unassociated conversation creates a Panoptes session record in an
eligible active lane. It never copies or rewrites the harness file, and lane
membership never relies on guessing from a working directory.

## Lane review

The current review pane is a read-only, lane-wide comparison against each
worktree's merge-base. File lists and lazily loaded hunks come from git trees,
so shell edits and untracked files are included. Active lanes are snapshotted
through private indexes; archived lanes use their checkpoint or clean branch.

Review state is keyed by lane, worktree, path and explicit tree range.
Generation-checked responses prevent stale asynchronous results from replacing
newer state. The pane follows the focused session, supports stable file and
hunk navigation, and refreshes after a run settles.

Each worktree also reports base freshness and a read-only merge preview: clean,
named conflicts or unavailable. The preview uses the local base without
fetching or merging into the real worktree. Later review scopes and actions are
tracked under #201.

## Turn checkpoints

Every writable prompt-driven lane run has a lane-level turn and one snapshot
record per worktree. Turn checkpoints were added in schema v13. Each turn stores
its session, short prompt label, outcome and timestamps. Each worktree row stores
deterministic before/after refs, tree ids, boundary quality, human-edit
detection, recovery state and errors.

```text
LaneTurn
├── session id, prompt label, outcome
└── WorktreeTurn[]
    ├── project id and deterministic before/after refs
    ├── before/after trees and parent chain
    ├── exact | observed | unavailable boundary
    └── human edits, recovery and errors
```

An immediate prompt takes its before snapshot before the harness receives it. A
queued prompt reserves intent, then refreshes its boundary on its actual
`RunStarted` and marks it observed. Steering creates no turn. Human edits are
detected by comparing a new before tree with the previous after tree.

Settled, stopped, failed and exited runs share an idempotent after path. A late
event from a replaced process cannot settle a newer turn. Startup adopts valid
generated refs, snapshots readable worktrees, uses archive checkpoints where
available, marks unrecoverable state unavailable, and removes only generated
orphan refs.

Snapshots use private indexes and generated refs. They do not change HEAD, the
lane branch, real index, stash or config. Large files are retained, ignored
files remain excluded, and unsafe nested repositories fail explicitly.

### Reading turns

The service reads a lane's turns as summaries: the prompt label, the outcome
and timestamps, and, per worktree, the project, the boundary, whether human
edits came before it, and the files and lines its snapshots changed. Line
counts are computed from the diff of the before and after trees the first time
a turn is asked for, and kept for the life of the process, because a written
snapshot never changes.

A worktree whose snapshots are missing or unreadable reports no counts and
`available: false`, never an empty change. A conversation without a lane
answers with an empty list rather than an error, so any open session can be
asked. The transcript names each turn's checkpoint by its prompt message id.

## Claim checks

A claim check confirms a fact the agent claimed about its own work, such as
"tests pass" or "it builds", by running the repository's own command on that
turn's exact tree. Checks are quiet: a claim that holds shows nothing, and a
claim no command can answer shows nothing either. Detection and runs are
guarded by the `claim_checks` flag; while it is off nothing is detected and no
command runs.

Detection reads only the turn's final assistant message, and only through a
fixed phrase table: it asks no model. A claim is a statement that the tests
pass, that it builds, that the lint is clean or that the types check ("all
tests pass", "build succeeds", "no lint errors", "typecheck passes"),
matched without regard to case and only as whole words. Quoted text makes no
claim, whether it is an inline code span, a fenced block or a blockquote line,
because the agent pasted it from the run; neither does a negated clause ("not
all tests pass", "couldn't run tests", "there is no proof the tests pass"),
or a bare verb with nothing to act on ("the build fails", "the api build took
a minute"). A claim may name the packages it is about ("api and web still
build"), which makes one claim per name, lowercased; a claim with no name
covers every repository the turn touched. Each kind and name yields one claim,
quoted in the agent's own words.

Discovery takes no setup. For each claimed kind, the first source that defines
it answers: `package.json` scripts (`test`, `build`, `lint`, `typecheck`, run
with the package manager the nearest lockfile names, pnpm, yarn, npm or bun, or
else the `packageManager` field, or else npm), `Cargo.toml` (`cargo test`,
`cargo build`, `cargo clippy`), `Makefile` targets
(`test`, `build`, `lint`), `pyproject.toml` when it configures pytest
(`pytest`), then `go.mod` (`go test ./...`, `go build ./...`). A claim that
names a scope picks the workspace package whose directory or `name` matches;
the other manifests describe the whole repository and answer any scope.

A repository may replace discovery for any kind with `.panoptes/checks.toml`
at its root. The file is optional and never required:

```toml
[tests]
command = "pnpm run test:ci"
directory = "packages/api"
```

A section is a kind's name, `command` is the command line and `directory` is
where to run it, relative to the repository root. A missing, empty or malformed
file changes nothing.

A check never runs in the user's checkout. The turn's `after_tree` is committed
under Panoptes' own identity and checked out into a disposable worktree at
`<app data>/checks/<lane>-<turn>-<project>`, and the project's `copyFiles` are
copied in from the checkout, because a test often needs the local `.env` the
repository ignores. Discovery reads that tree and not the worktree, so the
command answers the turn's own code. It runs through `sh` with the login shell
`PATH`, at a priority ten points below a fresh process's (and never at a
higher priority than Panoptes' own) and under a ten minute deadline that stops
every process the command started. One check runs per repository at a time and
two in all.

The user's repository gains a temporary worktree with its own index; HEAD, the
branch, the index, the stash and the configuration stay as they were, and the
tree is removed when the check ends. A run interrupted by a crash leaves its
tree behind, so the app sweeps the checks folder as it starts, while the
`claim_checks` flag is on.

A result is held, false or unavailable. Unavailable covers the deadline, a
program or package that is not installed and a tree that could not be
materialised: Panoptes installs no dependencies, so a missing toolchain is
missing evidence and never a false claim. The command's last 200 output lines,
each cut at 4 KiB, are kept in memory for the claim row, and the whole run is
watched for the phrases that mean a dependency is missing; a command that
prints for an hour therefore holds no more than that page, and no output
reaches the store or the event log.

### Undo records

Undoing a turn, or rewinding to an earlier one, records what it changed in
`turn_undos` (schema v15): one row per turn and worktree, grouped so a rewind
of several turns stays one act. A row holds the tree its turn started from,
the ref that keeps that tree, the tree the undo itself left, whether the work
has been put back and when. Rows hold no prompt or file content; a rewind's
`why` is the short reason its agent gave.

```text
TurnUndo
├── group id, lane, turn and project
├── undo | rewind, and a rewind's reason
├── pre-tree and the ref holding it, result tree
└── applied | restored, and when
```

The pre-tree stays reachable under `refs/panoptes/lanes/<lane>/undo/<id>`,
beside the turn snapshots and written the same way: a commit for the tree,
never a moved HEAD, branch, index, stash or config. The row is written first,
so an interrupted undo leaves a record to account for rather than a tree
nothing names. Startup keeps the undo refs its records own and removes the
rest of the prefix, and deleting a lane takes its undo refs with it.

A restore merges the work done since the undo back into the pre-tree, so the
result tree is what distinguishes the two. A record that has been restored is
not restored again.

## Diagnostics

The Diagnostics pane reads only Panoptes' own event log, and two folds read it
in different ways. The session tree folds each line into the session it names,
for usage, tool calls, forks and the files a turn changed, and follows the
pane's project and lane pickers. The Revamp section is a second, log-only fold:
it counts per week how many sessions started, how many runs (turns) began, how
many turns were undone, how many undos were restored and how many were refused
as conflicted.

That fold reads a line's event name and `at` timestamp and nothing else, so no
prompt, reply, path or error text can reach a count, and its totals are global:
the pickers change the session listing, never the weekly columns. Weeks are UTC
and start on Monday at 00:00, because the log is written in UTC days; a row is
labelled by the date of that Monday. A line without an integer timestamp cannot
be placed in a week and is left out, and every week the log holds a line in is
shown, with zeroes when nothing of the kind happened. The log keeps 30 days, so
the table covers at most five weeks.

A measure exists only once its event does. Agent rewinds and claim checks join
the table when they log their own events, and neither is counted today.

### Undo in the transcript

Each settled prompt turn of a lane offers "Undo turn" on its footer, where a
turn's other quiet actions already appear, and in its own right-click menu. The
offer is made only with `turn_undo` on, only for a turn whose run has settled,
only for a checkpoint whose snapshots are both readable and only for a turn
that changed a file. A lane whose run is Running or Waiting offers nothing: an
undo never races the agent's own writes.

Choosing it opens the offer in a dock above the composer, not in a modal. The
dock names the turn and what the removal does, worktree by worktree:

```text
Remove turn 4 · reverts 1 file in web +61 −40 · keeps t5 to t6, your edits · conflicts none
```

- "reverts" carries the files and the added and removed lines per repository.
  Counts no snapshot proves read as counts unavailable, never as zero.
- "keeps" names the later turns whose files the removal touches, as ranges,
  and the user's own edits only when the preview proves an edit survives it. A
  preview that cannot prove that leaves the clause out.
- "conflicts none" becomes the reason when the removal cannot be made: the
  conflicting paths, or the snapshot that is missing.

Enter removes the turn, Escape closes the dock, and [Remove] and [Cancel] say
the same. An offer that cannot run cleanly shows "Can't undo cleanly" in place
of [Remove] and writes nothing: a turn is undone in every worktree of its lane
or in none, so there is no partial apply to fall back on.

Once the turn is out, the dock reports it together with the two answers a
removal has:

```text
Turn 4 removed · ⌘Z restore · Tell the agent
```

⌘Z puts the turn back, by the same record [Restore] takes. It restores the
newest undo of the session that is still applied, read from `turn_undos` with
the lane's turns, so a window that reloaded targets the record the window that
made the undo would. Once that undo is back there is nothing to take back: the
key never walks down to an older undo. ⌘Z is the app's only while the composer
holds no draft, because a field with text in it keeps ⌘Z for its own edit
history.

"Tell the agent" writes a short note of what the removal wrote back into the
composer, with the caret in it for the user to edit:

```text
I removed turn 4's changes to web/src/login.tsx.
```

Each path carries its repository, three paths are named and the rest counted.
Nothing is sent: the agent hears about the removal only when the user sends
that message. The dock of a finished removal stays until the next prompt is
actually sent, which is the message the removal was made for; Escape does not
close it, and a prompt that never reached the agent leaves it in place.

An undone turn renders dimmed with "undone" in its footer and a [Restore]
beside it, which puts back what the record removed and keeps everything written
since. The state is read from `turn_undos` with the lane's turns, so a window
that reloads, reopens the session or restarts the app shows the same undone
turn and the same record to restore.

With the flag off the transcript shows what it showed before undo existed: no
offers, no dock, no checkpoint labels. Switching the flag off mid-session drops
those reads and offers at once. The records a flag-on run wrote stay readable
through the service, because turning a flag off stops actions and never
deletes data.

## Lifecycles

### Lane

1. **Create:** the project `+` action takes a prompt, prepares a worktree or
   uses the explicit main-checkout option, applies copy/setup settings, creates
   the first session and sends the prompt.
2. **Use:** close and reopen the current conversation, start a fresh one with
   `/new`, or resume an earlier one with `/resume`.
3. **Archive:** close the live session and preserve work according to the tree:
   - A clean worktree is removed; its branch remains.
   - Dirty work is committed, stashed or saved as a checkpoint before removal.
     Restoring a checkpoint recreates the worktree with uncommitted changes.
   - A main-checkout lane archives only its Panoptes record.
   - Current `copyFiles` values are saved under the lane's generated refs and
     restored without staging. Other ignored files may be lost with removal.
4. **Restore:** recreate an archived worktree and restore its configured files
   and checkpoint where present.
5. **Delete:** after confirmation, close sessions and permanently remove the
   worktree, local branch, generated recovery refs and Panoptes records as
   applicable. Harness conversations are never deleted. A main-checkout lane
   deletes only its Panoptes records.

### Session

1. **New:** created with its lane, through `/new`, or by adoption. Its Panoptes
   id exists before harness events arrive.
2. **Open:** one harness process owns the live conversation. Each prompt runs
   through Running to Done, Waiting or Failed.
3. **Close or crash:** the process ends; harness history and the Panoptes record
   remain. The session can be reopened, while an archived lane is read-only.
4. **Archive:** hides the session from the lane without archiving the lane or
   permitting another live writer.

## Feature flags

The revamp's steps sit behind seven flags: `turn_undo`, `agent_rewind`,
`lean_look`, `workspaces`, `claim_checks`, `lazy_forks` and `comment_marks`.
`turn_undo` has graduated and its compiled default is on; the other six ship
dark, and a flag that is off leaves the app behaving exactly as it did before.
A row set in Labs or `PANOPTES_FEATURES` still turns a graduated flag off.

A flag resolves in one order: `PANOPTES_FEATURES` in the environment (a comma
separated list, `+name` or a bare name on, `-name` off), then the row the user
set in Labs, then the compiled default. The service resolves the set and the
interface only shows it; a name this build does not know is reported once and
ignored. Rows live in the `features` table (schema v14), one per flag the user
actually set, so a flag with no row keeps its default; `turn_undo` with no row
resolves on.

Labs is the last tab of the settings panel, listing every flag with its switch
and one line on what it guards. ⌘K opens the panel on Labs from anywhere in the
window. A switch saves its flag on its own, and the answer the service returns
replaces the shown set, because the environment may override the flag that
moved.

A flag may exist before its step is built: `comment_marks` still guards nothing,
and the direction has deferred `lean_look` and `lazy_forks`, which stay off
until it names them. A flag that is off is still a contract — its name is
never renamed and its rows are never dropped. Graduation changes a flag's
compiled default and nothing else: its name, rows and switch stay where they
were.

## Storage and harness limits

Panoptes stores projects, lanes, worktrees, session records, turns, undo
records, tags, profiles, preferences and feature flags in SQLite. Schema
changes are append-only migrations; installed and debug builds use separate
stores and lane roots.

Pi's RPC protocol cannot list sessions. `panoptes-pi` therefore reads Pi's
session folder behind `Harness::list_sessions`. This is an adapter-owned
compatibility risk and can be replaced if Pi adds an RPC listing command.

Panoptes currently runs locally. It does not automatically rebase or merge a
lane when its base branch advances; it reports freshness and a merge preview.
Remote execution and automatic base-branch integration remain undecided.

Project groups, group-level sessions, project-level sessions outside a lane,
and multi-repository lane creation are not current behaviour. They belong to
the third proposed product track, which needs a deliberate decision at #226
and explicit per-repository boundaries before implementation. Harness-owned
subagent visibility, if introduced, remains read-only and adds no independent
Panoptes-owned conversation or worktree lifecycle.
