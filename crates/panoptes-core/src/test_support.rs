//! Generators for property tests over the file trees turns and checkpoints
//! record. Dev-dependencies are visible only to a crate's own tests, so each
//! test crate keeps the generator families it consumes:
//! `panoptes-app/src/model/test_support.rs` holds the harness-event and
//! session strategies, and this module holds what core consumers (undo,
//! claim checks, tree diffs) need: file trees.

use std::collections::BTreeMap;

use proptest::prelude::*;

/// A relative path inside one worktree: a short name under a source or test
/// directory, occasionally at the root.
pub fn arb_path() -> impl Strategy<Value = String> {
    prop_oneof![
        "[a-f]\\.rs",
        "[a-f]\\.rs".prop_map(|name| format!("src/{name}")),
        "[a-f]\\.rs".prop_map(|name| format!("tests/{name}")),
    ]
}

/// A small text file: one to four non-empty lines.
pub fn arb_file_body() -> impl Strategy<Value = String> {
    prop::collection::vec("[a-z]{1,8}", 1..5).prop_map(|lines| lines.join("\n"))
}

/// A tree of up to `max_files` distinct paths with non-empty bodies. Paths
/// are distinct by construction, the way a real worktree is.
pub fn arb_file_tree(max_files: usize) -> impl Strategy<Value = BTreeMap<String, String>> {
    (1usize..=max_files).prop_flat_map(move |max| {
        prop::collection::hash_set(arb_path(), 1..=max).prop_flat_map(move |paths| {
            let paths: Vec<String> = paths.into_iter().collect();
            prop::collection::vec(arb_file_body(), paths.len())
                .prop_map(move |bodies| paths.iter().cloned().zip(bodies).collect())
        })
    })
}

/// The scripts command discovery looks for inside a `package.json`.
const CHECK_SCRIPTS: [&str; 4] = ["test", "build", "lint", "typecheck"];

/// The `Makefile` targets command discovery looks for.
const CHECK_TARGETS: [&str; 3] = ["test", "build", "lint"];

/// Every lockfile discovery maps to a package manager.
const CHECK_LOCKFILES: [&str; 5] = [
    "pnpm-lock.yaml",
    "yarn.lock",
    "package-lock.json",
    "bun.lockb",
    "bun.lock",
];

/// The `pyproject.toml` shapes that matter: absent, configuring pytest, and
/// declaring only a build backend.
const CHECK_PYPROJECTS: [Option<&str>; 3] = [
    None,
    Some("[tool.pytest.ini_options]\naddopts = \"-q\"\n"),
    Some("[build-system]\nrequires = [\"hatchling\"]\n"),
];

/// A random script table for a generated `package.json`.
fn arb_scripts() -> impl Strategy<Value = BTreeMap<String, String>> {
    prop::collection::hash_map(
        prop::sample::select(CHECK_SCRIPTS.to_vec()),
        "[a-z][a-z :.-]{1,12}",
        0..=CHECK_SCRIPTS.len(),
    )
    .prop_map(|scripts| {
        scripts
            .into_iter()
            .map(|(name, body)| (name.to_string(), body))
            .collect()
    })
}

/// A `package.json` with a random subset of the scripts discovery looks for
/// and, sometimes, a name a scoped claim can match.
pub fn arb_package_json() -> impl Strategy<Value = String> {
    (prop::option::of("[a-z][a-z0-9-]{1,8}"), arb_scripts()).prop_map(|(name, scripts)| {
        let mut manifest = serde_json::Map::new();
        if let Some(name) = name {
            manifest.insert("name".to_string(), name.into());
        }
        let scripts = scripts
            .into_iter()
            .map(|(name, body)| (name, serde_json::Value::from(body)))
            .collect();
        manifest.insert("scripts".to_string(), serde_json::Value::Object(scripts));
        serde_json::Value::Object(manifest).to_string()
    })
}

