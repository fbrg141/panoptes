# Concept inventory

The concepts Panoptes has today, read from the code at `d20f43d`. This is
the first layer of the knowledge base we build Panoptes with. It is not a
part of the app: nothing in `crates/` reads it.

The method follows Daniel Jackson's concept design, as used for building
software with LLMs in [Meng and Jackson,
arXiv 2508.14511](https://arxiv.org/abs/2508.14511): a concept is a small,
independent unit with one purpose, the state it owns and the actions that
change that state. Its *operational principle* is the short story that shows
it fulfils its purpose. How concepts are wired together (the
synchronizations) is the next document; here, a "Uses" line only names them.

## How to read and certify it

- Every entry starts **unverified**. The owner reads it and either ticks
  **Certified**, or writes what is wrong under **Owner's correction**. A
  correction is data: it shows where the code and the intent drifted apart.
- **Product concepts** are what a user of Panoptes would name. **Mechanisms**
  are how a product concept's state is computed; they matter to the code but
  a user never sees them by name. **App concepts** belong to the window.
- **Code** gives the file and item that own the state. **Tests** names the
  tests that pin the concept's rules; every name is a real `#[test]` today.
- **Muddles** at the end list the places where the code mixes concepts or
  names one thing two ways. Each has a question for the owner.

What Panoptes is *not*, and so has no concept for: it never runs a check, so
there is no check *result*, pass or fail; it never runs a scan as a job, so
a scan has no start, finish or failure; it does not read agent sessions
([why](../decisions.md#no-session-integration-for-now)).

## Index

| # | Concept | Kind | Purpose in one line |
|---|---|---|---|
| 1 | [Project](#1-project) | Product | Name a set of folders the user's agents work in |
| 2 | [Repository](#2-repository) | Product | Find the git repositories inside a project's folders |
| 3 | [Folder tree](#3-folder-tree) | Product | Browse a project's folders as a tree |
| 4 | [Check](#4-check) | Product | One command a repository runs on itself, and everywhere it runs |
| 5 | [Trigger](#5-trigger) | Product | Say when a check runs |
| 6 | [Category](#6-category) | Product | Say what kind of thing a check guards |
| 7 | [Source](#7-source) | Product | Point to where a check was found |
| 8 | [Board](#8-board) | Product | Everything one repository checks, grouped and counted |
| 9 | [Watch](#9-watch) | Product | Keep every board current without the user asking |
| 10 | [Finding](#10-finding) | Mechanism | One raw sighting of a command, before merging |
| 11 | [Script expansion](#11-script-expansion) | Mechanism | See through a script call to the commands it runs |
| 12 | [Alias](#12-alias) | Mechanism | Treat `npm test` and the command it stands for as one |
| 13 | [Known tool](#13-known-tool) | Mechanism | Give a command a human name, category and description |
| 14 | [Project store](#14-project-store) | Mechanism | Keep projects across launches without losing them |
| 15 | [Navigation](#15-navigation) | App | Decide what the main area shows |
| 16 | [Filters](#16-filters) | App | Narrow a project page to the checks of interest |
| 17 | [View mode](#17-view-mode) | App | Show the same checks as a graph or a table |
| 18 | [Detail](#18-detail) | App | Explain the one thing the user selected |
| 19 | [Removal confirmation](#19-removal-confirmation) | App | Make forgetting a project a two-step act |
| 20 | [Escape ladder](#20-escape-ladder) | App | Undo one narrowing step per Escape |
| 21 | [Toast](#21-toast) | App | Confirm a finished command briefly |
| 22 | [Optic](#22-optic) | App | Show at a glance what Panoptes knows about a repository |
| 23 | [Zoom](#23-zoom) | App | Scale the whole window |

---

## Product concepts

### 1. Project

- **Purpose.** Name a set of folders the user's agents work in, so their
  checks can be seen together.
- **State.** `id`, `name`, `folders` (ordered paths), `created_at`.
- **Actions.** create(name, folders) · remove(id) · rename(id, name)
  (store only, see [M8](#m8-rename-exists-only-in-the-store)).
- **Operational principle.** After the user creates a project from some
  folders, it appears in the sidebar with its folder count and stays there
  across launches until they remove it; removing it never touches the
  folders.
- **Uses.** Repository (its folders hold them), Project store (persists it),
  Navigation (create selects it).
- **Code.** `panoptes-core/src/model.rs` `Project`, `ProjectId`;
  `panoptes-core/src/counts.rs` `ProjectCounts`, `counts`;
  `panoptes-app/src/state.rs` `Action::CreateProject`, `RemoveProject`;
  `panoptes-app/src/views/new_project.rs`.
- **Tests.** `counts::the_created_project_matches_the_prototype_header`;
  `store::add_returns_the_saved_project`, `remove_drops_and_saves`;
  app `store::create_project_becomes_a_command`,
  `a_created_project_is_selected_and_toasted_until_cleared`,
  `a_removed_project_is_toasted_and_the_next_one_shown`;
  `new_project::the_name_defaults_to_the_first_checked_folder`,
  `cmd_enter_creates_the_project_with_the_default_name`.
- **Certified.** [ ]
- **Owner's correction.**

### 2. Repository

- **Purpose.** Find the git repositories inside a project's folders: they
  are what has checks.
- **State.** None of its own: derived from the disk each time. A
  repository is a project folder that holds `.git` (directory or file), or
  a direct child of one that does, in folder order, without repeats.
- **Actions.** discover(folders) · select(project, repo) (Navigation).
- **Operational principle.** Put a git repository directly inside a project
  folder, and within one poll it is listed in the sidebar and gets a board.
- **Uses.** Board (one per repository), Watch (polls them), Folder tree
  (shares the `.git` test).
- **Code.** `panoptes-core/src/counts.rs` `repositories`, `is_git`;
  `panoptes-app/src/backend.rs` `repos`; `panoptes-app/src/workspace.rs`
  `repository_nodes`, `effective_selected`.
- **Tests.** `counts::repositories_are_the_folder_itself_and_its_git_children`,
  `repositories_among_children_are_counted_once`,
  `repositories_keep_the_project_folder_order`,
  `a_missing_folder_has_no_repositories`;
  `workspace::the_sidebar_lists_the_repositories_inside_each_project`,
  `only_a_repository_the_project_still_has_is_selected`,
  `a_selected_repository_the_project_lost_is_selected_nowhere`.
- **Muddles.** [M2](#m2-folder-and-repository-share-names),
  [M3](#m3-the-tree-marks-repositories-that-get-no-board).
- **Certified.** [ ]
- **Owner's correction.**

### 3. Folder tree

- **Purpose.** Let the user browse a project's folders as a tree, lazily.
- **State.** Per folder: its listed children (`TreeNode`: path, name,
  `is_git`, `has_children`); the set of expanded folders.
- **Actions.** list(folder) · toggle(folder).
- **Operational principle.** Expanding a folder lists its child
  directories, sorted, without `.git`, `node_modules` or `target`, at most
  200; collapsing and expanding again does not read the disk again.
- **Code.** `panoptes-core/src/tree.rs`; `panoptes-app/src/store.rs`
  `State.expanded`, `State.children`, `Action::ToggleTree`;
  `panoptes-app/src/workspace.rs` `tree_rows`, `root_node`;
  `panoptes-app/src/views/sidebar.rs`.
- **Tests.** `tree::the_panoptes_folder_lists_its_directories`,
  `a_folder_lists_at_most_two_hundred_children`,
  `skipped_names_and_files_are_left_out`,
  `links_count_only_when_they_resolve_to_a_directory`;
  app `store::a_folder_lists_its_children_on_first_expand_only`;
  `workspace::tree_rows_follow_expanded_folders_only`;
  `sidebar::the_folders_disclosure_shows_the_tree_and_keeps_expanding`.
- **Certified.** [ ]
- **Owner's correction.**

### 4. Check

- **Purpose.** One command a repository runs on itself, with every place and
  every way it runs, as one card.
- **State.** `command` (normalized; the identity within a repository),
  `name`, `what`, `category`, `triggers` (set), `sources` (sorted, no
  duplicates). Outside the model, a check is told apart by
  `CheckKey { repo, command }`, never by its name.
- **Actions.** None by the user: checks are derived when a board is built
  (merge findings with the same command). The user can only select one
  (Detail).
- **Operational principle.** If the pre-push hook and CI both run
  `cargo test`, the board shows one `cargo test` card carrying both Push and
  CI, with both source lines.
- **Uses.** Trigger, Category, Source, Known tool (its name and what),
  Alias and Script expansion (decide which commands are "the same").
- **Code.** `panoptes-core/src/model.rs` `Check`;
  `panoptes-core/src/checks/mod.rs` `normalize_command` (frozen);
  `panoptes-core/src/checks/board.rs` `make_check`, `describe`;
  `panoptes-app/src/project_graph.rs` `CheckKey`, `check_key`.
- **Tests.** `board::same_commands_merge_their_triggers_and_sorted_sources`,
  `an_unknown_command_is_named_by_its_first_word_in_runtime`,
  `a_script_is_named_and_filed_from_its_stem`,
  `a_script_what_is_its_header_comments_first_sentence`;
  `checks::commands_are_normalized_the_way_scripts_write_them`;
  app `tests::cards_are_keyed_by_repository_and_command_not_name`.
- **Muddles.** [M6](#m6-a-check-is-a-command-not-a-tool).
- **Certified.** [ ]
- **Owner's correction.**

### 5. Trigger

- **Purpose.** Say when a check runs, so the user can see what is automated
  and what relies on someone remembering.
- **State.** One of `Commit`, `Push`, `Ci`, `Scheduled`, `ByHand`,
  `AgentsTold`; the enum order is the order chips show.
- **Actions.** None by the user. Rule on a check: `ByHand` is removed when
  any of Commit, Push, CI or Scheduled is present, and added when none is.
- **Operational principle.** A `lint` script in `package.json` that no hook
  or workflow runs reads as "by hand"; once a pre-commit hook runs it, it
  reads as "commit" and "by hand" disappears.
- **Code.** `panoptes-core/src/model.rs` `Trigger`;
  `panoptes-core/src/checks/board.rs` `make_check`;
  `panoptes-core/src/checks/hooks.rs` `hook_trigger`, `stages_trigger`;
  `panoptes-core/src/checks/ci.rs` `triggers`;
  `panoptes-app/src/project_graph.rs` `TRIGGERS`, `trigger_label`.
- **Tests.** `board::by_hand_is_dropped_when_automated_and_added_when_not`;
  `hooks::pre_commit_stages_choose_the_trigger`;
  `ci::a_schedule_only_workflow_is_only_scheduled`,
  `a_dispatch_only_workflow_gives_nothing`;
  `project_graph::categories_and_triggers_keep_the_contracts_order`;
  app `tests::triggers_are_labelled_in_enum_order`.
- **Muddles.** [M1](#m1-trigger-mixes-three-different-questions).
- **Certified.** [ ]
- **Owner's correction.**

### 6. Category

- **Purpose.** Say what kind of thing a check guards, so a gap is visible
  (a repository with no Security column).
- **State.** One of `Style`, `Types`, `Tests`, `Build`, `Security`,
  `History`, `Runtime`; the enum order is the column order.
- **Actions.** None by the user: assigned when a check is described, from
  the known-tool table, else the script's file name, else `Runtime`.
- **Operational principle.** `cargo clippy` lands in Style and `cargo test`
  in Tests, so the matrix shows at once which repository lacks tests.
- **Code.** `panoptes-core/src/model.rs` `Category`;
  `panoptes-core/src/checks/known_tools.rs`;
  `panoptes-core/src/checks/board.rs` `script_category`.
- **Tests.** `known_tools::the_panoptes_commands_read_as_the_plan_says`,
  `the_plans_minimum_tools_are_all_known`;
  `board::empty_columns_are_left_out_and_the_rest_keep_category_order`.
- **Muddles.** [M7](#m7-category-is-both-a-filter-and-a-selection).
- **Certified.** [ ]
- **Owner's correction.**

### 7. Source

- **Purpose.** Point to the exact file and line a check was found in, and
  the instruction around it, so the user can trust and follow it.
- **State.** `file` (repository-relative), `line` (or none for a whole hook
  script), `note` (the agent instruction around the command).
- **Actions.** None by the user beyond selecting a source node (Detail).
- **Operational principle.** In the `panoptes` fixture, selecting the
  `sh scripts/smoke.sh` check lists `AGENTS.md:113` with its note "when the
  Pi adapter could be affected", so the user sees who asks for it and when.
- **Code.** `panoptes-core/src/model.rs` `SourceRef`;
  `panoptes-core/src/checks/agents.rs` (notes);
  `panoptes-app/src/project_graph.rs` `source_line`, `source_detail`.
- **Tests.** `agents` scanner tests (`every_fixture_repo_…` style, 6 tests);
  app `tests::source_lines_carry_the_line_and_the_summary_says_how_many`,
  `clicking_a_card_opens_every_source_and_note`;
  `project_graph::a_check_seen_twice_in_one_file_has_one_edge_and_one_caption`.
- **Certified.** [ ]
- **Owner's correction.**

### 8. Board

- **Purpose.** Everything one repository checks, grouped by category and
  counted, built only by reading files.
- **State.** `repo`, `columns` (category → checks, empty ones left out),
  `summary` (`total`, `push_and_ci`, `by_hand_only`), `scanned` (the files
  it was built from). A repository with no board yet is "not scanned"; an
  empty board is "scanned, no checks".
- **Actions.** build(repo) (the scan: four scanners → findings → merged
  checks).
- **Operational principle.** Build the board for this repository's own
  fixture and it equals `fixtures/boards/panoptes.json`, card for card.
- **Uses.** Finding, Script expansion, Alias, Known tool, Check.
- **Code.** `panoptes-core/src/model.rs` `CheckBoard`, `BoardSummary`;
  `panoptes-core/src/checks/mod.rs` `scan_repo`;
  `panoptes-core/src/checks/board.rs` `build_board`, `summarize`;
  `panoptes-app/src/state.rs` `FolderBoard`.
- **Tests.** `checks::the_panoptes_repo_scans_to_the_expected_board`,
  `an_empty_repo_scans_to_an_empty_board`;
  `board::the_panoptes_fixture_builds_the_expected_board`,
  `summary_and_scanned_cover_every_finding_and_check`;
  `model::the_expected_panoptes_board_reads_as_a_board`;
  app `tests::an_unscanned_repository_says_so_and_a_scanned_empty_one_says_no_checks`,
  `the_board_header_lists_every_scanned_file_when_opened`.
- **Muddles.** [M4](#m4-a-board-only-notices-files-it-already-found-something-in),
  [M5](#m5-scanned-is-the-only-scan-state).
- **Certified.** [ ]
- **Owner's correction.**

### 9. Watch

- **Purpose.** Keep every board current without the user asking, and cheap
  enough to run every two seconds.
- **State.** The projects as last loaded; per repository, the cached board
  and the mtimes of its `scanned` files. Output: a whole `Snapshot`
  (projects + boards) per poll.
- **Actions.** poll · run(command) (create or remove project, then poll at
  once).
- **Operational principle.** Edit a hook that a board was built from, and
  within one poll that board is rebuilt; leave everything alone and nothing
  is rescanned.
- **Code.** `panoptes-app/src/backend.rs` `Poller`, `Backend`, `Command`,
  `Outcome`, `Update`; `panoptes-core/src/model.rs` `Snapshot`;
  `panoptes-app/src/workspace.rs` `POLL_EVERY`, `sources`.
- **Tests.** `backend::a_board_is_rebuilt_only_when_a_scanned_file_changes`,
  `a_repository_inside_a_project_folder_gets_a_board`,
  `a_created_project_is_in_the_next_snapshot_and_its_repo_gets_a_board`,
  `a_removed_project_and_its_board_leave_the_next_snapshot`,
  `the_thread_answers_a_command_with_a_snapshot`.
- **Muddles.** [M4](#m4-a-board-only-notices-files-it-already-found-something-in).
- **Certified.** [ ]
- **Owner's correction.**

## Mechanisms

### 10. Finding

- **Purpose.** One raw sighting of a command in one source, before checks
  are merged, so every scanner has one simple output.
- **State.** `command`, `trigger`, `source`, `label`.
- **Actions.** scan(repo) by each of four scanners: git hooks (hook
  directory, lefthook, pre-commit), CI workflows, agent docs (`AGENTS.md`,
  `CLAUDE.md`, `.cursor/rules`), manual checks (`package.json`/`Makefile`
  `test`, `lint`, `typecheck`).
- **Operational principle.** Each scanner, run on a fixture repository,
  emits exactly the findings in `fixtures/findings/<repo>.json`.
- **Code.** `panoptes-core/src/model.rs` `CheckFinding`, `CheckScanner`;
  `panoptes-core/src/checks/{hooks,ci,agents,manifests}.rs`.
- **Tests.** `hooks::every_fixture_repo_gives_its_expected_hooks`;
  `ci::every_fixture_repo_gives_its_expected_findings`;
  `manifests::every_fixture_repo_gives_its_expected_manual_checks`;
  `model::every_expected_finding_file_reads_as_findings`; plus each
  scanner's rule tests (hooks 7, ci 7, agents 6, manifests 8).
- **Certified.** [ ]
- **Owner's correction.**

### 11. Script expansion

- **Purpose.** See through `sh scripts/check.sh` to the commands it runs,
  so a hook that calls a script merges with CI that runs the same commands.
- **State.** `ScriptStep` (`command`, `file`, `line`); depth limit 3.
- **Actions.** steps(repo, script) → steps, or none when the script is more
  than a plain list of commands (then the call stays as it is).
- **Code.** `panoptes-core/src/model.rs` `ScriptStep`, `ScriptReader`;
  `panoptes-core/src/checks/scripts.rs`; `board.rs` `expand`.
- **Tests.** `scripts::every_fixture_script_reads_as_expected`,
  `scripts_that_are_not_a_plain_list_give_none`,
  `calls_are_replaced_by_the_called_scripts_steps`,
  `calls_are_followed_three_scripts_deep`,
  `a_script_calling_itself_stops_at_the_depth_limit` (11 in all).
- **Certified.** [ ]
- **Owner's correction.**

### 12. Alias

- **Purpose.** Treat `npm test`, `pnpm lint` or `make lint` and the command
  they stand for as one check.
- **State.** None of its own: read from the root `package.json` scripts and
  `Makefile` targets, with the package manager settled by lockfile.
- **Actions.** resolve(repo, command) → body, or none.
- **Code.** `panoptes-core/src/model.rs` `AliasResolver`;
  `panoptes-core/src/checks/manifests.rs` `PackageAliases`; `board.rs`
  `resolve`.
- **Tests.** `manifests::every_fixture_alias_resolves_as_expected`;
  `board::an_alias_merges_with_the_command_it_runs`.
- **Certified.** [ ]
- **Owner's correction.**

### 13. Known tool

- **Purpose.** Give a command a human name, a category and a one-line
  description, looking past launchers (`npx`, `uv run`, `python -m`).
- **State.** The static table `KNOWN_TOOLS` (prefix words, name, category,
  what), most specific first; the launcher list.
- **Actions.** lookup(command).
- **Code.** `panoptes-core/src/checks/known_tools.rs`.
- **Tests.** `known_tools::the_panoptes_commands_read_as_the_plan_says`,
  `launchers_are_looked_through_and_specific_rows_win`,
  `the_plans_minimum_tools_are_all_known`.
- **Certified.** [ ]
- **Owner's correction.**

### 14. Project store

- **Purpose.** Keep projects across launches, and never lose them silently.
  The only thing Panoptes writes.
- **State.** One versioned JSON file (`{ "version": 1, "projects": [...] }`)
  in Application Support (`dev/` for debug builds).
- **Actions.** open · add · rename · remove. Every change is an atomic
  write; an unreadable file is moved to `.bak` and the store starts empty.
- **Code.** `panoptes-core/src/store.rs`; `panoptes-app/src/workspace.rs`
  `StoredProjects`; `panoptes-app/src/backend.rs` `ProjectRepo`.
- **Tests.** All 14 in `store.rs`, e.g. `projects_survive_a_reopen`,
  `the_atomic_write_leaves_no_temp_file`,
  `a_corrupt_file_is_kept_as_bak_and_the_store_starts_empty`,
  `an_older_backup_is_not_overwritten`; app
  `workspace::stored_projects_save_and_reload`; the read-only rule is
  enforced by `scripts/check-readonly.sh`.
- **Certified.** [ ]
- **Owner's correction.**

## App concepts

### 15. Navigation

- **Purpose.** Decide what the main area shows and which repository a
  project page is narrowed to.
- **State.** `Screen` (`Welcome`, `NewProject`, `Project(id)`);
  `selected_repo`.
- **Actions.** open / leave new project · select project · select
  repository · (automatic) show the first project on launch, show the next
  one when the shown project is removed.
- **Code.** `panoptes-app/src/state.rs` `Screen`, `Action`;
  `panoptes-app/src/store.rs` `State::apply`, `receive`;
  `panoptes-app/src/workspace.rs` `crumb`, `first_selection`,
  `effective_selected`, `page_model`.
- **Tests.** app `store::new_project_opens_and_back_goes_home`,
  `selecting_a_repository_shows_its_project_and_checks`,
  `a_selected_project_that_disappears_goes_back_to_welcome`;
  `workspace::the_crumb_names_the_screen_or_the_project`,
  `the_first_project_is_selected_only_from_the_welcome_screen`,
  `selecting_a_repository_shows_only_its_board`.
- **Muddles.** [M7](#m7-category-is-both-a-filter-and-a-selection).
- **Certified.** [ ]
- **Owner's correction.**

### 16. Filters

- **Purpose.** Narrow a project page to the checks of interest, the same way
  in every view, and say how many are left.
- **State.** `query` (text), `triggers` (any-of set), `category` (at most
  one). Separately, the sidebar's repository filter (⌘P) narrows the
  sidebar only.
- **Actions.** type query · toggle trigger chip · set / clear category ·
  clear filters.
- **Operational principle.** Pick the Push chip, and the graph, the table,
  the counts and the "N of M checks" line all show only checks that run on
  push.
- **Code.** `panoptes-app/src/project_graph.rs` `Filters`, `visible_checks`,
  `matched_checks`, `trigger_counts`, `filtered_line`;
  `panoptes-app/src/views/project/filters.rs`;
  `panoptes-app/src/views/sidebar.rs` (repository filter).
- **Tests.** `project_graph::the_text_query_matches_repositories_checks_and_sources`,
  `the_filters_narrow_by_category_and_trigger_together`,
  `the_counts_are_of_the_page_and_of_what_the_filters_keep`;
  app `tests::the_filter_narrows_the_page_and_shows_n_of_total`,
  `the_search_narrows_every_view_and_clears`;
  `sidebar::the_filter_shows_only_matching_repositories`.
- **Certified.** [ ]
- **Owner's correction.**

### 17. View mode

- **Purpose.** Show the same checks as a graph (relations) or a table
  (coverage), at both zoom levels: every repository, or one.
- **State.** `Mode` (`Graph` default, `Table`). Derived models: `Matrix`
  (repository × category cells: count, `–` absent, `?` not scanned),
  `OverviewGraph` (repositories → categories), `RepoGraph` (sources →
  checks → triggers).
- **Actions.** toggle mode.
- **Code.** `panoptes-app/src/views/project/mod.rs` `Mode`;
  `panoptes-app/src/project_graph.rs` `matrix`, `overview_graph`,
  `check_graph`; `views/project/graph.rs`, `table.rs`.
- **Tests.** `project_graph::the_matrix_has_a_row_per_repository_and_a_cell_per_category`,
  `the_overview_graph_links_each_repository_to_its_categories`,
  `the_repository_graph_lanes_sources_checks_and_triggers`,
  `the_repository_graph_is_the_same_for_the_same_page`; app
  `tests::the_page_starts_on_the_graph_and_the_toggle_switches_to_the_table`.
- **Certified.** [ ]
- **Owner's correction.**

### 18. Detail

- **Purpose.** Explain the one thing the user selected: a check's command
  and sources, a source's or trigger's checks, a category's or
  repository's counts.
- **State.** `Selection` (`None`, `Check`, `Source`, `Trigger`,
  `Repository`, `Category`), page-local.
- **Actions.** select · clear. The panel says when the filters hide the
  selection.
- **Code.** `panoptes-app/src/views/project/mod.rs` `Selection`;
  `panoptes-app/src/project_graph.rs` `Detail`, `check_detail`,
  `source_detail`, `trigger_detail`, `category_detail`,
  `repository_detail`; `views/project/detail.rs`.
- **Tests.** `project_graph::details_say_what_a_selection_holds`; app
  `tests::selecting_a_check_node_shows_its_detail`,
  `a_source_and_a_trigger_node_list_the_checks_they_connect_to`,
  `the_detail_says_when_a_filter_hides_its_selection`.
- **Muddles.** [M7](#m7-category-is-both-a-filter-and-a-selection).
- **Certified.** [ ]
- **Owner's correction.**

### 19. Removal confirmation

- **Purpose.** Make forgetting a project a two-step act.
- **State.** `confirm_remove` (the project waiting for confirmation).
- **Actions.** ask · cancel (or any other action except toggling the tree)
  · confirm.
- **Code.** `panoptes-app/src/store.rs` `State.confirm_remove`;
  `panoptes-app/src/state.rs` `AskRemoveProject`, `CancelRemoveProject`,
  `RemoveProject`.
- **Tests.** app `store::remove_asks_first_and_any_other_action_cancels`;
  `tests::remove_asks_and_the_confirm_removes_or_cancels`,
  `one_press_on_remove_dispatches_remove_once`;
  `workspace::a_confirmed_remove_forgets_the_project_and_shows_the_next`.
- **Certified.** [ ]
- **Owner's correction.**

### 20. Escape ladder

- **Purpose.** Let one key back out of any narrowing, one step per press,
  never two at once.
- **State.** None of its own: reads `EscapeContext` (what is open) and
  picks the first `EscapeStep` that applies: cancel remove → sidebar query →
  page query → selection → filters → file lists → all repositories.
- **Code.** `panoptes-app/src/workspace.rs` `EscapeStep`, `EscapeContext`,
  `escape_step`.
- **Tests.** `workspace::escape_takes_one_step_at_a_time_in_precedence_order`
  and the other nine `escape_*` tests in `workspace.rs`.
- **Certified.** [ ]
- **Owner's correction.**

### 21. Toast

- **Purpose.** Confirm a finished command ("Created panoptes") briefly.
- **State.** `toast` (`id`, `text`), shown for 2.2 s; a newer toast's id
  keeps an older timer from clearing it.
- **Code.** `panoptes-app/src/store.rs` `Toast`, `TOAST_FOR`,
  `clear_toast`; `views/toast.rs`.
- **Tests.** app `store::a_created_project_is_selected_and_toasted_until_cleared`,
  `a_removed_project_is_toasted_and_the_next_one_shown`.
- **Certified.** [ ]
- **Owner's correction.**

### 22. Optic

- **Purpose.** Show at a glance what Panoptes knows about a repository,
  never whether a check passed.
- **State.** `OpticState` (five states: running, waiting, idle, done,
  failed); the watchroom uses two: done (scanned), idle (not yet).
- **Code.** `panoptes-app/src/optic.rs` `OpticState`, `for_scan`.
- **Tests.** `optic::a_scanned_repository_is_done_and_an_unscanned_one_idle`
  and the 9 drawing tests in `optic.rs`.
- **Muddles.** [M5](#m5-scanned-is-the-only-scan-state).
- **Certified.** [ ]
- **Owner's correction.**

### 23. Zoom

- **Purpose.** Scale the whole window with ⌘+, ⌘- and ⌘0, since GPUI has no
  page zoom.
- **State.** The current zoom factor; every length goes through
  `crate::zoom::px`.
- **Code.** `panoptes-app/src/zoom.rs`.
- **Tests.** The 2 tests in `zoom.rs`.
- **Certified.** [ ]
- **Owner's correction.**

---

## Muddles

Places where the code mixes concepts, or names one thing two ways. None is
fixed here; each needs the owner's call.

### M1. Trigger mixes three different questions

`Trigger` answers "when does it run?" (Commit, Push, CI, Scheduled), "does
anything run it?" (`ByHand`, derived as the absence of the first four) and
"who is told to run it?" (`AgentsTold`). Because `AgentsTold` is not counted
as automated, a check that only `AGENTS.md` mentions carries both
`AgentsTold` and `ByHand`, and the Trigger chips mix a schedule with an
audience. *Question:* is "agents are told to" a trigger, or a separate
concept (say, Instruction) that a check can have alongside its triggers?

### M2. Folder and Repository share names

The page model's `FolderBoard.folder` holds a repository path,
`Filters::keeps_repository(folder)` takes a repository, and the sidebar's
repositories are `TreeNode`s, the folder-tree type. A project has folders;
its boards belong to repositories. *Question:* should the code say
"repository" wherever it means one (a change to the frozen `state.rs`)?

### M3. The tree marks repositories that get no board

The folder tree marks `.git` at any depth (`tree::children`), but a
repository only gets a board when it is a project folder or its direct child
(`counts::repositories`). A repository two levels down shows a `git` badge
in Folders and is absent from the repository list and the page. *Question:*
is one level the intended rule, and if so should the tree say so?

### M4. A board only notices files it already found something in

`Poller::poll` rebuilds a board when the mtime of a file in
`board.scanned` changes, and `scanned` holds only files that produced a
finding. So a new workflow, a newly created `AGENTS.md`, or any check added
to a repository whose board was empty is not picked up until some
already-scanned file changes or the app restarts. This reads like a bug
rather than a muddle; it is not covered by a test. *Question:* should
"what could hold checks" (the candidate files and directories) be part of
the Board's state, separate from "what did"?

### M5. "Scanned" is the only scan state

A repository is "not scanned" (no board yet) or "scanned" (a board). A file
that cannot be read, or a script the reader gives up on, quietly yields
nothing, so "scanned, no checks" and "scanned, could not read" look the
same. Meanwhile the optic carries running, waiting and failed states the
watchroom never uses, and "done" means scanned, a word that also suggests a
passing run. *Question:* does a Scan deserve its own concept (with "could
not read" as an outcome), or is silence the intended behaviour?

### M6. A check is a command, not a tool

A check's identity is its normalized command in one repository. `cargo
clippy --workspace` and `cargo clippy --all-targets` are two checks with the
same name; the same command in two repositories is two checks. The app keys
view state by `(repo, command)` for this reason. *Question:* is "one card
per distinct command" how you think of a check, or would you rather see one
per tool?

### M7. Category is both a filter and a selection

Clicking a category node sets the category filter *and* selects the
category for Detail; a matrix cell selects a repository (Navigation, held in
the store) and keeps a category (Filters, held in the page). One click thus
changes up to three concepts held in two places. *Question:* should a click
change exactly one concept, with the rest following from sync rules?

### M8. Rename exists only in the store

`ProjectStore::rename` is implemented and tested, but no `Action` or backend
`Command` reaches it, so a user cannot rename a project. *Question:* keep it
as an unexposed capability, add the action, or remove it?

### M9. The summary bakes one question into the frozen model

`BoardSummary` counts `push_and_ci` and `by_hand_only`, and the matrix row
separately counts `ci`. These are particular questions about coverage,
fixed in the frozen contract. *Question:* are these the coverage questions
you want answered, or should the summary be derived in the app from
triggers?
