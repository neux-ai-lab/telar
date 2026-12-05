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
/// Store key: sha of the build the user chose to skip.
pub const DISMISSED_KEY: &str = "update.dismissed";

/// The commit this binary was built from (see build.rs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Build {
    pub sha: &'static str,
    pub commit_time: u64,
}

impl Build {
    /// `None` for builds without git metadata: those never check for updates.
    pub fn current() -> Option<Self> {
        let sha = option_env!("TELAR_BUILD_SHA").filter(|s| !s.is_empty())?;
        let commit_time = option_env!("TELAR_BUILD_TIME")?.parse().ok()?;
        Some(Self { sha, commit_time })
    }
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
    let valid_sha = m.sha.len() == 40 && m.sha.bytes().all(|b| b.is_ascii_hexdigit());
    (valid_sha && m.url.starts_with(RELEASES)).then_some(m)
}

/// Suggest `latest` when it is a newer commit than this build and was not skipped.
pub fn offer(current: Build, latest: &Manifest, dismissed: Option<&str>) -> bool {
    latest.sha != current.sha
        && latest.commit_time > current.commit_time
        && dismissed != Some(latest.sha.as_str())
}

/// `TELAR_NO_UPDATE_CHECK=1` turns the check off.
pub fn enabled() -> bool {
    std::env::var_os("TELAR_NO_UPDATE_CHECK").is_none()
}

/// `TELAR_UPDATE_MANIFEST_URL` overrides the source (tests, mirrors).
pub fn manifest_url() -> String {
    std::env::var("TELAR_UPDATE_MANIFEST_URL").unwrap_or_else(|_| MANIFEST_URL.into())
}

/// Fetches with the system curl: no HTTP stack in the app, and proxies and
/// certificates follow macOS. Any failure means "no update known".
pub fn fetch(url: &str) -> Option<Manifest> {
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
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse(std::str::from_utf8(&out.stdout).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "623889b0123456789abcdef0123456789abcdef0";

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
        assert!(offer(current, &newer, None));
        assert!(!offer(current, &newer, Some(SHA)), "skipped by the user");
        assert!(offer(current, &newer, Some(current.sha)), "older skip");
        let older = parse(&manifest(SHA, 50)).unwrap();
        assert!(!offer(current, &older, None), "local build ahead of main");
        let same = Build {
            sha: "623889b0123456789abcdef0123456789abcdef0",
            commit_time: 100,
        };
        assert!(!offer(same, &newer, None), "already running it");
    }

    #[test]
    fn fetch_reads_a_manifest_and_tolerates_failures() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nightly.json");
        std::fs::write(&path, manifest(SHA, 200)).unwrap();
        let url = format!("file://{}", path.display());
        assert_eq!(fetch(&url).unwrap().sha, SHA);
        let missing = format!("file://{}", dir.path().join("missing.json").display());
        assert!(fetch(&missing).is_none());
        std::fs::write(&path, "{}").unwrap();
        assert!(fetch(&url).is_none());
    }

    #[test]
    fn this_build_knows_its_commit() {
        // build.rs embeds git metadata when building from a checkout.
        let build = Build::current().expect("TELAR_BUILD_SHA/TIME");
        assert_eq!(build.sha.len(), 40);
        assert!(build.commit_time > 1_600_000_000);
    }
}