/// A workspace package under `packages/`, with the path a tree stores it at.
fn arb_nested_package() -> impl Strategy<Value = (String, String)> {
    (
        prop::sample::select(vec!["api", "web", "tools"]),
        arb_package_json(),
    )
        .prop_map(|(directory, manifest)| (format!("packages/{directory}/package.json"), manifest))
}

/// A `Makefile` defining a random subset of the targets discovery looks for,
/// or none of them.
fn arb_makefile() -> impl Strategy<Value = String> {
    prop::collection::hash_set(
        prop::sample::select(CHECK_TARGETS.to_vec()),
        0..=CHECK_TARGETS.len(),
    )
    .prop_map(|targets| {
        targets
            .into_iter()
            .map(|target| format!("{target}:\n\ttrue\n"))
            .collect::<Vec<String>>()
            .join("\n")
    })
}

/// A repository tree shaped like the fixtures command discovery reads: any
/// mix of manifests, lockfiles and workspace packages. Used by the discovery
/// properties, where the interesting question is what the mix does to the
/// answer, not which manifest won.
pub fn arb_check_tree() -> impl Strategy<Value = BTreeMap<String, String>> {
    (
        prop::option::of(arb_package_json()),
        prop::collection::vec(arb_nested_package(), 0..3),
        prop::option::of(prop::sample::select(CHECK_LOCKFILES.to_vec())),
        prop::option::of(arb_makefile()),
        prop::sample::select(CHECK_PYPROJECTS.to_vec()),
        any::<bool>(),
        any::<bool>(),
    )
        .prop_map(
            |(root, nested, lockfile, makefile, pyproject, cargo, go_mod)| {
                let mut files = BTreeMap::new();
                if let Some(root) = root {
                    files.insert("package.json".to_string(), root);
                }
                for (path, manifest) in nested {
                    files.insert(path, manifest);
                }
                if let Some(lockfile) = lockfile {
                    files.insert(lockfile.to_string(), String::new());
                }
                if let Some(makefile) = makefile {
                    files.insert("Makefile".to_string(), makefile);
                }
                if let Some(pyproject) = pyproject {
                    files.insert("pyproject.toml".to_string(), pyproject.to_string());
                }
                if cargo {
                    files.insert(
                        "Cargo.toml".to_string(),
                        "[package]\nname = \"app\"\n".to_string(),
                    );
                }
                if go_mod {
                    files.insert("go.mod".to_string(), "module example.com/app\n".to_string());
                }
                files
            },
        )
}

/// Property tests over temporary git repositories. Every case spawns real git
/// several times, so these are the slow properties the `slow-props` feature is
/// for: a few cases run by default, the full set under the feature.
#[cfg(test)]
mod git_props {
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use super::*;
    use crate::changes::{self, DiffOptions, FileStatus, TreeRange};

    /// Case count for the git-backed property: few by default, the full
    /// set once `slow-props` is on.
    fn case_config() -> proptest::test_runner::Config {
        proptest::test_runner::Config {
            cases: if cfg!(feature = "slow-props") { 24 } else { 6 },
            ..proptest::test_runner::Config::default()
        }
    }

    /// The caller's git state, for the isolation regression below: config
    /// bytes, HEAD, every ref file (plus packed-refs) and the worktree
    /// status. Everything is read by content so a helper that merely touches
    /// the caller still counts as clean; a helper that writes into it cannot
    /// escape the comparison.
    #[derive(Debug, PartialEq, Eq)]
    struct CallerState {
        config: Vec<u8>,
        head: Vec<u8>,
        refs: Vec<(String, Vec<u8>)>,
        status: String,
    }

