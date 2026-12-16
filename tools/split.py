#!/usr/bin/env python3
"""Splits this repository into one repository for each app, and one for
what they share, under a GitHub organization.

    tools/split.py --org ORG                 # make them in target/split, and check each builds
    tools/split.py --org ORG --push          # and push each to github.com/ORG/<name>

The shared repository, `toolkit` unless `--shared` names it otherwise, has the toolkit (`neo`, `neo-theme`), the
shared parts of the desktop with the updater (`neo-desktop`), the terminal
widget NeoTerm and NeoCode share (`neo-term`) and the project tasks
(`neo-xtask`). It is tagged `v<version>`. Each app's repository has the
app at its root, its icons and desktop entry, a small `xtask` that hands
the app to `neo-xtask`, and its own release workflow; it takes the shared
crates from github.com/ORG/toolkit at that tag, so moving an app to a newer
toolkit is changing the tag in its Cargo.toml. Apollo keeps
`neo-apollo-core`, which nothing else uses, in its own repository.

Each repository keeps the history of the files in it, through
git-filter-repo (`pip install git-filter-repo`), and is made from the
commit checked out here. The repositories on GitHub have to be there, and
empty, before `--push`.
"""

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# Directory under apps/, then its package, app ID and the name it is shown by.
APPS = [
    ("files", "neo-files", "org.neo.Files", "Files"),
    ("terminal", "neo-terminal", "org.neo.Terminal", "NeoTerm"),
    ("settings", "neo-settings", "org.neo.Settings", "Settings"),
    ("monitor", "neo-monitor", "org.neo.Monitor", "System Monitor"),
    ("calculator", "neo-calculator", "org.neo.Calculator", "NeoCal"),
    ("photos", "neo-photos", "org.neo.Photos", "Photos"),
    ("videos", "neo-videos", "org.neo.Videos", "Videos"),
    ("recorder", "neo-recorder", "org.neo.Recorder", "NeoCap"),
    ("launcher", "neo-launcher", "org.neo.Launcher", "Launcher"),
    ("shell", "neo-shell", "org.neo.Shell", "NeoShell"),
    ("disk", "neo-disk", "org.neo.Disk", "NeoDisk"),
    ("apollo", "neo-apollo", "org.neo.Apollo", "Apollo"),
    ("code", "neo-code", "org.neo.Code", "NeoCode"),
]

SHARED = ["neo", "neo-theme", "neo-desktop", "neo-term", "neo-xtask"]

# The shared repository's name, set by --shared.
SHARED_NAME = "toolkit"

# What else an app's repository has of this one.
EXTRA = {
    "recorder": ["dist/icons/tray/recorder.png", "dist/icons/tray/recorder-recording.png"],
    "apollo": ["dist/icons/tray/apollo.png", "crates/neo-apollo-core/"],
    "code": ["dist/vscode/"],
}


def run(*args, cwd=None, check=True, env=None, quiet=False):
    out = subprocess.run(args, cwd=cwd, check=False, text=True, capture_output=quiet, env=env)
    if check and out.returncode != 0:
        if quiet:
            sys.stderr.write(out.stdout + out.stderr)
        sys.exit(f"split: {' '.join(map(str, args))} failed")
    return out


def read(path):
    return (ROOT / path).read_text()


def workspace_version():
    return re.search(r'^version = "(.*)"$', read("Cargo.toml"), re.M).group(1)


def armature_lines():
    """The workspace's lines for the framework underneath, kept as they are."""
    return [l for l in read("Cargo.toml").splitlines() if l.startswith("armature")]


def section(text, heading, until):
    """The README from `heading` up to the next heading that starts with one of `until`."""
    start = text.index(heading)
    rest = text[start + len(heading):]
    ends = [m.start() for m in re.finditer(r"^#{2,3} ", rest, re.M) if any(rest[m.start():].startswith(u) for u in until)]
    return heading + (rest[: ends[0]] if ends else rest)


