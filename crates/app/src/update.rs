//! Update check against the rolling `nightly` prerelease that CI publishes for every
//! commit merged into main. The app only suggests the download; it never installs.
use serde::Deserialize;
use std::process::Command;
use std::time::Duration;

pub const MANIFEST_URL: &str =
    "https://github.com/neux-ai-lab/telar/releases/download/nightly/nightly.json";
/// Only links into this repository are opened from a manifest.
const RELEASES: &str = "https://github.com/neux-ai-lab/telar/releases/";
pub const FIRST_CHECK_AFTER: Duration = Duration::from_secs(5);
pub const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// After a failed check (offline, publish in progress), try again sooner.
pub const RETRY_AFTER: Duration = Duration::from_secs(15 * 60);
/// Store key: sha of the build the user chose to skip.
pub const DISMISSED_KEY: &str = "update.dismissed";

/// The commit this binary was built from (see build.rs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Build {
    pub sha: &'static str,
    pub commit_time: u64,
}

impl Build {
    /// `None` for builds without (valid) git metadata: those never check.
    pub fn current() -> Option<Self> {
        Self::parse(
            option_env!("TELAR_BUILD_SHA"),
            option_env!("TELAR_BUILD_TIME"),
        )
    }

    /// A full 40-character hex sha and a unix commit time, else `None`.
    pub fn parse(sha: Option<&'static str>, commit_time: Option<&str>) -> Option<Self> {
        let sha = sha.filter(|s| is_full_sha(s))?;
        let commit_time = commit_time?.parse().ok()?;
        Some(Self { sha, commit_time })
    }
}

