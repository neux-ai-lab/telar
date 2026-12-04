# Releasing Telar for macOS

Each release includes two disk images: Apple Silicon (`arm64`) and Intel (`x86_64`), both for macOS 15 or later. Each DMG contains `Telar.app` and a shortcut to **Applications**. Open the DMG, drag Telar into **Applications**, eject the disk image, and launch Telar from Finder or Spotlight. The source-based Homebrew formula installs the `telar` command but does not install `Telar.app` in Applications.

## One-time setup

1. Enroll in the [Apple Developer Program](https://developer.apple.com/programs/enroll/). In [Certificates, Identifiers & Profiles](https://developer.apple.com/account/resources/certificates/list), create a **Developer ID Application** certificate for the team that publishes Telar. Do not use **Apple Development**, **Mac App Distribution**, or **Developer ID Installer**.
2. On the Mac where you generated the certificate signing request (CSR), install the certificate in **Keychain Access**. Export the certificate **and its private key** together as a password-protected `.p12` file. Run `security find-identity -v -p codesigning` to get the full signing identity.
3. Enable two-factor authentication on your [Apple Account](https://account.apple.com/) and generate an [app-specific password](https://support.apple.com/102654) for notarization. Find your **Team ID** under [Membership Details](https://developer.apple.com/account#MembershipDetails). The Apple Account must have access to that team, and the team must have accepted Apple's current agreements.
4. In the `neux-ai-lab/telar` repository, open **Settings → Secrets and variables → Actions → Repository secrets** and add the following:

   | Secret | Value |
   | --- | --- |
   | `MACOS_CERTIFICATE` | Base64 output of the `.p12` export command below. |
   | `MACOS_CERTIFICATE_PASSWORD` | The password you used to export the `.p12`. |
   | `MACOS_SIGN_IDENTITY` | The full signing identity: `Developer ID Application: Organization Name (TEAMID)`. |
   | `APPLE_ID` | The Apple Account email address used for notarization. |
   | `APPLE_TEAM_ID` | The team identifier included in the signing identity. |
   | `APPLE_APP_PASSWORD` | The app-specific password, not your Apple Account sign-in password. |

   To encode the exported certificate and private key on your Mac:

   ```sh
   base64 -i DeveloperID.p12 | tr -d '\n'
   ```

   Base64 **does not encrypt** the private key. Store these values only in GitHub secrets, never in Git, issues, or logs. Restrict who can create `v*` tags and rotate credentials if exposed. The workflow imports the certificate into a temporary keychain and deletes the keychain when it finishes.

## Create a release

1. Merge the workflow into `main`. Make sure you are tagging a reviewed commit, then push a new tag:

   ```sh
   git switch main
   git pull --ff-only
   git tag -a v0.1.0 -m "Telar 0.1.0"
   git push origin v0.1.0
   ```

   For a release candidate, use a tag such as `v0.1.0-rc.1`. The workflow marks it as a prerelease and skips cask generation.
2. In **Actions → macOS release**, wait for both architecture jobs to finish. The workflow signs `telar-hook`, Carapace, and the app with **Developer ID Application** and **Hardened Runtime**. Apple notarizes the app and the DMG, and the workflow staples and validates both tickets. If a secret is missing or signing, notarization, or verification fails, the workflow does not prepare a release draft with those packages.
3. The workflow creates a **draft** in GitHub Releases with both DMGs and `SHA256SUMS.txt`. Stable releases also include `telar.rb`. Review the files, test the installation on a clean Mac for each architecture, then select **Publish release**. Do not publish while the workflow is still running. Published assets are not overwritten; use a new tag if you need to correct a release.

For a preview without secrets, select **Run workflow**. The resulting DMGs are ad hoc-signed, **not notarized**, and available only as CI artifacts. They are not attached to a release.

## Enable Homebrew installation

The cask installs the same `Telar.app` from the DMG into **Applications** without building from source. After publishing your first stable release:

1. Create the public `null-ai-lab/homebrew-tap` repository if it does not already exist.
2. Download `telar.rb` from the release and add it as `Casks/telar.rb` on the tap's default branch. It already contains the SHA-256 checksums for both final DMGs. Repeat this step for each stable release. The Telar workflow does not write to the tap repository.
3. Test the installation:

   ```sh
   brew install --cask null-ai-lab/tap/telar
   open -a Telar
   ```

If you installed agent hooks from a local build or the Homebrew formula, reinstall them from **Agents → Install Hooks** in the installed app. Some integrations store the absolute path to `telar-hook`.

## Verify Gatekeeper acceptance

On a test Mac, download the DMG from GitHub as a user would. Verify its checksum, drag the app into **Applications**, and launch it from Finder. For troubleshooting:

```sh
shasum -a 256 -c SHA256SUMS.txt       # Run with both DMGs in the current directory.
xcrun stapler validate Telar-v0.1.0-macos-arm64.dmg
xcrun stapler validate /Applications/Telar.app
codesign --verify --strict --deep --verbose=2 /Applications/Telar.app
syspolicy_check distribution /Applications/Telar.app
```

Do not disable Gatekeeper or remove quarantine to test the app. macOS may show its normal first-launch confirmation for a downloaded app. Signing and notarization let macOS verify the developer identity, integrity, and notarization status; they do not guarantee that antivirus software will never flag a false positive. If Apple rejects a submission, check the `notarytool` report in Actions and Apple's [common notarization issues](https://developer.apple.com/documentation/security/resolving-common-notarization-issues). If antivirus software flags a properly signed DMG, investigate the exact file, its SHA-256 checksum, and the detection reason before distributing it or reporting it to the vendor.

References: [Apple Developer ID](https://developer.apple.com/developer-id/), [Apple notarization](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution), and the [Homebrew Cask Cookbook](https://docs.brew.sh/Cask-Cookbook).