def filtered_clone(dest, paths, renames=()):
    """A clone of this repository, at the commit checked out, with only `paths` in it and its history."""
    if dest.exists():
        shutil.rmtree(dest)
    run("git", "clone", "--quiet", "--no-local", "--single-branch", "--branch", current_branch(), str(ROOT), str(dest))
    run("git", "checkout", "--quiet", "-B", "main", cwd=dest)
    args = ["git", "filter-repo", "--force", "--quiet", "--refs", "main"]
    for p in paths:
        args += ["--path-glob", p] if "*" in p else ["--path", p]
    for old, new in renames:
        args += ["--path-rename", f"{old}:{new}"]
    run(*args, cwd=dest)
    for branch in run("git", "for-each-ref", "--format=%(refname:short)", "refs/heads", cwd=dest, quiet=True).stdout.split():
        if branch != "main":
            run("git", "branch", "--quiet", "-D", branch, cwd=dest)
    run("git", "remote", "remove", "origin", cwd=dest, check=False, quiet=True)


def current_branch():
    return run("git", "rev-parse", "--abbrev-ref", "HEAD", cwd=ROOT, quiet=True).stdout.strip()


def commit(dest, message):
    run("git", "add", "-A", cwd=dest)
    run("git", "commit", "--quiet", "-m", message, cwd=dest)


GITIGNORE = "/target\n.DS_Store\n/.cargo/local.toml\n"


def shared_repo(out, org, tag):
    dest = out / SHARED_NAME
    filtered_clone(dest, [f"crates/{c}/" for c in SHARED] + ["Cargo.toml", "Cargo.lock", ".gitignore", ".cargo/", "LICENSE-APACHE", "LICENSE-MIT", "docs/", "tools/gen_icons.py", "README.md"])
    readme = read("README.md")
    apps = "\n".join(f"- [{name}](https://github.com/{org}/{d}): `{package}`" for d, package, _, name in APPS)
    body = section(readme, "## Writing an app", ["## The Meadow", "## Crates"]) + section(readme, "## Crates", ["### Language servers"]) + section(readme, "### How it works", ["## Roadmap"]) + section(readme, "## Roadmap", ["## XXX"])
    settings = section(readme, "## The apps", ["### Install"])
    settings = settings[settings.index("Every setting is in a TOML file"):]
    updates = section(readme, "### Releases and updates", ["## Writing"])
    updates = updates[updates.index("Every app follows a channel") :]
    (dest / "README.md").write_text(
        f"""{readme.split(chr(10) + chr(10), 2)[0]}

The toolkit, and what every Neo app shares: `neo` and `neo-theme` (widgets, layout and the theme), `neo-desktop` (settings, notifications, the shared settings panel, and the updater), `neo-term` (the terminal widget) and `neo-xtask` (installing, icons and releases). Each app is a repository of its own, which takes these at a tagged version:

{apps}

```toml
neo = {{ git = "https://github.com/{org}/{SHARED_NAME}", tag = "{tag}" }}
neo-desktop = {{ git = "https://github.com/{org}/{SHARED_NAME}", tag = "{tag}" }}
```

A new version is a tag `vX.Y.Z` matching the workspace version; an app moves to it by changing the tag in its `Cargo.toml`.

## Settings

{settings.strip()}

## Updates

{updates.strip()}

{body.strip()}
"""
    )
    cargo = read("Cargo.toml")
    cargo = re.sub(r'members = \[.*\]', 'members = ["crates/*"]', cargo)
    cargo = re.sub(r'^repository = ".*"$', f'repository = "https://github.com/{org}/{SHARED_NAME}"', cargo, flags=re.M)
    (dest / "Cargo.toml").write_text(cargo)
    (dest / ".gitignore").write_text(GITIGNORE)
    commit(dest, f"The toolkit and what every Neo app shares, as a repository of its own\n\nSplit from mcdearman/neo at {head()}: the apps are each in a repository\nof their own under github.com/{org}, and take these crates at a tag.")
    run("git", "tag", "-a", tag, "-m", f"Neo toolkit {tag}", cwd=dest)
    return dest


def head():
    return run("git", "rev-parse", "--short", "HEAD", cwd=ROOT, quiet=True).stdout.strip()


def app_info_line(package):
    for line in read("xtask/src/main.rs").splitlines():
        if f'bin: "{package}"' in line:
            return line.strip()
    sys.exit(f"split: no AppInfo for {package} in xtask/src/main.rs")


