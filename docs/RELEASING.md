# macOS releases

## Install with Homebrew

After the first stable release finishes packaging (macOS 15 or later):

```sh
brew tap neux-ai-lab/telar https://github.com/neux-ai-lab/telar.git
brew install --cask neux-ai-lab/telar/telar
```

Run `brew update && brew upgrade --cask neux-ai-lab/telar/telar` for subsequent stable releases.

## Publish a release

1. Land the release workflow on the default branch, then tag a commit that contains it using `vMAJOR.MINOR.PATCH` (for example, `v0.1.0`).
2. Publish a GitHub Release for that tag. A draft alone does not start the workflow. For a prerelease, use a suffix such as `v0.1.0-rc.1` and mark it as a pre-release.
3. The workflow builds on native Apple Silicon and Intel runners, bundles `Telar.app` with the pinned Carapace sidecar and `telar-hook`, and attaches both DMGs. It commits `Casks/telar.rb` to the default branch only for GitHub's latest stable release, using SHA-256 of the files actually attached to that release. It does not replace existing assets.
4. Verify that both DMGs are present and the cask commit has landed. The workflow needs permission to attach assets after publication and push a fast-forward to the default branch with `GITHUB_TOKEN`. Immutable releases or branch rules that block this workflow need a different publishing policy.

Run **macOS release** manually in Actions to build and download both DMGs as workflow artifacts without publishing a release or changing Homebrew. To package locally on the host architecture, run `scripts/package-macos.sh v0.1.0`; the output is in `dist/`.

## Apple signing and notarization

For public distribution, set these repository Actions secrets before publishing:

| Secret | Value |
| --- | --- |
| `MACOS_CERTIFICATE` | Base64-encoded Developer ID Application certificate and private key, exported together as a password-protected PKCS#12 (`.p12`). |
| `MACOS_CERTIFICATE_PASSWORD` | Password for the exported PKCS#12. |
| `MACOS_SIGN_IDENTITY` | Full Developer ID Application signing identity. |
| `APPLE_ID` | Apple account used by the notary service. |
| `APPLE_TEAM_ID` | Apple Developer Team ID. |
| `APPLE_APP_PASSWORD` | App-specific password for the notary service. |

When these are set, the workflow signs the nested executables, app and disk image with Developer ID, notarizes the DMG, and staples and validates its ticket before upload. With no secrets configured it builds ad-hoc-signed, non-notarized DMGs; Gatekeeper may block running them. Do not treat those artifacts as publicly ready. If an unsigned build has already been published, use a new tag for the signed release.
