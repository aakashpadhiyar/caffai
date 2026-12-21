# caffai

Keeps your Mac awake, from the menu bar or the terminal. The core (CLI and background engine) is Rust and also runs on Linux; the macOS menu bar app is SwiftUI and talks to the core over a local socket. Builds with the Command Line Tools and Cargo.

Developed by [Aakash Padhiyar](https://aakashpadhiyar.github.io/).

![icon](assets/icon.svg)

## Install

- **Disk image:** download `caffai.dmg` from Releases, drag caffai to Applications. It is ad-hoc signed, not notarized: allow the first launch in System Settings → Privacy & Security → Open Anyway.
- **The `caffai` command:** in the app, Settings → CLI → Install command (links `~/.local/bin/caffai`), or `ln -sf /Applications/caffai.app/Contents/Resources/bin/caffai ~/.local/bin/caffai`.
- **Homebrew:** `brew install --cask aakashpadhiyar/caffai/caffai` for the app and the command, or `brew install aakashpadhiyar/caffai/caffai` for the command only, built from source (macOS or Linux, with shell completions). Pick one.

Site: <https://aakashpadhiyar.github.io/caffai/> (from `docs/`).

## Build

```sh
./build.sh            # cargo tests, then build/caffai.app and build/caffai
./build.sh install    # also copy to ~/Applications and link ~/.local/bin/caffai
```

Apple silicon, macOS 13+. The app is ad-hoc signed, so the first launch needs right-click → Open.

Linux (CLI only): `cd core && cargo build --release`, then put `target/release/caffai` on your PATH. See [Linux](#linux).

## Release

```sh
./build.sh && ./release.sh
```

`release.sh` uploads nothing. It writes `build/release/caffai.dmg` and `build/release/caffai-<version>.tar.gz`, and fills in the version and checksums in `packaging/homebrew-caffai/`. To publish: tag `v<version>`, attach both files to the GitHub release, and push `packaging/homebrew-caffai` as the repository `homebrew-caffai`.

## Use

```sh
caffai                           # what is on, and until when
caffai on 90m                    # also: 1h30, until 6pm, quiet 10m, signal agent
caffai off
caffai run -- cargo build        # awake while a command runs, exit code passed through
caffai watch app Xcode           # or: watch file ~/big.dmg | watch pid 1234
caffai agent                     # profiles: agent build download present overnight
caffai why                       # what is keeping the Mac awake right now
caffai doctor
caffai hooks claude-code         # keep awake only while a coding agent works
```

Sessions live in a small background process, `caffai serve`, which the CLI or the app starts when needed and which exits after a minute with nothing on. The menu bar app is only a view of it, so a session started in the terminal shows up in the menu and the other way round. Quitting the app ends the session.

Profiles live in `~/.config/caffai/profiles.toml`; a `.caffai.toml` in a project folder overrides them (`caffai profile edit` writes a commented template).

## Focus Run

macOS can't keep one app awake while others sleep, because sleep is system-wide. Focus Run keeps the Mac awake, lets the display sleep, and pushes every app you didn't choose into the background priority band (low CPU, throttled disk access), or pauses it with SIGSTOP if you pick Freeze. Freeze also stops the paused app's network traffic. Background priority alone did not reliably reduce an app's download speed when measured, so caffai makes no bandwidth promise for slowed apps.

- Start it with `caffai focus <apps...>` or the Focus Run switch in the menu.
- Only apps in `/Applications`, `~/Applications` and `/System/Applications` are touched. Finder, Dock, the menu bar and system services never are.
- Apps playing or capturing audio are never frozen. Opening a frozen app resumes it.
- Every change is written to `~/Library/Application Support/caffai/ledger.json` and undone when the session ends, when the app quits, and at the next launch or CLI call if caffai crashed.
- Browser tabs are not reachable from outside the browser, so the whole browser is slowed unless you keep it.

## Lid closed

Needs a root helper (`caffai lid install`, or Settings → Lid & Power; macOS asks for your password). While a caffai process holds a `caffai lid` assertion, `caffai-lid` runs `pmset -a disablesleep 1`; when the assertion is gone it runs `disablesleep 0` within a second, and puts the Mac to sleep 20 s later if the lid is still shut. It only honours assertions from the executables it was installed with. Remove it with `caffai lid uninstall`.

While the lid is shut, the built-in display is turned all the way down and put back to your level when you open it. The saved level is kept on disk, so it comes back even if caffai crashed while the lid was closed.

Tested 2026-12-21 on an M-series MacBook on battery: lid closed for 1 min 45 s, no sleep, no gaps in a 5 s heartbeat.

## Safety stops

A session ends on battery below the floor (default 20%) or at a serious thermal state, and never blocks an explicit Sleep.

## Linux

The same `caffai` command, built from `core/`. Needs systemd (logind).

| | How |
|---|---|
| Stay awake | `systemd-inhibit --what=sleep`, tied to caffai's pid so it can't outlive it |
| Display awake | `--what=idle`: honoured by KDE and most desktops; GNOME uses its own inhibitor, so the screen may still blank there |
| Lid closed | `--what=handle-lid-switch`. Nothing to install, no root |
| Focus Run, slow | desktop apps run in `app-*.scope` units; slowing sets that unit's CPUWeight and IOWeight to 1 (`systemctl --user set-property --runtime`) and back to 100 after |
| Focus Run, freeze | SIGSTOP, as on macOS. Opening a frozen app doesn't wake it (Wayland has no portable "frontmost app"); keep it or run `caffai off` |
| Battery, lid, brightness | `/sys/class/power_supply`, `/proc/acpi/button/lid`, `/sys/class/backlight` (dimming needs write access, often the `video` group) |
| Not on Linux | heat stop (no system thermal level), "playing audio" detection, `caffai why` lists logind inhibitors instead |

Only processes inside a desktop app unit are ever slowed or frozen, so your shell, the desktop itself and system services are left alone.

## Not built yet

Triggers (Wi-Fi, power, display, app rules), Drive Alive, mouse nudge, global hotkey, `caffai://` URL scheme, App Intents, Intel closed-lid path, browser tab extension. Profiles that use unsupported keys are refused with a message rather than ignored.

## Testing

`./build.sh` runs the unit checks. For anything that starts a session, isolate it so it can't reach a caffai you are running or touch your real apps:

```sh
export CAFFAI_SUPPORT=/tmp/caffai-test           # own socket, ledger, config and log
export CAFFAI_APP_ROOTS="$HOME/Applications/Zz"  # Focus Run may only touch apps under this prefix
```

On Linux `CAFFAI_APP_ROOTS` is a list of executable path prefixes, and matching processes count as apps.

## Layout

```
core/              Rust: the caffai command, `caffai serve` and caffai-lid
  src/engine.rs    a session: assertions, timers, signals, safety stops
  src/focus.rs     Focus Run and its crash-safe ledger
  src/sys/         macOS (IOKit, libproc) and Linux (logind, /proc, systemd units)
  src/server.rs    the control socket, one JSON line each way
app/               Swift: menu bar popover and settings, a client of the core
docs/              the website (GitHub Pages, plain HTML/CSS/JS)
packaging/         the Homebrew tap: cask (app) and formula (CLI)
design/            the plan page
```

MIT licence. © 2026 Aakash Padhiyar.
