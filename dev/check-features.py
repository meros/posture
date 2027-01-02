#!/usr/bin/env python3
"""Check that `cargo test -p <crate>` uses the libraries that a build of the whole workspace made.

Cargo joins the features that the chosen crates ask for. With -p it chose fewer, got other features, and built
the libraries and much of Posture once more: minutes. So every crate has the same features however it is chosen:

- Libraries: crates/same-features asks for what the whole workspace asks for, and each crate has it as a
  dev-dependency. Only builds of tests see those, never the programs. This script writes its Cargo.toml.
- Our own crates: where one has features, the crates that use it name them in their dev-dependencies.

Usage: check-features.py [--write]
--write makes crates/same-features/Cargo.toml anew, after an edit of a Cargo.toml or of Cargo.lock.
"""

import functools
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
import tomllib
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SAME = "posture-same-features"
MANIFEST = ROOT / "crates/same-features/Cargo.toml"
LEFT_OUT = {SAME}
OURS = re.compile(r"posture")

HEAD = """\
# Written by `dev/check-features.py --write`, which says why. No crate of ours uses these libraries by this list.
[package]
name = "posture-same-features"
version.workspace = true
edition.workspace = true
license.workspace = true
publish = false

[lints]
workspace = true

[lib]
test = false
doctest = false
"""


def variants(tree):
    """(name, version, where) -> the sets of features it is built with, from what `cargo tree` draws.

    `where`: a library can be built for the programs and for what runs in the compiler (procedural macros, build
    scripts), each with features of its own."""
    # Cargo draws what a library uses once and marks the other places with (*), so first read who uses what.
    uses, above, section = {}, [None], {}
    for line in tree.splitlines():
        text = line.lstrip("│├└─ ")
        depth = (len(line) - len(text)) // 4
        if text.startswith("["):  # the kind of what follows, one level further in
            section[depth + 1] = text
            continue
        package, bar, features = text.removesuffix(" (*)").partition("|")
        if not bar:
            continue
        section = {at: kind for at, kind in section.items() if at <= depth}
        name, version = package.split(" ")[:2]
        one = name, version.removeprefix("v"), frozenset(filter(None, features.split(",")))
        turns = section.get(depth) == "[build-dependencies]" or "(proc-macro)" in package
        uses.setdefault(above[depth], set()).add((one, turns))
        above[depth + 1 :] = [one]
    found, seen, waiting = {}, set(), [(None, False)]
    for user, inside in waiting:  # grows while it is read
        for one, turns in uses.get(user, ()):
            if (one, inside or turns) not in seen:
                seen.add((one, inside or turns))
                waiting.append((one, inside or turns))
                name, version, features = one
                found.setdefault((name, version, "compiler" if inside or turns else "programs"), set()).add(features)
    return found


def differences(whole, one):
    """What `one` needs built that the build of the whole workspace has not made."""
    return {(package, features) for package, has in one.items() for features in has - whole.get(package, set())}


@functools.cache
def cargo_home():
    """Cargo's folder with a lock of its own: every cargo on the computer waits for the one in the real folder."""
    real = Path(os.environ.get("CARGO_HOME") or Path.home() / ".cargo")
    own = tempfile.TemporaryDirectory(prefix="check-features-")
    for entry in real.glob("*"):
        if not entry.name.startswith(".package-cache"):
            (Path(own.name) / entry.name).symlink_to(entry)
    return own


def cargo_tree(*args):
    """Two calls: in one, cargo draws a library that is on both sides once, with what either side uses."""
    found = {}
    for where, edges in (("programs", "normal,dev,no-proc-macro"), ("compiler", "normal,build,dev")):
        command = ["cargo", "tree", "--locked", "--offline", "--format", "{p}|{f}", *args, "--edges", edges]
        environment = {**os.environ, "CARGO_HOME": cargo_home().name}
        done = subprocess.run(command, cwd=ROOT, env=environment, capture_output=True, text=True)
        if "--locked" in done.stderr:
            # Git joins two changes to it without a conflict, and the result fits neither.
            sys.exit("error: Cargo.lock does not fit the Cargo.toml files. Rebase on main, run `cargo metadata >/dev/null`, commit Cargo.lock")
        if done.returncode:
            sys.exit(done.stderr)
        found.update({key: has for key, has in variants(done.stdout).items() if key[2] == where})
    return found


def members():
    command = ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"]
    found = json.loads(subprocess.run(command, cwd=ROOT, check=True, stdout=subprocess.PIPE, text=True).stdout)
    return [p["name"] for p in found["packages"] if p["name"] not in LEFT_OUT]


def all_differences():
    """(package, features) -> the crates that would build it again with -p."""
    cargo_home()
    with ThreadPoolExecutor() as pool:
        whole = pool.submit(cargo_tree, "--workspace")
        names = members()
        trees = list(pool.map(lambda name: cargo_tree("--package", name), names))
    found = {}
    for name, tree in zip(names, trees):
        for difference in differences(whole.result(), tree):
            found.setdefault(difference, []).append(name)
    return found


def compatible(version):
    """The part of a version that cargo holds fixed: 1, 0.38."""
    parts = version.split("+")[0].split(".")
    return parts[0] if parts[0] != "0" else ".".join(parts[:2])


