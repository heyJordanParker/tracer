class Tracer < Formula
  desc "Code intelligence for coding agents"
  homepage "https://github.com/heyJordanParker/tracer"
  version "0.12.2"
  license "MIT"

  depends_on "ast-grep"
  depends_on "ripgrep"
  depends_on "scc"
  depends_on "universal-ctags"

  on_macos do
    on_arm do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.12.2/trace-darwin-arm64"
      sha256 "f655d76272b9ade4421ea88c250664d5514ab6ef65f511705af1117065c37dee"
    end
    on_intel do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.12.2/trace-darwin-x64"
      sha256 "976136d69c1ab771846403f18118ab3a0aa177b12a26e27c0c136033ad8f01d7"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.12.2/trace-linux-arm64"
      sha256 "03836a1202a5a730dab6e57d1486b4ad3628e827b6d57a4cfa5480a85c7730ab"
    end
    on_intel do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.12.2/trace-linux-x64"
      sha256 "0b139ab18f612e1e15091dad17547aa5fd56cd66e68c15e41d7576e9d18a3cdc"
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
