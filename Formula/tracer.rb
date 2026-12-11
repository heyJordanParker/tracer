class Tracer < Formula
  desc "Code intelligence for coding agents"
  homepage "https://github.com/heyJordanParker/tracer"
  version "0.12.3"
  license "MIT"

  depends_on "ast-grep"
  depends_on "ripgrep"
  depends_on "scc"
  depends_on "universal-ctags"

  on_macos do
    on_arm do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.12.3/trace-darwin-arm64"
      sha256 "71cf11cbd387c089a64f4170b50efce8e5351bb3911ce0d0d79209e00946fde0"
    end
    on_intel do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.12.3/trace-darwin-x64"
      sha256 "41d702e4720fc7853160eb76009af583c84ee5bbacb21d3a202389ee885d09e5"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.12.3/trace-linux-arm64"
      sha256 "155de5d390d9edec2bcb2e27d797d8107df854293280eb7a8b6428f4b397b2c8"
    end
    on_intel do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.12.3/trace-linux-x64"
      sha256 "fb02d4a1f1c6b400b1aa46a9e1fe6ab84e6f1db635c839897de4454cb594a9c5"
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
