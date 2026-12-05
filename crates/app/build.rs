//! Embeds the git commit Telar is built from, for the nightly update check.
//! `TELAR_BUILD_SHA` / `TELAR_BUILD_TIME` (unix seconds) override git.
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let text = text.trim();
    (out.status.success() && !text.is_empty()).then(|| text.to_string())
}

fn var(name: &str) -> Option<String> {
    println!("cargo:rerun-if-env-changed={name}");
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn main() {
    let sha = var("TELAR_BUILD_SHA").or_else(|| git(&["rev-parse", "HEAD"]));
    let time = var("TELAR_BUILD_TIME").or_else(|| git(&["show", "-s", "--format=%ct", "HEAD"]));
    if let (Some(sha), Some(time)) = (sha, time) {
        println!("cargo:rustc-env=TELAR_BUILD_SHA={sha}");
        println!("cargo:rustc-env=TELAR_BUILD_TIME={time}");
    }
    // Rebuild when HEAD moves (checkout, commit, pull).
    // Only existing files: a missing one would rerun this script on every build.
    if let Some(dir) = git(&["rev-parse", "--absolute-git-dir"]) {
        let head = git(&["symbolic-ref", "-q", "HEAD"]);
        let files = ["HEAD", "packed-refs"]
            .map(String::from)
            .into_iter()
            .chain(head);
        for file in files {
            let path = std::path::Path::new(&dir).join(file);
            if path.exists() {
                println!("cargo:rerun-if-changed={}", path.display());
            }
        }
    }
}
