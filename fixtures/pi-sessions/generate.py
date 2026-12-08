"""Writes the fake Pi session folder in this directory from the prototype's
data: 26 folders, the 8 recent sessions it shows, filler sessions so each
folder has its session count, and three sessions whose folders the index
must leave out (a worktree and two temp paths). Run it with python3 from
anywhere; it rewrites sessions/ and manifest.json. `~` is written as @HOME@,
which tests replace with their own home folder."""

import json
import os
import shutil
from datetime import datetime, timedelta, timezone

HERE = os.path.dirname(os.path.abspath(__file__))

# path, session count, last active (UTC), is a git repo
FOLDERS = [
    ("~/code/brenock", 19, "2026-12-08T18:00:00Z", False),
    ("~/code/brenock/brenock.one.prototypes", 1, "2026-12-08T17:00:00Z", True),
    ("~", 11, "2026-12-08T16:00:00Z", False),
    ("~/code/personal/panoptes", 27, "2026-12-08T15:00:00Z", True),
    ("~/code", 1, "2026-12-07T12:00:00Z", False),
    ("~/.config/rex", 1, "2026-12-07T11:00:00Z", False),
    ("~/code/brenock/brenock.tenant", 50, "2026-12-07T10:00:00Z", True),
    ("~/Downloads/migration-plan", 1, "2026-12-03T12:00:00Z", False),
    ("~/code/brenock/brenock.shared", 16, "2026-12-02T12:00:00Z", True),
    ("~/code/personal/vencanja-frontend", 5, "2026-11-29T12:00:00Z", True),
    ("~/code/personal/pi-hooks", 1, "2026-11-23T12:00:00Z", True),
    ("~/code/personal/packaging-pdf-review", 11, "2026-10-22T12:00:00Z", True),
    ("~/code/brenock/brenock.vendor", 57, "2026-10-21T12:00:00Z", True),
    ("~/code/personal/mnemos", 6, "2026-10-20T12:00:00Z", True),
    ("~/code/brenock/brenock.admin", 11, "2026-10-19T12:00:00Z", True),
    ("~/code/agents", 8, "2026-10-06T12:00:00Z", True),
    ("~/code/brenock/port-classification", 3, "2026-10-02T12:00:00Z", False),
    ("~/code/movarok/port-classification", 9, "2026-10-01T12:00:00Z", True),
    ("~/code/personal/tomato-cli", 5, "2026-09-26T12:00:00Z", True),
    ("~/code/personal", 1, "2026-09-22T12:00:00Z", False),
    ("~/code/personal/csrnet-mcnn-crowd-counting", 16, "2026-09-17T12:00:00Z", True),
    ("~/code/personal/exTransact", 2, "2026-08-24T12:00:00Z", True),
    ("~/code/personal/prezentacija", 1, "2026-08-23T12:00:00Z", False),
    ("~/Desktop", 1, "2026-08-12T12:00:00Z", False),
    ("~/code/movarok/agent-mock-service", 16, "2026-08-04T12:00:00Z", True),
    ("~/code/movarok/ams-experiment", 1, "2026-07-20T12:00:00Z", False),
]

# The prototype's recent sessions: id, folder, first prompt, prompts, last active.
RECENT = [
    ("01a255d6", "~/code/brenock/brenock.one.prototypes", "what mechanism do we have for capturing bussines", 24, "2026-12-08T17:00:00Z"),
    ("01a255c9", "~", "lets check our storage", 5, "2026-12-08T16:00:00Z"),
    ("01a250d4", "~/code/brenock", "Read c4docs/plans/kendo-react-16-to-18-kicko", 25, "2026-12-08T18:00:00Z"),
    ("01a2557c", "~/code/brenock", "give me the all repo listing with npm content", 3, "2026-12-08T17:30:00Z"),
    ("01a2510f", "~/code/personal/panoptes", "You are the orchestrator of the Panoptes revamp", 2, "2026-12-08T15:00:00Z"),
    ("01a254f8", "~", "why i can't use new ergo cloud model on the olla", 5, "2026-12-08T15:40:00Z"),
    ("01a254fc", "~", "Reply with exactly: ok", 1, "2026-12-08T15:20:00Z"),
    ("01a251b3", "~/code/personal/panoptes", "why i cant see egrom model trough ollama", 1, "2026-12-08T14:30:00Z"),
]

# Sessions whose folders the index leaves out. Absolute temp paths stay as
# they are; the worktree lives under @HOME@.
EXCLUDED = [
    ("e0000001", "~/Panoptes/lanes/panoptes/lane-1", "2026-12-06T12:00:00Z"),
    ("e0000002", "/tmp/pi-scratch", "2026-12-05T12:00:00Z"),
    ("e0000003", "/private/var/folders/xy/abc123/T/pi-run", "2026-12-04T12:00:00Z"),
]

