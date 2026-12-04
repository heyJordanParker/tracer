class Tracer < Formula
  desc "Code intelligence for coding agents"
  homepage "https://github.com/heyJordanParker/tracer"
  version "0.12.1"
  license "MIT"

  depends_on "ast-grep"
  depends_on "ripgrep"
  depends_on "scc"
  depends_on "universal-ctags"

  on_macos do
    on_arm do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.12.1/trace-darwin-arm64"
      sha256 "f3e8ce5caa6ed68e5a2d59b2ef69519a2eab4e76d1f38e70bb9f0817925d8efa"
    end
    on_intel do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.12.1/trace-darwin-x64"
      sha256 "3a90712e773673965ea2b0039dcce104bdb2b96e2224cbb8c6418049c3620184"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.12.1/trace-linux-arm64"
      sha256 "0f475e766f5dac6c7602ba51f0e9230656fea087876a224f7c86eb8d95e9a09c"
    end
    on_intel do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.12.1/trace-linux-x64"
      sha256 "83e3788c05fccd2bd2bd1d925c5a065e9c5e31ee1a22f70829a08f785fb150c2"
    end
  end

  def install
    bin.install Dir["trace-*"].fetch(0) => "trace"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/trace --version")
    system "git", "init", "--quiet"
    (testpath/"app.py").write "def total(items):\n    return sum(items)\n"
    assert_match "def total(items)", shell_output("#{bin}/trace structure app.py")
  end
end
