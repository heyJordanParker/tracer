class Tracer < Formula
  desc "Code intelligence for coding agents"
  homepage "https://github.com/heyJordanParker/tracer"
  version "0.11.0"
  license "MIT"

  depends_on "ast-grep"
  depends_on "ripgrep"
  depends_on "scc"
  depends_on "universal-ctags"

  on_macos do
    on_arm do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.11.0/trace-darwin-arm64"
      sha256 "4f79ff78680bfb68a4a9536857254b46fedd17620dbd6d0b2e13c87ce4867bf8"
    end
    on_intel do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.11.0/trace-darwin-x64"
      sha256 "8a86738930489c65681b6287d9d30d1b459b087d228cb9554d8bcdbfa7403287"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.11.0/trace-linux-arm64"
      sha256 "f3c0fd83c72845ca3ad8cd4be5246f1032aa8fd2602a81aa0e08fc54e72419a2"
    end
    on_intel do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.11.0/trace-linux-x64"
      sha256 "ee5c550186e412fa27caa200a0f1e98c5f359be8477cf9b2c1aff0348645448f"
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
