# caffai

Keeps your Mac awake, from the menu bar or the terminal. The core (CLI and background engine) is Rust and also runs on Linux; the macOS menu bar app is SwiftUI and talks to the core over a local socket. Builds with the Command Line Tools and Cargo.

Developed by [Aakash Padhiyar](https://aakashpadhiyar.github.io/).

![icon](assets/icon.svg)

## Install

- **Disk image:** download `caffai.dmg` from Releases, drag caffai to Applications. It is ad-hoc signed, not notarized: allow the first launch in System Settings → Privacy & Security → Open Anyway.
- **The `caffai` command:** in the app, Settings → General → Terminal → Install (links `~/.local/bin/caffai`), or `ln -sf /Applications/caffai.app/Contents/Resources/bin/caffai ~/.local/bin/caffai`.
- **Homebrew:** `brew install --cask aakashpadhiyar/caffai/caffai` for the app and the command, or `brew install aakashpadhiyar/caffai/caffai` for the command only, built from source (macOS or Linux, with shell completions). Pick one. If Homebrew says the tap isn't trusted, run `brew trust aakashpadhiyar/caffai` first.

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
caffai on 90m                    # also: 1h30, 2d, until 6pm, until tomorrow 9am, quiet 10m, signal agent
caffai off
caffai status -q                 # no output; exit 0 when awake, 1 when not, for scripts
caffai run -- cargo build        # awake while a command runs, exit code passed through
caffai watch app Xcode           # or: watch file ~/big.dmg | watch pid 1234
caffai agent                     # profiles: agent build download present overnight
caffai why                       # what is keeping the Mac awake right now
caffai usage                     # what each coding agent has left (5h, week); --pick the ones you work on
caffai doctor
caffai hooks claude-code         # keep awake only while a coding agent works (--wait 20m|off: what to do at an approval prompt)
caffai hooks shell               # the same idea for any script: run, or signal with a lease
caffai log --since 1d --json     # what started and ended sessions, and why
```

Flags are checked: `caffai on 10m --flor 50` is an error with a suggestion, not a silent no-op, and `--` ends the flags (`caffai on -- -5m` is a bad duration, not an endless session). Durations go up to 30 days. Completions for zsh, bash and fish are generated from the same flag tables (`caffai completions zsh`).

Sessions live in a small background process, `caffai serve`, which the CLI or the app starts when needed and which exits after a minute with nothing on. The menu bar app is only a view of it, so a session started in the terminal shows up in the menu and the other way round. Quitting the app ends the session, unless it was started from a terminal or a hook: then the app asks whether to leave it running.

Profiles live in `~/.config/caffai/profiles.toml`; a `.caffai.toml` in a project folder overrides them (`caffai profile edit` writes a commented template).

## Focus Run

macOS can't keep one app awake while others sleep, because sleep is system-wide. Focus Run keeps the Mac awake, lets the display sleep, and pushes every app you didn't choose into the background priority band (low CPU, throttled disk access), or pauses it with SIGSTOP if you pick Freeze. Freeze also stops the paused app's network traffic. Background priority alone did not reliably reduce an app's download speed when measured, so caffai makes no bandwidth promise for slowed apps.

- Start it with `caffai focus <apps...>` or the Focus Run switch in the menu.
- Only apps in `/Applications`, `~/Applications` and `/System/Applications` are touched. Finder, Dock, the menu bar and system services never are.
- Apps playing or capturing audio are never frozen. Opening a frozen app resumes it.
- Every change is written to `~/Library/Application Support/caffai/ledger.json` and undone when the session ends, when the app quits, and at the next launch or CLI call if caffai crashed.
- Browser tabs are not reachable from outside the browser, so the whole browser is slowed unless you keep it.

## Lid closed

Needs a root helper (`caffai lid install`, or Settings → Lid & Power; macOS asks for your password). While a caffai process holds a `caffai lid` assertion, `caffai-lid` runs `pmset -a disablesleep 1`; when the assertion is gone it runs `disablesleep 0` within a second, and puts the Mac to sleep 20 s later if the lid is still shut. It only honours assertions from the executables it was installed with: the ones at the paths where you ran `caffai lid install`. That is why `install` refuses to run from a disk image, Downloads or a temp folder, and why the app asks you to move itself to Applications first. If you later run a different copy, `caffai lid status`, `caffai doctor` and the menu say "installed, but doesn't trust this copy" instead of "ready", and a closed-lid session starts with a warning. `caffai lid install` again fixes it. Remove it with `caffai lid uninstall`.

Five seconds after a closed-lid session starts, caffai asks `pmset` whether sleep really is disabled. If not (the helper is stopped or doesn't trust this copy), it warns and logs it.

While the lid is shut, the built-in display is turned all the way down and put back to your level when you open it. The saved level is kept on disk, so it comes back even if caffai crashed while the lid was closed.

Tested on an M-series MacBook: 3 min closed on power (2026-12-28) and 1 min 45 s on battery (2026-12-21), no sleep either time.

## Coding agents

`caffai usage` and the menu show the 5-hour and weekly limit left for each logged-in agent.

| Agent | Source | Tried with a real login |
|---|---|---|
| Claude Code | `claude -p /usage` | yes |
| Codex | `codex app-server` | yes |
| Antigravity | `agy usage --json` | yes |
| OpenCode Go | `opencode.ai/zen/go/v1/usage` | no |
| Grok | `grok usage --json` | no |
| Kimi | `api.kimi.com/coding/v1/usages` | no |

Background checks: every 3 min while an agent works (1 min when nearly out), 15 min when idle.

Fresh figures are read without starting anything: Codex from its session log, Claude Code from its status line. To turn the Claude one on, add to `~/.claude/settings.json` (also printed by `caffai hooks claude-code`):

```json
"statusLine": { "type": "command", "command": "caffai statusline" }
```

**Sleep on limit** (on by default; Settings → Lid & Power, or `--sleep off`): a closed-lid session ends when the agent is out and nothing has written a log for 10 minutes. Tick agents in the menu or `caffai usage --pick claude,codex`; all ticked agents must be out. Sessions tied to a command, app or download are left alone.

Other CLIs, in `~/.config/caffai/agents.toml`:

```toml
[myagent]
command = ["my-usage-script"]   # prints {"windows":[{"label":"5h","left":40,"resetsAt":"2027-01-01T00:00:00Z"}]}
activity = ["~/.myagent/sessions"]
```

`command` is optional: with `activity` alone, that agent's work keeps the Mac awake.

## Safety stops

A session ends, with a log entry and a notification, when:

- the battery is below the floor (default 20%, `--floor`, or Settings);
- the Mac reaches a serious thermal state (Settings → Temperature → "At that heat level" can make this log-only);
- the battery is warmer than `max_temp` with the lid closed (default 45 °C) or `open_temp` with it open (default 50 °C);
- the lid is closed, on battery, and the battery is below `lid_floor` (default 30%, never lower than the session's own floor; a floor of 0, "Off" in Settings, turns this off too) or the thermal state reaches `lid_heat` (default "fair");
- a closed-lid session has been running longer than `lid_max` (default 4 h, counted from when it started, and even if a hook keeps renewing it);
- a signal's lease runs out (a hook that stopped reporting can't keep the Mac awake: `--ttl` is at most 1 h).

It never blocks an explicit Sleep from the Apple menu. The closed-lid limits live in `~/.config/caffai/config.toml`, a file the app never writes:

```toml
max_temp = 45            # °C, battery temperature with the lid closed; 0 turns it off
open_temp = 50           # same, lid open
open_heat = "serious"    # or "critical": thermal level that ends a lid-open session
lid_max  = "4h"          # or "off"
lid_floor = 30           # percent
lid_heat = "fair"        # or "serious"
signals  = ["agent", "build"]   # names `caffai signal` accepts; leave out to allow any
```

Settings → Temperature sets the temperature and heat limits too, and wins over this file. `caffai doctor` prints the limits in effect and anything in the file it couldn't read. On macOS 27 the battery temperature comes from the battery's HID temperature sensor, since the usual IOKit key is gone.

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

`./build.sh test` runs everything without touching `build/` (a few minutes): the Rust unit tests, then five end-to-end suites against the release binary.

| Suite | What it covers |
|---|---|
| `tests/cli.sh` | every command and exit code, flag and duration checks, signals (lapse vs explicit off), each safety stop with faked readings, `update`, profiles, log rotation, hooks, completions, a stalled client, lid status without installing anything |
| `tests/focus.sh` | Focus Run against fake `Zz*.app` busy loops: slow, freeze, apps that vanish, recovery after `kill -9` of the engine |
| `tests/usage.sh` | `caffai usage` and the sleep rule against fake agent CLIs in a throw-away home: parsing, hung and junk replies, keys kept off the process list, each condition of the rule |
| `tests/lid.sh` | the root helper in dry mode: sleep goes off only for a listed copy, and comes back when a session ends, its process dies or the helper stops |
| `tests/app.sh` | the menu bar `Model` and popover against a real engine: toggles edit a session instead of restarting it, status decoding, popover sizes, polling that can't block the main thread |

Each suite copies the binary to a temp folder (which the root lid helper doesn't trust), uses its own socket, config and apps folder, never installs the lid helper and never touches `pmset disablesleep`. `lid install` and `lid uninstall` refuse outright while `CAFFAI_SUPPORT` is set. The fakes: `CAFFAI_FAKE_BATTERY`, `CAFFAI_FAKE_HEAT`, `CAFFAI_FAKE_TEMP`, `CAFFAI_FAKE_LID`, `CAFFAI_FAKE_SLEEPDISABLED` (each takes a value or `@/path/to/file`, re-read every time), `CAFFAI_LID_PLIST`, `CAFFAI_CHECK_EVERY`, `CAFFAI_NO_NOTIFY`.

The suites also fake the battery, heat and temperature, so a low or warm Mac can't fail them.

For anything else that starts a session, isolate it so it can't reach a caffai you are running or touch your real apps:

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
  src/usage/       what each coding agent has left, and when to stop waiting for it
app/               Swift: menu bar popover and settings, a client of the core
docs/              the website (GitHub Pages, plain HTML/CSS/JS)
packaging/         the Homebrew tap: cask (app) and formula (CLI)
tests/             cli.sh, focus.sh, usage.sh, lid.sh, app.sh (+ app/main.swift): end-to-end suites
design/            the plan page
```

MIT licence. © 2026 Aakash Padhiyar.
