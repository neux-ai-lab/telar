#!/usr/bin/env python3
"""Bump the 0.MINOR.PATCH workspace version and its local Cargo.lock entries."""

from __future__ import annotations

import argparse
import re
from pathlib import Path


def workspace_crate_names(root: Path) -> set[str]:
    names = set()
    for manifest in (root / "crates").glob("*/Cargo.toml"):
        contents = manifest.read_text()
        package = re.search(r"(?ms)^\[package\]\s*\n(.*?)(?=^\[|\Z)", contents)
        if package is None:
            continue
        name = re.search(r'(?m)^name\s*=\s*"([^"]+)"\s*$', package.group(1))
        if name:
            names.add(name.group(1))
    if not names:
        raise RuntimeError(f"No workspace crates found under {root / 'crates'}")
    return names


def bump(root: Path, kind: str) -> tuple[str, str]:
    manifest_path = root / "Cargo.toml"
    manifest = manifest_path.read_text()
    workspace_package = re.search(
        r"(?ms)^\[workspace\.package\]\s*\n(.*?)(?=^\[|\Z)", manifest
    )
    if workspace_package is None:
        raise RuntimeError("Cargo.toml is missing [workspace.package]")
    current_match = re.search(
        r'(?m)^version\s*=\s*"(0\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*))"\s*$',
        workspace_package.group(1),
    )
    if current_match is None:
        raise RuntimeError("Expected workspace version in 0.MINOR.PATCH format")

    current = current_match.group(1)
    _, minor, patch = map(int, current.split("."))
    updated = f"0.{minor + 1}.0" if kind == "minor" else f"0.{minor}.{patch + 1}"
    updated_manifest, count = re.subn(
        r'(?m)(^\[workspace\.package\]\s*\n(?:(?!^\[).*$\n)*?^version\s*=\s*)"[^"]+"',
        rf'\g<1>"{updated}"',
        manifest,
        count=1,
    )
    if count != 1:
        raise RuntimeError("Could not update [workspace.package].version")

    lock_path = root / "Cargo.lock"
    lock = lock_path.read_text()
    local_names = workspace_crate_names(root)
    seen: set[str] = set()
    blocks = re.split(r"(?=^\[\[package\]\]\s*$)", lock, flags=re.MULTILINE)
    updated_blocks = []
    for block in blocks:
        name = re.search(r'(?m)^name\s*=\s*"([^"]+)"\s*$', block)
        if name is None or name.group(1) not in local_names:
            updated_blocks.append(block)
            continue
        package_name = name.group(1)
        version, n = re.subn(
            r'(?m)^version\s*=\s*"[^"]+"\s*$',
            f'version = "{updated}"',
            block,
            count=1,
        )
        if n != 1:
            raise RuntimeError(f"Could not update {package_name} in Cargo.lock")
        updated_blocks.append(version)
        seen.add(package_name)
    missing = local_names - seen
    if missing:
        raise RuntimeError(f"Workspace crates missing from Cargo.lock: {', '.join(sorted(missing))}")

    manifest_path.write_text(updated_manifest)
    lock_path.write_text("".join(updated_blocks))
    return current, updated


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kind", choices=("minor", "patch"))
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[1])
    args = parser.parse_args()
    current, updated = bump(args.root, args.kind)
    print(f"Bumped workspace version {current} -> {updated} ({args.kind})")


if __name__ == "__main__":
    main()
