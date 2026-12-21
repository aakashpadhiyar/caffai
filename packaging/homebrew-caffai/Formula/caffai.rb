class Caffai < Formula
  desc "Keep your computer awake from the terminal, with per-project profiles"
  homepage "https://aakashpadhiyar.github.io/caffai/"
  url "https://github.com/aakashpadhiyar/caffai/releases/download/v0.1.0/caffai-0.1.0.tar.gz"
  sha256 "a1a8805d5ffb297ba78836d721757688faae3069bd26fc1f37aba807d3558c70"
  license "MIT"

  depends_on "rust" => :build

  def install
    system "cargo", "install", *std_cargo_args(path: "core")
    generate_completions_from_executable(bin/"caffai", "completions")
  end

  def caveats
    on_macos do
      <<~EOS
        This is the command line tool only. For the menu bar app as well:
          brew install --cask aakashpadhiyar/caffai/caffai
        Closed-lid mode needs a small root helper: caffai lid install
        (run it again after `brew upgrade caffai`, since the helper only
        trusts the binary path it was installed with).
      EOS
    end
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/caffai --version")
    assert_match "overnight", shell_output("#{bin}/caffai profile list")
    assert_match "off", shell_output("#{bin}/caffai status")
  end
end
