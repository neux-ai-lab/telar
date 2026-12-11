#!/usr/bin/env bash
# Build a native Telar.app and drag-to-Applications DMG.
# With a bin-dir, use prebuilt Telar binaries and a pinned Carapace sidecar.
set -euo pipefail
cd "$(dirname "$0")/.."

tag=${1:-}
if [[ ! "$tag" =~ ^v((0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*))(-[A-Za-z0-9]+([.-][A-Za-z0-9]+)*)?$ ]]; then
  echo "Usage: $0 vMAJOR.MINOR.PATCH[-PRERELEASE] [output-dir] [bin-dir]" >&2
  exit 2
fi
version=${BASH_REMATCH[1]}
[[ "$(uname -s)" == Darwin ]] || { echo "DMG packaging requires macOS" >&2; exit 1; }
arch=$(uname -m)
case "$arch" in arm64|x86_64) ;; *) echo "Unsupported architecture: $arch" >&2; exit 1 ;; esac

# Public releases must never fall back to ad-hoc signing.
notarize=${TELAR_NOTARIZE:-0}
case "$notarize" in
  0) ;;
  1)
    : "${MACOS_CERTIFICATE:?missing Developer ID PKCS#12 (base64)}"
    : "${MACOS_CERTIFICATE_PASSWORD:?missing certificate password}"
    : "${MACOS_SIGN_IDENTITY:?missing Developer ID Application identity}"
    : "${APPLE_ID:?missing Apple ID}"
    : "${APPLE_TEAM_ID:?missing Apple Team ID}"
    : "${APPLE_APP_PASSWORD:?missing Apple app-specific password}"
    if [[ "$MACOS_SIGN_IDENTITY" != "Developer ID Application: "*' ('"$APPLE_TEAM_ID"')' ]]; then
      echo "Signing identity must be a Developer ID Application certificate for the notarization team." >&2
      exit 1
    fi
    ;;
  *) echo "TELAR_NOTARIZE must be 0 or 1" >&2; exit 2 ;;
esac

export MACOSX_DEPLOYMENT_TARGET=15.0
out=${2:-dist}
bin=${3:-"${CARGO_TARGET_DIR:-target}/release"}
mkdir -p "$out"
out=$(cd "$out" && pwd)
stage=$(mktemp -d "${TMPDIR:-/tmp}/telar-dmg.XXXXXXXX")
keychain=""
mount=""
cleanup() {
  if [[ -n "$mount" ]]; then hdiutil detach "$mount" -quiet || true; fi
  if [[ -n "$keychain" ]]; then security delete-keychain "$keychain" >/dev/null 2>&1 || true; fi
  rm -rf "$stage"
}
trap cleanup EXIT

if [[ -z "${3:-}" ]]; then
  cargo build --workspace --bins --release --locked
  bash scripts/fetch-carapace.sh "$bin"
fi
bundle="$stage/image/Telar.app"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources/Licenses"
pinned=$(sed -n 's/^version=//p' scripts/carapace.lock)
if [[ "$(cat "$bin/.carapace-version" 2>/dev/null || true)" != "$pinned" ]]; then
  echo "Missing pinned Carapace $pinned; run scripts/fetch-carapace.sh '$bin'." >&2
  exit 1
fi
for name in telar telar-hook carapace; do
  install -m 0755 "$bin/$name" "$bundle/Contents/MacOS/$name"
  lipo "$bundle/Contents/MacOS/$name" -verify_arch "$arch"
done
install -m 0644 assets/Telar.icns "$bundle/Contents/Resources/Telar.icns"
install -m 0644 assets/licenses/THIRD_PARTY.md assets/icons/LICENSE-lucide \
  "$bin/LICENSE-carapace" "$bundle/Contents/Resources/Licenses/"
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
  <key>CFBundleURLTypes</key>
  <array>
    <dict>
      <key>CFBundleURLName</key><string>ai.neux.telar.focus</string>
      <key>CFBundleURLSchemes</key><array><string>telar</string></array>
    </dict>
  </array>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
</dict>
</plist>
PLIST
plutil -lint "$bundle/Contents/Info.plist"

