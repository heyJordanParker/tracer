class Tracer < Formula
  desc "Code intelligence for coding agents"
  homepage "https://github.com/heyJordanParker/tracer"
  version "0.12.0"
  license "MIT"

  depends_on "ast-grep"
  depends_on "ripgrep"
  depends_on "scc"
  depends_on "universal-ctags"

  on_macos do
    on_arm do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.12.0/trace-darwin-arm64"
      sha256 "c664ca9ce4114e499f0479291d10002d1173d561a49f1a05243d3c0f858b1264"
    end
    on_intel do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.12.0/trace-darwin-x64"
      sha256 "a22bca81a270b869eb707c27d6596efcb665275c0249c9b8bc3da93df2bab2ea"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.12.0/trace-linux-arm64"
      sha256 "f164b83908affa143fb78a65dd8b96924d075845b2e4030194224f004a25d347"
    end
    on_intel do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.12.0/trace-linux-x64"
      sha256 "8ed8c3fc5e90b7983cece3617e1ce5d3a21eed57efa1df7a34b7a13d31b09d2e"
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