def release_workflow(d):
    text = read(".github/workflows/release.yml")
    text = text.replace("      - crates/neo-desktop/src/update.rs\n", "      - Cargo.toml\n")
    if d != "apollo":
        # Only Apollo's memory needs OpenSSL.
        start = text.index("      # Apollo's memory is SQLCipher")
        end = text.index("      - name: Build and pack")
        text = text[:start] + text[end:]
    return text.replace("# Neo's releases, on two channels.", f"# This app's releases, on two channels.")


def app_repo(out, org, tag, d, package, app_id, name):
    dest = out / d
    paths = [f"apps/{d}/", f"dist/applications/{app_id}.desktop", f"dist/icons/hicolor/*/apps/{app_id}.png", f"dist/icons/macos/{app_id}.iconset/", "dist/install.sh", "Cargo.lock", "LICENSE-APACHE", "LICENSE-MIT", ".github/workflows/release.yml"] + EXTRA.get(d, [])
    filtered_clone(dest, paths, [(f"apps/{d}/", "")])
    shared = lambda crate: f'{crate} = {{ git = "https://github.com/{org}/{SHARED_NAME}", tag = "{tag}" }}'
    members = ["xtask"] + (["crates/neo-apollo-core"] if d == "apollo" else [])
    deps = [shared(c) for c in ["neo", "neo-theme", "neo-desktop", "neo-term", "neo-xtask"]] + armature_lines()
    if d == "apollo":
        deps.append('neo-apollo-core = { path = "crates/neo-apollo-core" }')
    cargo = (dest / "Cargo.toml").read_text().replace('neo-apollo-core = { path = "../../crates/neo-apollo-core" }', "neo-apollo-core.workspace = true")
    if "repository.workspace" not in cargo:
        cargo = cargo.replace("license.workspace = true\n", "license.workspace = true\nrepository.workspace = true\n", 1)
    cargo += f"""
[workspace]
resolver = "3"
members = {json.dumps(members)}

[workspace.package]
version = "{workspace_version()}"
edition = "2024"
license = "MIT OR Apache-2.0"
repository = "https://github.com/{org}/{d}"

# What every Neo app shares, at a tagged version of github.com/{org}/{SHARED_NAME}.
# To work on both side by side, see `.cargo/local.toml.example`.
[workspace.dependencies]
{chr(10).join(deps)}
"""
    (dest / "Cargo.toml").write_text(cargo)
    for src in (dest / "src").rglob("*.rs"):
        text = src.read_text()
        if "../../../dist/" in text:
            src.write_text(text.replace("../../../dist/", "../dist/"))
    (dest / "xtask/src").mkdir(parents=True)
    (dest / "xtask/Cargo.toml").write_text('[package]\nname = "xtask"\ndescription = "Project tasks: install this app, draw its icon, and release it"\nversion.workspace = true\nedition.workspace = true\nlicense.workspace = true\nrepository.workspace = true\npublish = false\n\n[dependencies]\nneo-theme.workspace = true\nneo-xtask.workspace = true\n')
    (dest / "xtask/src/main.rs").write_text(
        f"""//! Project tasks for {name}: `cargo xtask install`, `install --from stable`,
//! `uninstall`, `icons`, `package` and `manifest`. See `neo_xtask`.

use std::process::ExitCode;

use neo_theme::{{Color, icons}};
use neo_xtask::{{AppInfo, Project}};

const APPS: &[AppInfo] = &[
    {app_info_line(package)}
];

fn main() -> ExitCode {{
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask lives in the workspace").to_path_buf();
    neo_xtask::main(Project {{ root, apps: APPS, repository: env!("CARGO_PKG_REPOSITORY") }})
}}
"""
    )
    (dest / ".cargo").mkdir(exist_ok=True)
    (dest / ".cargo/config.toml").write_text('# Settings of one\'s own, not kept in the repository: see `local.toml.example`.\ninclude = [{ path = "local.toml", optional = true }]\n\n[alias]\n# Project tasks: `cargo xtask install`, `cargo xtask uninstall`, `cargo xtask icons`.\nxtask = "run --quiet --package xtask --"\n')
    (dest / ".cargo/local.toml.example").write_text(
        f'# Copy to `.cargo/local.toml`, which git ignores, to build against a checkout\n# of github.com/{org}/{SHARED_NAME} beside this one rather than the tag Cargo.toml names.\n\n[patch."https://github.com/{org}/{SHARED_NAME}"]\n'
        + "".join(f'{c} = {{ path = "../{SHARED_NAME}/crates/{c}" }}\n' for c in SHARED)
    )
    (dest / ".gitignore").write_text(GITIGNORE)
    (dest / ".github/workflows/release.yml").write_text(release_workflow(d))
    readme = read("README.md")
    row = next(l for l in readme.splitlines() if l.startswith(f"| {name} | `{package}` |"))
    what = row.split(" | ", 2)[2].rstrip(" |")
    extra = ""
    if d == "code":
        extra = "\n" + section(readme, "### Language servers in NeoCode", ["### How it works"]).replace("### ", "## ", 1) + "\n" + section(readme, "## The Meadow colours in VS Code", ["## Crates"])
    (dest / "README.md").write_text(
        f"""# {name}

{what}

Part of [Neo](https://github.com/{org}/{SHARED_NAME}), whose toolkit and shared parts it takes at the tag named in `Cargo.toml`.

```sh
cargo run                         # run it from here
cargo xtask install               # build it and add it to this computer's app launcher, following stable
cargo xtask install --from stable # or install the newest release (or --from nightly)
cargo xtask uninstall
cargo test
```

## Releases and updates

A tag `vX.Y.Z` matching the version in `Cargo.toml` releases that version on the **stable** channel; `main` is released every night it changes on the **nightly** channel, as the pre-release tagged `nightly` (`.github/workflows/release.yml`). An installed {name} looks at its channel when it starts, and installs anything newer to run from the next time it opens; while it runs, a notification says when something new is out. Its settings (⌘, or Ctrl+,) choose the channel, or Settings ▸ Updates does for every Neo app.
{extra}"""
    )
    commit(dest, f"{name} as a repository of its own\n\nSplit from mcdearman/neo at {head()}. What every Neo app shares is taken from\ngithub.com/{org}/{SHARED_NAME} at {tag}, and {name} is released from here.")
    return dest