sign=(--force --sign -)
if [[ "$notarize" == 1 ]]; then
  keychain="$stage/telar.keychain-db"
  keychain_password=$(openssl rand -hex 24)
  printf '%s' "$MACOS_CERTIFICATE" | base64 -D > "$stage/certificate.p12"
  security create-keychain -p "$keychain_password" "$keychain"
  security unlock-keychain -p "$keychain_password" "$keychain"
  security import "$stage/certificate.p12" -k "$keychain" -f pkcs12 -P "$MACOS_CERTIFICATE_PASSWORD" -T /usr/bin/codesign
  rm "$stage/certificate.p12"
  security set-key-partition-list -S apple-tool:,apple: -s -k "$keychain_password" "$keychain" >/dev/null
  sign=(--force --sign "$MACOS_SIGN_IDENTITY" --keychain "$keychain" --timestamp)
fi

notary_auth=()
if [[ "$notarize" == 1 ]]; then
  notary_auth=(--apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" --password "$APPLE_APP_PASSWORD")
fi
notarize_file() {
  local file=$1 result="$stage/notary.json" submission
  if xcrun notarytool submit "$file" "${notary_auth[@]}" --wait --timeout 20m --output-format json > "$result" &&
    python3 -c 'import json, sys; sys.exit(json.load(sys.stdin).get("status") != "Accepted")' < "$result"; then
    cat "$result"
    return 0
  fi
  cat "$result" >&2
  if submission=$(python3 -c 'import json, sys; print(json.load(sys.stdin)["id"])' < "$result" 2>/dev/null); then
    xcrun notarytool log "$submission" "${notary_auth[@]}" >&2 || true
  fi
  echo "Apple has not accepted $(basename "$file"); no release DMG produced." >&2
  return 1
}

for name in telar-hook carapace; do
  codesign "${sign[@]}" --options runtime "$bundle/Contents/MacOS/$name"
done
codesign "${sign[@]}" --options runtime "$bundle"
codesign --verify --deep --strict "$bundle"
if [[ "$notarize" == 1 ]]; then
  # Ticket stays with the app after Finder/Homebrew copies it out of the image.
  ditto -c -k --keepParent "$bundle" "$stage/Telar.zip"
  notarize_file "$stage/Telar.zip"
  xcrun stapler staple "$bundle"
  xcrun stapler validate "$bundle"
fi

name="Telar-$tag-macos-$arch.dmg"
image="$stage/$name"
# hdiutil sometimes fails with "Resource busy" on CI runners; retry, and keep
# its stderr (-quiet would hide why it failed).
for attempt in 1 2 3 4 5; do
  if hdiutil create -volname Telar -srcfolder "$stage/image" -fs HFS+ -format UDZO "$image" >/dev/null; then
    break
  fi
  if [[ "$attempt" == 5 ]]; then
    echo "hdiutil create failed $attempt times." >&2
    exit 1
  fi
  echo "hdiutil create failed (attempt $attempt); retrying." >&2
  rm -f "$image"
  sleep $((attempt * 5))
done
if [[ "$notarize" == 1 ]]; then
  codesign "${sign[@]}" "$image"
  notarize_file "$image"
  xcrun stapler staple "$image"
  xcrun stapler validate "$image"
  codesign --verify --strict "$image"
else
  echo "Preview only: ad-hoc signed, not notarized." >&2
fi
hdiutil verify -quiet "$image"
mkdir "$stage/mount"
hdiutil attach "$image" -quiet -readonly -nobrowse -mountpoint "$stage/mount"
mount="$stage/mount"
test "$(readlink "$mount/Applications")" = /Applications
codesign --verify --strict --deep "$mount/Telar.app"
if [[ "$notarize" == 1 ]]; then
  mkdir "$stage/installed"
  ditto "$mount/Telar.app" "$stage/installed/Telar.app"
  xcrun stapler validate "$stage/installed/Telar.app"
  xcrun syspolicy_check distribution "$stage/installed/Telar.app"
fi
hdiutil detach "$mount" -quiet
mount=""
mv "$image" "$out/$name"
printf 'Packaged %s\n' "$out/$name"