def table(title, packages):
    lines = [f"\n[{title}]"]
    for (name, version), features in sorted(packages.items()):
        version = compatible(version)
        key = f"{name}-{version.replace('.', '_')}"
        listed = ", ".join(f'"{f}"' for f in sorted(features))
        lines.append(f'{key} = {{ package = "{name}", version = "{version}", default-features = false, features = [{listed}] }}')
    return "\n".join(lines) + "\n"


def update_lock():
    """The lock file names what this crate uses, and nothing else of it may move."""
    command = ["cargo", "metadata", "--offline", "--format-version", "1"]
    subprocess.run(command, cwd=ROOT, check=True, stdout=subprocess.DEVNULL)


def write():
    """Adds what differs, until nothing does: what is added can change the features of something else."""
    needed = {"dependencies": {}, "build-dependencies": {}}
    update_lock()
    # What the list has already, with the features of today.
    whole, listed = cargo_tree("--workspace"), tomllib.loads(MANIFEST.read_text())
    for section, where in (("dependencies", "programs"), ("build-dependencies", "compiler")):
        names = {(entry["package"], entry["version"]) for entry in listed.get(section, {}).values()}
        for (name, version, at), has in whole.items():
            if at == where and (name, compatible(version)) in names:
                needed[section][name, version] = frozenset().union(*has)
    for _ in range(6):
        MANIFEST.write_text(HEAD + "".join(table(title, packages) for title, packages in needed.items()))
        update_lock()
        found = all_differences()
        wrong = {package for package, _ in found if not OURS.match(package[0])}
        whole = cargo_tree("--workspace")
        before = json.dumps([[*map(str, p)] for p in needed.values()])
        for package in wrong:
            name, version, where = package
            section = "dependencies" if where == "programs" else "build-dependencies"
            needed[section][name, version] = frozenset().union(*whole[package])
        if not wrong or before == json.dumps([[*map(str, p)] for p in needed.values()]):
            return found
    return found


def asked():
    """A hash of all that decides the features: every manifest, the lock file, cargo and this script."""
    names = subprocess.run(
        ["git", "ls-files", "--cached", "--others", "--exclude-standard", "--", "*Cargo.toml", "Cargo.lock", ".cargo"],
        cwd=ROOT, check=True, stdout=subprocess.PIPE, text=True,
    ).stdout.splitlines()
    files = [ROOT / name for name in sorted(set(names)) if (ROOT / name).is_file()]
    total = hashlib.sha256(subprocess.run(["cargo", "-V"], check=True, stdout=subprocess.PIPE).stdout)
    for file in [Path(__file__), *files]:
        total.update(f"{file}\0{hashlib.sha256(file.read_bytes()).hexdigest()}\0".encode())
    return total.hexdigest()


def self_test():
    """A planted difference is found, and a match is not."""
    tree = """posture-wm v1 (/x)|test-support
├── log v0.4.1|std
├── derive v1.0.1 (proc-macro)|
│   └── syn v2.0.1|full
├── sys v1.0.1|
│   ├── syn v2.0.1|
│   [build-dependencies]
│   └── log v0.4.1|
└── log v0.4.1|std (*)
[dev-dependencies]
└── rand v1.0.1|
"""
    whole = variants(tree)
    log = frozenset({"std"})
    assert whole["log", "0.4.1", "programs"] == {log} and whole["log", "0.4.1", "compiler"] == {frozenset()}
    assert whole["syn", "2.0.1", "compiler"] == {frozenset({"full"})} and whole["syn", "2.0.1", "programs"] == {frozenset()}
    assert ("rand", "1.0.1", "programs") in whole
    assert differences(whole, whole) == set()
    # For the programs as it is only in the compiler.
    swapped = variants(tree.replace("├── log v0.4.1|std", "├── log v0.4.1|", 1))
    assert differences(whole, swapped) == {(("log", "0.4.1", "programs"), frozenset())}
    assert len(differences(whole, variants("posture-wm v1 (/x)|\n"))) == 1
    assert len(differences(whole, variants("new v1|\n"))) == 1
    assert (compatible("1.2.3"), compatible("0.38.44")) == ("1", "0.38")


def main():
    self_test()
    if sys.argv[1:] not in ([], ["--write"]):
        sys.exit(__doc__)
    # Some ten seconds of processor time, so once for the same manifests. In the Nix checks there is no git.
    passed = ROOT / "target/check-features-passed" if (ROOT / ".git").exists() else None
    if sys.argv[1:]:
        found = write()
    elif passed and passed.exists() and passed.read_text() == asked():
        found = {}
    else:
        found = all_differences()
    for ((name, version, where), features), crates in sorted(found.items(), key=str):
        which = ", ".join(crates[:4]) + (" and more" if len(crates) > 4 else "")
        print(f"error: {name} {version} for the {where} has only the features [{','.join(sorted(features))}] with -p {which}", file=sys.stderr)
    if found:
        print(
            "With -p these would be built again. For a library run dev/check-features.py --write. For a crate of ours\n"
            "name its features in the [dev-dependencies] of the crates above. dev/check-features.py says why.",
            file=sys.stderr,
        )
        sys.exit(1)
    if passed:
        passed.parent.mkdir(exist_ok=True)
        passed.write_text(asked())
    print("every crate has the same features with -p as in the whole workspace")


if __name__ == "__main__":
    main()
