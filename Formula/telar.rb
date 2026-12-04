class Telar < Formula
  desc "Terminal for coding agents, workspaces, and Git worktrees"
  homepage "https://github.com/neux-ai-lab/telar"
  license "Apache-2.0"
  head "https://github.com/neux-ai-lab/telar.git", branch: "main"

  depends_on "rust" => :build
  depends_on macos: :sequoia

  # Match scripts/carapace.lock. The sidecar is fetched and verified by Homebrew.
  on_arm do
    resource "carapace" do
      url "https://github.com/carapace-sh/carapace-bin/releases/download/v1.8.5/carapace-bin_1.8.5_darwin_arm64.tar.gz"
      sha256 "570917704105be2a2bb0f3d436bf13f772a151ddeb6d644767caba932598a28f"
    end
  end

  on_intel do
    resource "carapace" do
      url "https://github.com/carapace-sh/carapace-bin/releases/download/v1.8.5/carapace-bin_1.8.5_darwin_amd64.tar.gz"
      sha256 "0c31620c56d1814e4a433a8403e3ff0e12f9c09ef6fbe3a937aca9e2ada973e7"
    end
  end

  deny_network_access!

  def fetch
    system "cargo", "fetch", *std_cargo_fetch_args
  end

  def install
    ENV["MACOSX_DEPLOYMENT_TARGET"] = "15.0"
    target = buildpath/"brew-target"
    system "cargo", "build", "--workspace", "--bins", "--release", "--locked", "--offline",
           "--jobs", ENV.make_jobs.to_s, "--target-dir", target

    # Telar discovers helpers next to its actual Mach-O executable.
    libexec.install target/"release/telar", target/"release/telar-hook"
    resource("carapace").stage do
      libexec.install "carapace", "LICENSE" => "LICENSE-carapace"
    end
    bin.write_exec_script libexec/"telar"
  end

  test do
    assert_predicate bin/"telar", :executable?
    assert_predicate libexec/"telar", :executable?
    assert_predicate libexec/"telar-hook", :executable?
    assert_match "1.8.5", shell_output("#{libexec}/carapace --version")
  end
end