# Folder contents for trees: directories to create under each path, a
# trailing "*" marks a git repository (a .git directory).
DIRS = {
    "~/code/personal/panoptes": [
        ".githooks", ".github/workflows", "crates/panoptes-app", "crates/panoptes-claude",
        "crates/panoptes-core", "crates/panoptes-harness", "crates/panoptes-pi", "docs",
        "packages/design-system", "scripts", "src-tauri", "node_modules/left-pad", "target/debug",
    ],
    "~/code/brenock/brenock.one.prototypes": [".claude", ".evals", "docs", "prototypes", "src"],
    "~/code/brenock": [
        ".agents", "brenock.admin*", "brenock.core", "brenock.one.prototypes*", "brenock.shared*",
        "brenock.tenant*", "brenock.vendor*", "c4docs*", "code-audit", "docs-ui-audit",
        "enterprise.essentials", "enterprise.identity", "enterprise.taskify", "migration-plan",
        "notes", "port-classification", "shared",
    ],
}


def ms(iso):
    return int(datetime.strptime(iso, "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=timezone.utc).timestamp() * 1000)


def iso(t):
    return datetime.fromtimestamp(t / 1000, timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.000Z")


def home(path):
    return "@HOME@" + path[1:] if path.startswith("~") else path


def write_session(sessions_dir, mtimes, sid, cwd, prompt, prompts, last):
    folder = "--" + home(cwd).strip("/").replace("/", "-") + "--"
    start = last - prompts * 60_000
    name = iso(start).replace(":", "-").replace(".", "-") + "_" + sid + ".jsonl"
    rel = folder + "/" + name
    os.makedirs(os.path.join(sessions_dir, folder), exist_ok=True)
    lines = [{"type": "session", "version": 3, "id": sid, "timestamp": iso(start), "cwd": home(cwd)}]
    parent = None
    for i in range(prompts):
        text = prompt if i == 0 else "and then step %d" % (i + 1)
        uid, aid = "%s-u%d" % (sid, i), "%s-a%d" % (sid, i)
        at = start + i * 60_000
        lines.append({"type": "message", "id": uid, "parentId": parent, "timestamp": iso(at),
                      "message": {"role": "user", "content": [{"type": "text", "text": text}]}})
        lines.append({"type": "message", "id": aid, "parentId": uid, "timestamp": iso(at + 30_000),
                      "message": {"role": "assistant", "content": [{"type": "text", "text": "Done."}]}})
        parent = aid
    with open(os.path.join(sessions_dir, rel), "w") as f:
        for line in lines:
            f.write(json.dumps(line, separators=(",", ":")) + "\n")
    mtimes[rel] = last


def main():
    sessions_dir = os.path.join(HERE, "sessions")
    shutil.rmtree(sessions_dir, ignore_errors=True)
    mtimes = {}
    recent_by_folder = {}
    for sid, cwd, prompt, n, last in RECENT:
        write_session(sessions_dir, mtimes, sid, cwd, prompt, n, ms(last))
        recent_by_folder.setdefault(cwd, []).append(ms(last))
    filler = 0
    for path, count, last, _ in FOLDERS:
        have = len(recent_by_folder.get(path, []))
        latest = ms(last)
        for i in range(count - have):
            filler += 1
            # The folder's latest session is a recent one when it has any.
            at = latest - (i + (1 if have else 0)) * 86_400_000
            write_session(sessions_dir, mtimes, "f%07x" % filler, path,
                          "older work in " + (path.split("/")[-1] if path != "~" else "home"), 1, at)
    for sid, cwd, last in EXCLUDED:
        write_session(sessions_dir, mtimes, sid, cwd, "excluded folder", 1, ms(last))
    manifest = {
        "about": "Read by panoptes_harness::fixtures. @HOME@ stands for the test's home folder.",
        "folders": [{"path": p, "sessions": n, "last_active": ms(l), "git": g} for p, n, l, g in FOLDERS],
        "recent": [{"id": i, "cwd": c, "title": t, "prompts": n, "last_active": ms(l)} for i, c, t, n, l in RECENT],
        "running_in_prototype": ["01a255d6"],
        "excluded": [c for _, c, _ in EXCLUDED],
        "worktrees": [{"path": "~/Panoptes/lanes/panoptes/lane-1",
                       "gitdir": "~/code/personal/panoptes/.git/worktrees/lane-1"}],
        "dirs": DIRS,
        "repos": {"~/code/personal/panoptes": "panoptes"},
        "mtimes": dict(sorted(mtimes.items())),
    }
    with open(os.path.join(HERE, "manifest.json"), "w") as f:
        json.dump(manifest, f, indent=1)
        f.write("\n")
    print("sessions:", len(mtimes))


main()
