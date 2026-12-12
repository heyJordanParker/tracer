class Tracer < Formula
  desc "Code intelligence for coding agents"
  homepage "https://github.com/heyJordanParker/tracer"
  version "0.12.4"
  license "MIT"

  deprecate! date: "2026-12-12", because: "no longer saves tokens on current models"

  depends_on "ast-grep"
  depends_on "ripgrep"
  depends_on "scc"
  depends_on "universal-ctags"

  on_macos do
    on_arm do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.12.4/trace-darwin-arm64"
      sha256 "7ed01da2fe0322114581851c973214d8340f6ccb57d7fb61cfc5b4a147f58890"
    end
    on_intel do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.12.4/trace-darwin-x64"
      sha256 "a52a9bd6689a0a83cad62dd2d45d493b2c866af56f54fe61d521cbeba85ef2b1"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.12.4/trace-linux-arm64"
      sha256 "e61d3804b95cd897224364ebfeabd141d1fa017c2851e02fc75ee2137f0fea85"
    end
    on_intel do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.12.4/trace-linux-x64"
      sha256 "0bf346a045f4bb92c5499e682f7eed92e51115e6ab4ee7da18b7567b8866e8f0"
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
