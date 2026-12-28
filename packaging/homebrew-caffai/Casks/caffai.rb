cask "caffai" do
  version "0.2.0"
  sha256 "8cc894ab7c9ad7b7fb8dcff257451bc65ed7121d3be9e628d46a0574275dc874"

  url "https://github.com/aakashpadhiyar/caffai/releases/download/v#{version}/caffai.dmg"
  name "caffai"
  desc "Keep-awake utility for the menu bar and the command-line"
  homepage "https://aakashpadhiyar.github.io/caffai/"

  depends_on arch: :arm64
  depends_on macos: :ventura

  app "caffai.app"
  binary "#{appdir}/caffai.app/Contents/Resources/bin/caffai"

  # caffai is ad-hoc signed, not notarized: without this, Gatekeeper kills both the app and the
  # `caffai` command on first run. Installing from this tap is the consent to run it.
  postflight_steps do
    run "/usr/bin/xattr", args:           ["-dr", "com.apple.quarantine", "{{appdir}}/caffai.app"],
                          writable_paths: ["caffai.app"],
                          writable_base:  :appdir
  end

  # Quitting the app ends its session, which also undoes any Focus Run changes.
  # The lid helper is optional; its daemon resets `pmset disablesleep` when it stops.
  uninstall launchctl: "io.github.aakashpadhiyar.caffai.lid",
            quit:      "io.github.aakashpadhiyar.caffai",
            delete:    [
              "/Library/Application Support/caffai",
              "/Library/LaunchDaemons/io.github.aakashpadhiyar.caffai.lid.plist",
            ]

  zap trash: [
    "~/.config/caffai",
    "~/Library/Application Support/caffai",
    "~/Library/Preferences/io.github.aakashpadhiyar.caffai.plist",
  ]

  caveats <<~EOS
    caffai is not notarized by Apple. This cask clears the download quarantine
    so the app and the `caffai` command can run.
  EOS
end
