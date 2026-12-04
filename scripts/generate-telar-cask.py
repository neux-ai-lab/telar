#!/usr/bin/env python3
"""Render a stable Homebrew cask from the exact released DMG bytes."""
import argparse
import hashlib
import re
from pathlib import Path


def checksum(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as image:
        for chunk in iter(lambda: image.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tag")
    parser.add_argument("repository", metavar="OWNER/REPO")
    parser.add_argument("assets", type=Path, metavar="ASSET_DIRECTORY")
    args = parser.parse_args()
    if not re.fullmatch(r"v(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)", args.tag, re.ASCII):
        parser.error("the stable cask requires a vMAJOR.MINOR.PATCH tag")
    if not re.fullmatch(r"[a-zA-Z0-9_.-]+/[a-zA-Z0-9_.-]+", args.repository):
        parser.error("expected a GitHub repository in OWNER/REPO format")
    arm = checksum(args.assets / f"Telar-{args.tag}-macos-arm64.dmg")
    intel = checksum(args.assets / f"Telar-{args.tag}-macos-x86_64.dmg")
    print(f'''cask "telar" do
  arch arm: "arm64", intel: "x86_64"

  version "{args.tag[1:]}"
  sha256 arm:   "{arm}",
         intel: "{intel}"

  url "https://github.com/{args.repository}/releases/download/v#{{version}}/Telar-v#{{version}}-macos-#{{arch}}.dmg"
  name "Telar"
  desc "Terminal for coding agents, workspaces, and Git worktrees"
  homepage "https://github.com/{args.repository}"

  depends_on macos: :sequoia

  app "Telar.app"
end''')


if __name__ == "__main__":
    main()