fn is_full_sha(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `nightly.json`, written by `.github/workflows/build-macos.yml`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Manifest {
    pub version: String,
    pub sha: String,
    pub commit_time: u64,
    pub url: String,
}

impl Manifest {
    pub fn short_sha(&self) -> &str {
        &self.sha[..7]
    }
}

pub fn parse(json: &str) -> Option<Manifest> {
    let m: Manifest = serde_json::from_str(json).ok()?;
    (is_full_sha(&m.sha) && m.url.starts_with(RELEASES)).then_some(m)
}

/// Suggest `latest` when it is a newer commit than this build and was not
/// `skipped` (Later, saved) or already opened this session (Download).
pub fn offer(current: Build, latest: &Manifest, skipped: &[&str]) -> bool {
    latest.sha != current.sha
        && latest.commit_time > current.commit_time
        && !skipped.contains(&latest.sha.as_str())
}

/// `TELAR_NO_UPDATE_CHECK=1` (or `true`, `yes`, `on`) turns the check off.
pub fn enabled() -> bool {
    !disabled_by(std::env::var("TELAR_NO_UPDATE_CHECK").ok().as_deref())
}

fn disabled_by(value: Option<&str>) -> bool {
    value.is_some_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

/// Delay before the next check, sooner when this one failed.
pub fn next_check(succeeded: bool) -> Duration {
    if succeeded { CHECK_EVERY } else { RETRY_AFTER }
}

/// `TELAR_UPDATE_MANIFEST_URL` overrides the source (tests, mirrors).
pub fn manifest_url() -> String {
    std::env::var("TELAR_UPDATE_MANIFEST_URL").unwrap_or_else(|_| MANIFEST_URL.into())
}

/// Fetches with the system curl: no HTTP stack in the app, and proxies and
/// certificates follow macOS. Errors say why, for the log; the UI ignores them.
pub fn fetch(url: &str) -> Result<Manifest, String> {
    let out = Command::new("/usr/bin/curl")
        .args([
            "-fsSL",
            "--max-time",
            "10",
            "--max-filesize",
            "65536",
            "--proto",
            "=https,file",
            "--proto-redir",
            "=https",
            "--",
            url,
        ])
        .output()
        .map_err(|err| format!("could not run curl: {err}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "curl exited with {}: {}",
            out.status,
            stderr.trim()
        ));
    }
    std::str::from_utf8(&out.stdout)
        .ok()
        .and_then(parse)
        .ok_or_else(|| "invalid manifest".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "623889b0123456789abcdef0123456789abcdef0";
    const NOT_HEX: &str = "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz";

    fn manifest(sha: &str, commit_time: u64) -> String {
        format!(
            r#"{{"version":"0.10.1","sha":"{sha}","commit_time":{commit_time},"url":"https://github.com/neux-ai-lab/telar/releases/tag/nightly"}}"#
        )
    }

    #[test]
    fn parses_the_ci_manifest_and_rejects_foreign_links() {
        let m = parse(&manifest(SHA, 200)).unwrap();
        assert_eq!(m.short_sha(), "623889b");
        assert_eq!(m.commit_time, 200);
        assert!(parse(&manifest("623889b", 200)).is_none(), "short sha");
        assert!(parse(&manifest(&"z".repeat(40), 200)).is_none(), "not hex");
        let foreign = manifest(SHA, 200).replace("github.com/neux-ai-lab", "evil.example");
        assert!(parse(&foreign).is_none());
        assert!(parse("not json").is_none());
    }

    #[test]
    fn offers_only_newer_commits_that_were_not_skipped() {
        let current = Build {
            sha: "1111111111111111111111111111111111111111",
            commit_time: 100,
        };
        let newer = parse(&manifest(SHA, 200)).unwrap();
        assert!(offer(current, &newer, &[]));
        assert!(!offer(current, &newer, &[SHA]), "skipped with Later");
        assert!(
            !offer(current, &newer, &["other", SHA]),
            "hidden after Download"
        );
        assert!(offer(current, &newer, &[current.sha]), "older skip");
        let older = parse(&manifest(SHA, 50)).unwrap();
        assert!(!offer(current, &older, &[]), "local build ahead of main");
        let same = Build {
            sha: SHA,
            commit_time: 100,
        };
        assert!(!offer(same, &newer, &[]), "already running it");
    }

    #[test]
    fn fetch_reads_a_manifest_and_explains_failures() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nightly.json");
        std::fs::write(&path, manifest(SHA, 200)).unwrap();
        let url = format!("file://{}", path.display());
        assert_eq!(fetch(&url).unwrap().sha, SHA);
        let missing = format!("file://{}", dir.path().join("missing.json").display());
        assert!(fetch(&missing).unwrap_err().contains("curl exited"));
        std::fs::write(&path, "{}").unwrap();
        assert!(fetch(&url).unwrap_err().contains("invalid manifest"));
    }

    #[test]
    fn build_metadata_is_validated() {
        let build = Build::parse(Some(SHA), Some("1700000000")).unwrap();
        assert_eq!((build.sha, build.commit_time), (SHA, 1_700_000_000));
        assert!(Build::parse(None, Some("1700000000")).is_none(), "no git");
        assert!(Build::parse(Some(SHA), None).is_none());
        assert!(
            Build::parse(Some("abc"), Some("1700000000")).is_none(),
            "short"
        );
        assert!(Build::parse(Some(NOT_HEX), Some("1")).is_none(), "not hex");
        assert!(Build::parse(Some(SHA), Some("soon")).is_none());
    }

    /// Built from a git checkout (as here and in CI), build.rs must embed this
    /// commit. Source tarballs without git have nothing to compare against.
    #[test]
    fn checkouts_embed_their_commit() {
        let dir = env!("CARGO_MANIFEST_DIR");
        let Ok(out) = Command::new("git")
            .args(["-C", dir, "rev-parse", "HEAD"])
            .output()
        else {
            return;
        };
        if !out.status.success() || std::env::var_os("TELAR_BUILD_SHA").is_some() {
            return;
        }
        let head = String::from_utf8(out.stdout).unwrap();
        let build = Build::current().expect("build.rs embedded no commit");
        // HEAD may have moved since compiling; it must still be a real commit.
        let embedded = Command::new("git")
            .args([
                "-C",
                dir,
                "cat-file",
                "-e",
                &format!("{}^{{commit}}", build.sha),
            ])
            .status()
            .unwrap();
        assert!(
            embedded.success(),
            "{} is not a commit (HEAD {head})",
            build.sha
        );
        assert!(build.commit_time > 1_600_000_000);
    }

    #[test]
    fn only_affirmative_values_disable_the_check() {
        for value in ["1", "true", "YES", " yes ", "on"] {
            assert!(disabled_by(Some(value)), "{value:?}");
        }
        for value in [None, Some(""), Some("0"), Some("false"), Some("no")] {
            assert!(!disabled_by(value), "{value:?}");
        }
    }

    #[test]
    fn a_failed_check_retries_sooner() {
        assert!(next_check(false) < next_check(true));
        assert_eq!(next_check(true), CHECK_EVERY);
    }
}
