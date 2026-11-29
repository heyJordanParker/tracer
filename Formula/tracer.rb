class Tracer < Formula
  desc "Code intelligence for coding agents"
  homepage "https://github.com/heyJordanParker/tracer"
  version "0.10.1"
  license "MIT"

  depends_on "ast-grep"
  depends_on "ripgrep"
  depends_on "scc"
  depends_on "universal-ctags"

  on_macos do
    on_arm do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.10.1/trace-darwin-arm64"
      sha256 "2536181535cf1dc085b7293801624798ad72448155fefa6bc365cd454d67a769"
    end
    on_intel do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.10.1/trace-darwin-x64"
      sha256 "046e1139150811f8c088d6657bf46d747981248fcd5eed56c523577bfd7ed958"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.10.1/trace-linux-arm64"
      sha256 "b2762efb47fa900888b0063bd8e5dbdc7f43dde483a4c7cc513943846654ae61"
    end
    on_intel do
      url "https://github.com/heyJordanParker/tracer/releases/download/v0.10.1/trace-linux-x64"
      sha256 "59d396ffa58dca53d3cb9673fed6a01946c36b8aa3b9e1388ffa6c2e72b60cd0"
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
