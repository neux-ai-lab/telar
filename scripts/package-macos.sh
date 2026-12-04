#!/usr/bin/env bash
# Build a native Telar.app and drag-to-Applications DMG. An optional bin-dir
# lets a local caller test packaging with already-built binaries.
set -euo pipefail
cd "$(dirname "$0")/.."

tag=${1:-}
if [[ ! "$tag" =~ ^v([0-9]+\.[0-9]+\.[0-9]+)(-[A-Za-z0-9]+([.-][A-Za-z0-9]+)*)?$ ]]; then
  echo "Usage: $0 vMAJOR.MINOR.PATCH[-PRERELEASE] [output-dir] [bin-dir]" >&2
  exit 2
fi
version=${BASH_REMATCH[1]}
[[ "$(uname -s)" == Darwin ]] || { echo "DMG packaging requires macOS" >&2; exit 1; }
arch=$(uname -m)
case "$arch" in arm64|x86_64) ;; *) echo "Unsupported architecture: $arch" >&2; exit 1 ;; esac

export MACOSX_DEPLOYMENT_TARGET=15.0
out=${2:-dist}
bin=${3:-"${CARGO_TARGET_DIR:-target}/release"}
if [[ -z "${3:-}" ]]; then
  cargo build --workspace --bins --release --locked
fi
mkdir -p "$out"
out=$(cd "$out" && pwd)
stage=$(mktemp -d "${TMPDIR:-/tmp}/telar-dmg.XXXXXXXX")
keychain=""
cleanup() {
  if [[ -n "$keychain" ]]; then security delete-keychain "$keychain" >/dev/null 2>&1 || true; fi
  rm -rf "$stage"
}
trap cleanup EXIT
bundle="$stage/image/Telar.app"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources/Licenses"
for name in telar telar-hook; do
  install -m 0755 "$bin/$name" "$bundle/Contents/MacOS/$name"
done
bash scripts/fetch-carapace.sh "$bundle/Contents/MacOS"
rm "$bundle/Contents/MacOS/.carapace-version"
mv "$bundle/Contents/MacOS/LICENSE-carapace" "$bundle/Contents/Resources/Licenses/"
install -m 0644 assets/Telar.icns "$bundle/Contents/Resources/Telar.icns"
install -m 0644 assets/licenses/THIRD_PARTY.md assets/icons/LICENSE-lucide \
  assets/fonts/LICENSE-nerd-fonts "$bundle/Contents/Resources/Licenses/"
for name in telar telar-hook carapace; do
  lipo -verify_arch "$arch" "$bundle/Contents/MacOS/$name"
done
ln -s /Applications "$stage/image/Applications"
cat > "$bundle/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>ai.neux.telar</string>
  <key>CFBundleName</key><string>Telar</string>
  <key>CFBundleDisplayName</key><string>Telar</string>
  <key>CFBundleExecutable</key><string>telar</string>
  <key>CFBundleIconFile</key><string>Telar.icns</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
plutil -lint "$bundle/Contents/Info.plist"

sign=(--force --sign -)
if [[ -n "${MACOS_CERTIFICATE:-}${MACOS_CERTIFICATE_PASSWORD:-}${MACOS_SIGN_IDENTITY:-}${APPLE_ID:-}${APPLE_TEAM_ID:-}${APPLE_APP_PASSWORD:-}" ]]; then
  : "${MACOS_CERTIFICATE:?missing Developer ID PKCS#12 (base64)}"
  : "${MACOS_CERTIFICATE_PASSWORD:?missing certificate password}"
  : "${MACOS_SIGN_IDENTITY:?missing Developer ID Application identity}"
  : "${APPLE_ID:?missing Apple ID}"
  : "${APPLE_TEAM_ID:?missing Apple Team ID}"
  : "${APPLE_APP_PASSWORD:?missing Apple app-specific password}"
  keychain="$stage/telar.keychain-db"
  keychain_password=$(openssl rand -hex 24)
  printf '%s' "$MACOS_CERTIFICATE" | base64 -D > "$stage/certificate.p12"
  security create-keychain -p "$keychain_password" "$keychain"
  security unlock-keychain -p "$keychain_password" "$keychain"
  security import "$stage/certificate.p12" -k "$keychain" -P "$MACOS_CERTIFICATE_PASSWORD" -T /usr/bin/codesign
  security set-key-partition-list -S apple-tool:,apple: -s -k "$keychain_password" "$keychain" >/dev/null
  sign=(--force --sign "$MACOS_SIGN_IDENTITY" --keychain "$keychain" --options runtime --timestamp)
fi

for name in telar-hook carapace; do
  codesign "${sign[@]}" "$bundle/Contents/MacOS/$name"
done
codesign "${sign[@]}" "$bundle"
codesign --verify --deep --strict "$bundle"

name="Telar-$tag-macos-$arch.dmg"
image="$stage/$name"
hdiutil create -quiet -volname Telar -srcfolder "$stage/image" -fs HFS+ -format UDZO "$image"
if [[ -n "$keychain" ]]; then
  codesign --force --sign "$MACOS_SIGN_IDENTITY" --keychain "$keychain" --timestamp "$image"
  xcrun notarytool submit "$image" --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" \
    --password "$APPLE_APP_PASSWORD" --wait --timeout 25m --output-format json > "$stage/notary.json"
  python3 -c 'import json, sys; data=json.load(open(sys.argv[1])); print(data); sys.exit(data["status"] != "Accepted")' "$stage/notary.json"
  xcrun stapler staple "$image"
  xcrun stapler validate "$image"
else
  echo "Developer ID credentials not set; DMG is not notarized." >&2
fi
hdiutil verify -quiet "$image"
mv "$image" "$out/$name"
printf 'Packaged %s\n' "$out/$name"
