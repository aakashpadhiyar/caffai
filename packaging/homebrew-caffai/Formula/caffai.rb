class Caffai < Formula
  desc "Keep your computer awake from the terminal, with per-project profiles"
  homepage "https://aakashpadhiyar.github.io/caffai/"
  url "https://github.com/aakashpadhiyar/caffai/releases/download/v0.2.0/caffai-0.2.0.tar.gz"
  sha256 "17cc3b1dc6454b9115d5cb57ead93fb22df0e4d91cf3231376f12635514b21ca"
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