def check_builds(out, org, dest):
    """Builds the repository against the shared one made beside it, as it will be once both are pushed."""
    patch = [f'patch."https://github.com/{org}/{SHARED_NAME}".{c}.path="{out / SHARED_NAME / "crates" / c}"' for c in SHARED]
    args = ["cargo", "check", "--workspace", "--all-targets", "--quiet"]
    for p in patch:
        args += ["--config", p]
    env = dict(os.environ, CARGO_TARGET_DIR=str(out / "target"))
    return run(*args, cwd=dest, env=env, check=False).returncode == 0


def main():
    global SHARED_NAME
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--org", required=True, help="the GitHub organization the repositories go in")
    ap.add_argument("--shared", default=SHARED_NAME, help=f"the shared repository's name (default {SHARED_NAME})")
    ap.add_argument("--out", default=str(ROOT / "target" / "split"), help="where to make them")
    ap.add_argument("--only", nargs="*", help="only these apps' repositories (by directory under apps/), and the shared one")
    ap.add_argument("--no-check", action="store_true", help="do not check that each builds")
    ap.add_argument("--push", action="store_true", help="push each to github.com/ORG/<name>, which must be there and empty")
    a = ap.parse_args()
    SHARED_NAME = a.shared
    if shutil.which("git-filter-repo") is None:
        sys.exit("split: needs git-filter-repo: pip install git-filter-repo")
    if run("git", "status", "--porcelain", cwd=ROOT, quiet=True).stdout.strip():
        sys.exit("split: commit what is changed first: each repository is made from the commit checked out")
    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    tag = f"v{workspace_version()}"
    made = [shared_repo(out, a.org, tag)]
    print(f"made {made[0]}, tagged {tag}")
    for d, package, app_id, name in APPS:
        if a.only and d not in a.only:
            continue
        made.append(app_repo(out, a.org, tag, d, package, app_id, name))
        print(f"made {made[-1]}")
    failed = []
    if not a.no_check:
        failed = [m.name for m in made[1:] if not check_builds(out, a.org, m)]
        print("each builds" if not failed else f"these do not build: {', '.join(failed)}")
    if a.push and not failed:
        for m in made:
            run("git", "push", "--quiet", "--follow-tags", f"https://github.com/{a.org}/{m.name}.git", "main", cwd=m)
            print(f"pushed github.com/{a.org}/{m.name}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
