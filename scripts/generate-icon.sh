#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

# Keep the user's original vector geometry authoritative.
python3 - <<'PY'
from pathlib import Path
source = Path('assets/logo.svg').read_text().strip()
body = source.partition('>')[2].rpartition('</svg>')[0]
assert body, 'Expected a nonempty SVG logo'
Path('assets/app-icon.svg').write_text(
    '<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">'
    '<rect x="64" y="64" width="896" height="896" rx="200" fill="#000"/>'
    '<g color="#fff" transform="translate(224 224) scale(5.76)">' + body + '</g></svg>\n'
)
PY
swift scripts/render-icon.swift assets/app-icon.svg assets/logo.png
work=$(mktemp -d /tmp/telar-icon.XXXXXX)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/Telar.iconset"
for size in 16 32 128 256 512; do
    sips -z "$size" "$size" assets/logo.png --out "$work/Telar.iconset/icon_${size}x${size}.png" >/dev/null
    double=$((size * 2))
    sips -z "$double" "$double" assets/logo.png --out "$work/Telar.iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$work/Telar.iconset" -o assets/Telar.icns