    fn caller_snapshot(caller: &Path) -> CallerState {
        let read = |path: &Path| std::fs::read(path).unwrap_or_default();
        let mut refs: Vec<(String, Vec<u8>)> = Vec::new();
        let mut stack = vec![caller.join(".git/refs")];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir)
                .unwrap_or_else(|error| panic!("refs read {}: {error}", dir.display()))
            {
                let path = entry.expect("refs entry").path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    refs.push((path.to_string_lossy().into_owned(), read(&path)));
                }
            }
        }
        refs.push(("packed-refs".into(), read(&caller.join(".git/packed-refs"))));
        refs.sort();
        CallerState {
            config: read(&caller.join(".git/config")),
            head: read(&caller.join(".git/HEAD")),
            refs,
            status: git(caller, &["status", "--porcelain"]),
        }
    }

    fn git(repo: &Path, args: &[&str]) -> String {
        // Panoptes' command scrubbing matters here: without it the ambient
        // GIT_DIR of a git hook or a `git rebase -x check.sh` run would
        // redirect every write into that repository instead of the temp one.
        let output = crate::git::command()
            .arg("-C")
            .arg(repo)
            .args(args)
            .output()
            .expect("git started");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).expect("git output utf-8")
    }

    /// Writes `files` into `repo` and records the tree: paths from
    /// `previous` that are gone are removed first, so `git add -A` picks up
    /// deletions exactly as a worktree edit would.
    fn materialize(
        repo: &Path,
        previous: &BTreeMap<String, String>,
        files: &BTreeMap<String, String>,
    ) -> String {
        for path in previous.keys() {
            let _ = std::fs::remove_file(repo.join(path));
        }
        for (path, body) in files {
            let target = repo.join(path);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).expect("directory created");
            }
            std::fs::write(&target, body).expect("file written");
        }
        git(repo, &["add", "-A"]);
        git(repo, &["write-tree"]).trim().to_string()
    }

    /// Isolation regression for the helpers above. `git rebase -x` run
    /// inside a worktree exports `GIT_DIR` to every child it execs (hooks
    /// export more of the same: `GIT_WORK_TREE`, `GIT_INDEX_FILE`,
    /// `GIT_COMMON_DIR`), and Git obeys `GIT_DIR` over `-C` — an earlier
    /// version of `git` here used plain `Command::new("git")`, so this
    /// property's `init`, `config` and staging calls landed in the caller's
    /// repository: it re-initialized the shared gitdir, flipped `core.bare`
    /// to true and set the test identity in the caller's config. The test
    /// reuses the fresh-child-process pattern of
    /// `git::tests::inherited_git_dir_does_not_redirect_git`, because
    /// environment changes are process-global and the harness runs tests in
    /// threads: the child runs the property's exact helper steps with
    /// `GIT_DIR` and friends pointed at a stand-in caller and requires the
    /// caller (its HEAD, refs, config and worktree) to stay exactly as it
    /// was, while every write lands in the temporary repository.
    #[test]
    fn temp_repo_helper_cannot_mutate_a_caller_when_git_dir_points_at_it() {
        const CALLER: &str = "PANOPTES_PROPS_CALLER_REPO";
        if let Some(caller) = std::env::var_os(CALLER) {
            let caller = PathBuf::from(caller);
            let before = caller_snapshot(&caller);

            // The property's own helper steps, run against a fresh temporary
            // repository while the caller is the repository on the wire.
            let repo = tempfile::tempdir().expect("temporary repository created");
            git(repo.path(), &["init", "--quiet", "--initial-branch=trunk"]);
            git(repo.path(), &["config", "user.name", "Props"]);
            git(repo.path(), &["config", "user.email", "props@example.com"]);
            let tree = materialize(
                repo.path(),
                &BTreeMap::new(),
                &BTreeMap::from([("a.rs".to_string(), "line".to_string())]),
            );

            // The caller did not move: HEAD, refs, config and worktree are
            // exactly what they were before the helper ran.
            let after = caller_snapshot(&caller);
            assert_eq!(
                after, before,
                "the helper wrote into the caller under redirected GIT_* env"
            );

            // And the writes went where the property wanted them instead.
            let temp_config =
                std::fs::read_to_string(repo.path().join(".git/config")).expect("config read");
            assert!(
                temp_config.contains("props@example.com"),
                "the test identity never reached the temporary repository"
            );
            assert_eq!(
                git(repo.path(), &["cat-file", "-t", tree.trim()]).trim(),
                "tree",
                "the recorded tree is not in the temporary repository's object store"
            );
            return;
        }

        // Parent process: a committed stand-in caller with its own identity,
        // handed to the child as the repository the leaked env points at.
        let root = tempfile::tempdir().expect("caller sandbox created");
        let caller = root.path().join("caller");
        std::fs::create_dir_all(&caller).expect("caller directory created");
        git(&caller, &["init", "--quiet", "--initial-branch=trunk"]);
        git(&caller, &["config", "user.name", "Caller"]);
        git(&caller, &["config", "user.email", "caller@example.com"]);
        std::fs::write(caller.join("kept.rs"), "kept\n").expect("file written");
        git(&caller, &["add", "-A"]);
        git(&caller, &["commit", "--quiet", "-m", "stand-in"]);

        let test = concat!(
            "test_support::git_props::",
            "temp_repo_helper_cannot_mutate_a_caller_when_git_dir_points_at_it"
        );
        let result = Command::new(std::env::current_exe().expect("test binary"))
            .args(["--exact", test, "--test-threads=1"])
            .env(CALLER, &caller)
            .env("GIT_DIR", caller.join(".git"))
            .env("GIT_WORK_TREE", &caller)
            .env("GIT_INDEX_FILE", caller.join(".git/index"))
            .env("GIT_COMMON_DIR", caller.join(".git"))
            .output()
            .expect("child test started");
        assert!(
            result.status.success(),
            "child failed:\n{}{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
    }

    proptest! {
        #![proptest_config(case_config())]

        #[test]
        fn tree_diff_lists_only_the_changes_that_were_made(
            before in arb_file_tree(6),
            after in arb_file_tree(6),
        ) {
            let repo = tempfile::tempdir().expect("temporary repository created");
            git(repo.path(), &["init", "--quiet", "--initial-branch=trunk"]);
            git(repo.path(), &["config", "user.name", "Props"]);
            git(repo.path(), &["config", "user.email", "props@example.com"]);
            let from = materialize(repo.path(), &BTreeMap::new(), &before);
            let to = materialize(repo.path(), &before, &after);
            let changes = changes::diff(
                repo.path(),
                &TreeRange { from, to },
                DiffOptions::default(),
            )
            .expect("tree diff computed");

            let mut expected: Vec<(String, FileStatus)> = Vec::new();
            for (path, body) in &before {
                match after.get(path) {
                    None => expected.push((path.clone(), FileStatus::Deleted)),
                    Some(other) => {
                        if other != body {
                            expected.push((path.clone(), FileStatus::Modified));
                        }
                    }
                }
            }
            for path in after.keys() {
                if !before.contains_key(path) {
                    expected.push((path.clone(), FileStatus::Added));
                }
            }
            expected.sort_by(|a, b| a.0.cmp(&b.0));

            let mut listed: Vec<(String, FileStatus)> = changes
                .files
                .iter()
                .map(|file| (file.path.clone(), file.status))
                .collect();
            listed.sort_by(|a, b| a.0.cmp(&b.0));
            prop_assert_eq!(listed, expected.clone());
            prop_assert_eq!(changes.totals.files, expected.len());
            for file in &changes.files {
                match file.status {
                    FileStatus::Added => prop_assert_eq!(
                        file.added as usize,
                        after[&file.path]
                            .split('\n')
                            .count()
                    ),
                    FileStatus::Deleted => prop_assert_eq!(
                        file.removed as usize,
                        before[&file.path]
                            .split('\n')
                            .count()
                    ),
                    _ => {}
                }
            }
        }
    }
}
