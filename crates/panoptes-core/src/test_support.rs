//! Generators for property tests over repository trees that define checks.

use std::collections::BTreeMap;

use proptest::prelude::*;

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
