#!/usr/bin/env bash
# Installs the pinned Carapace sidecar next to the Telar binaries (target/<profile>/),
# where Telar looks for it (like telar-hook). Verifies the SHA-256 from carapace.lock.
# Users never need Go or a global carapace: app bundles ship this same binary.
#
# Usage: scripts/fetch-carapace.sh [profile|dest-dir]   (default: debug)
set -euo pipefail
cd "$(dirname "$0")/.."

lock=scripts/carapace.lock
version=$(sed -n 's/^version=//p' "$lock")
case "$(uname -s)" in
  Darwin) os=darwin ;;
  Linux) os=linux ;;
  *) echo "unsupported OS: $(uname -s)" >&2; exit 1 ;;
esac
case "$(uname -m)" in
  arm64 | aarch64) arch=arm64 ;;
  x86_64 | amd64) arch=amd64 ;;
  *) echo "unsupported architecture: $(uname -m)" >&2; exit 1 ;;
esac
sha=$(sed -n "s/^${os}_${arch}=//p" "$lock")
[ -n "$sha" ] || { echo "no pinned checksum for ${os}_${arch}" >&2; exit 1; }

target=${1:-debug}
case "$target" in
  */*) dest=$target ;;
  *) dest="${CARGO_TARGET_DIR:-target}/$target" ;;
esac
mkdir -p "$dest"

if [ -x "$dest/carapace" ] && [ "$(cat "$dest/.carapace-version" 2>/dev/null)" = "$version" ]; then
  echo "carapace $version already installed in $dest"
  exit 0
fi

archive="carapace-bin_${version}_${os}_${arch}.tar.gz"
url="https://github.com/carapace-sh/carapace-bin/releases/download/v${version}/${archive}"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

echo "downloading $url"
curl --fail --location --silent --show-error --proto '=https' --tlsv1.2 -o "$tmp/$archive" "$url"
actual=$(shasum -a 256 "$tmp/$archive" | cut -d' ' -f1)
if [ "$actual" != "$sha" ]; then
  echo "checksum mismatch for $archive: expected $sha, got $actual" >&2
  exit 1
fi
mkdir "$tmp/x"
tar -xzf "$tmp/$archive" -C "$tmp/x" carapace LICENSE
install -m 0755 "$tmp/x/carapace" "$dest/carapace"
install -m 0644 "$tmp/x/LICENSE" "$dest/LICENSE-carapace"
echo "$version" > "$dest/.carapace-version"
echo "installed carapace $version → $dest/carapace"
