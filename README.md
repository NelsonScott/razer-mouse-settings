<div align="center">

<img src="data/icons/xyz.scottnelson.RazerMouseSettings.svg" width="96" alt="">

# Razer Mouse Settings

**Unofficial settings app for Razer mice on Linux: speed (DPI), saved speeds
and report rate, stored in the mouse.** A small GNOME window with one speed
slider, the speeds the buttons behind the wheel switch between, and the
report rate. Rust + GTK4 + libadwaita, talking to the mouse directly: no
driver, no daemon, no account.

[![CI](https://github.com/NelsonScott/razer-mouse-settings/actions/workflows/ci.yml/badge.svg)](https://github.com/NelsonScott/razer-mouse-settings/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/NelsonScott/razer-mouse-settings)](https://github.com/NelsonScott/razer-mouse-settings/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

<img src="data/screenshots/main-light.png" width="380" alt="Razer Mouse Settings in light mode: the speed slider at 1600 DPI and three saved speeds">
<img src="data/screenshots/main-dark.png" width="380" alt="The same window in dark mode">

</div>

> Not affiliated with or endorsed by Razer Inc. Razer and Basilisk are
> trademarks of Razer Inc. Built with Claude as co-pilot (like most things
> these days); I reviewed it, made sure the test suite is solid, and did
> manual testing against my own Razer Basilisk V2.

Features:

- One slider for the speed (100 to 20,000 DPI), or click the number and
  type it.
- The speeds saved in the mouse (one to five, the ones the two buttons
  behind the wheel cycle through) as chips: click to switch, × to remove,
  "+ Save another speed" to add one.
- Under More: report rate (125, 500, 1000 Hz), which profile is in use, and
  the factory speeds.
- Everything is saved inside the mouse, so it is the same on any computer.
- Pressing the DPI buttons on the mouse shows up in the window.
- On GNOME (RPM or plain `cargo` build, not the Flatpak bundle), the desktop
  pointer speed too.
- Light and dark, following the system.

The protocol is the one [OpenRazer](https://openrazer.github.io/) documented;
none of its code is used.

## Supported hardware

| Mouse | USB id | Status |
| --- | --- | --- |
| Razer Basilisk V2 (wired) | 1532:0085 | Tested, see below |
| Any other Razer mouse | 1532:xxxx | Found and shown **read-only**: nothing is ever written to it |

On the Basilisk V2, checked on a real mouse: every read; changing a speed
with five saved; removing a saved speed (the mouse kept the four that were
left); switching the report rate to 500 Hz and back to 1000 Hz. Not yet
checked on a real mouse (the app does them, and reads the mouse back
afterwards to show what it really has): fewer than four saved speeds,
Restore factory speeds, and a mouse with more than one profile.

For another model the window says "Razer &lt;name&gt; is not tested yet" and
shows what it could read. To help add it, click **Copy report** (every read
once, as hex; it sends nothing that changes the mouse) and paste it into a
[new issue](https://github.com/NelsonScott/razer-mouse-settings/issues/new?template=new-model.md) with the model
name. Wireless dongles have their own ids and are untested.

If the OpenRazer driver or daemon is running, it talks to the same mouse and
may undo changes made here.

## Allow access to the mouse (once)

The app opens the mouse's settings interface (`/dev/hidraw*`) as you, which
needs a udev rule. The RPM installs it. For the Flatpak or a source build,
from a clone of this repo (or use the one-line command the app shows):

```sh
sudo install -m 644 data/70-razer-mouse.rules /etc/udev/rules.d/
sudo udevadm control --reload && sudo udevadm trigger --subsystem-match=hidraw --action=add
```

The rule gives the logged-in user access to USB interface 0 of the tested
models only (not the keyboard-like interfaces 1 and 2). Without it the app
says so and shows the exact one-line command for your model, with a Copy
button.

## Install

### Flatpak bundle (any distro, no root except the udev rule)

Download `razer-mouse-settings.flatpak` from the
[latest release](https://github.com/NelsonScott/razer-mouse-settings/releases/latest)
(CI builds it for every tagged release), then:

```sh
flatpak install --user razer-mouse-settings.flatpak   # pulls the GNOME 51 runtime from Flathub if needed
```

Then add the udev rule above. Flatpak permissions: `--device=all` (there is
no narrower Flatpak permission for hidraw), the Wayland and fallback X11
sockets and shared memory. No filesystem or network access. The Flatpak
does not show the pointer speed row (GNOME Settings has the same slider).

### From source

```sh
git clone https://github.com/NelsonScott/razer-mouse-settings && cd razer-mouse-settings
scripts/install.sh                   # builds the Flatpak, installs it for your user
flatpak run xyz.scottnelson.RazerMouseSettings   # or "Razer Mouse Settings" in the app grid
scripts/install.sh --uninstall
```

`install.sh` needs only `flatpak`. On first run it installs, per user from
Flathub, the GNOME 51 SDK, the Rust SDK extension and `org.flatpak.Builder`
(unless a host `flatpak-builder` exists).

An RPM can be built from the same tree: `packaging/rpm/make-srpm.sh`, then
`rpmbuild --rebuild packaging/rpm/out/*.src.rpm`. It installs the app and the
udev rule, links the system GTK4 and libadwaita, and shows the pointer speed
row on GNOME.

### First look without changing anything

```sh
MOUSE_READONLY=1 flatpak run xyz.scottnelson.RazerMouseSettings
```

reads the mouse and refuses every write (the window says "Read-only mode").

## Develop

`scripts/dev.sh` runs cargo inside the same GNOME SDK the Flatpak uses, so no
`gtk4-devel` or host Rust toolchain is needed.

```sh
scripts/dev.sh build
scripts/test.sh small|medium|heavy|all             # tests by cost (small: before every commit)
scripts/dev.sh test                                # unit + fake-mouse tests
scripts/dev.sh clippy --all-targets -- -D warnings
scripts/dev.sh fmt --check
MOUSE_MOCK=1 scripts/dev.sh run                    # in-process fake mouse, in-memory settings
MOUSE_READONLY=1 scripts/dev.sh run                # the real mouse, writes refused
RUST_LOG=razer_mouse_settings=debug scripts/dev.sh run   # log every report sent
scripts/qa.sh                                      # headless QA: Xvfb, xdotool, screenshots
```

Plain host `cargo` works too after `sudo dnf install gtk4-devel
libadwaita-devel` (Debian/Ubuntu: `libgtk-4-dev libadwaita-1-dev`).

After changing dependencies run `scripts/update-cargo-sources.sh` and commit
`packaging/flatpak/cargo-sources.json` with `Cargo.lock`.

## Packaging

| Path | What |
| --- | --- |
| `packaging/flatpak/xyz.scottnelson.RazerMouseSettings.json` | Flatpak manifest (GNOME 51 runtime, rust-stable extension, offline cargo build) |
| `packaging/flatpak/host-settings.json` | local-only additions for `install.sh --host-settings` (pointer speed in the Flatpak via the legacy dconf permissions; never shipped) |
| `packaging/flatpak/cargo-sources.json` | generated by `scripts/update-cargo-sources.sh` |
| `packaging/rpm/razer-mouse-settings.spec` | RPM spec, vendored crates, `cargo-rpm-macros`, udev rule |
| `packaging/rpm/make-srpm.sh` | source + vendor tarballs from HEAD, then the SRPM |
| `data/` | desktop file, icons, AppStream metainfo, udev rule, screenshots |

A new version: bump `version` in `Cargo.toml` and `Version` in the spec, add a
`<release>` to the metainfo, commit and tag `vX.Y.Z`; CI attaches the Flatpak
bundle to the GitHub release.

## Environment variables

| Variable | Effect |
| --- | --- |
| `MOUSE_READONLY` | `1` refuses every write to the mouse and to settings. |
| `MOUSE_MOCK` | `1` uses an in-process fake mouse and in-memory settings. The `MOUSE_MOCK_*` knobs (unplugged, no access, busy, another model, ...) are listed in `CLAUDE.md`. |
| `MOUSE_MOCK_LOG` | File that receives every report the fake mouse saw (one per line). |
| `MOUSE_POLL_MS` | How often the current DPI is checked (default 2000). |
| `MOUSE_STATE_DIR` | Where the window size is kept (default `<data dir>/razer-mouse-settings`). |
| `RUST_LOG` | `env_logger` filter, default `info`. |

## Layout

```
src/protocol.rs    90-byte report builder and parsers (pure, tested against real replies)
src/models.rs      tested models, display names, the udev rule text
src/device.rs      the one place that sends: whitelist, read-only guard, busy rereads
src/stages.rs      saved speeds: every change planned as the full stage list
src/dpi_scale.rs   the slider's curve
src/hidraw.rs      finding Razer mice in sysfs, the ioctls
src/worker.rs      one thread owns the mouse; one event per request
src/mock.rs        the fake mouse (tests + MOUSE_MOCK)
src/ui/            the window and its stylesheet
tests/             fake-mouse and fake-sysfs tests
data/              .desktop, icons, metainfo, udev rule, screenshots
packaging/         flatpak/ and rpm/
scripts/           dev.sh, test.sh, qa.sh, perf.sh, install.sh, update-cargo-sources.sh
.github/           CI (fmt, clippy, tests on Fedora; Flatpak bundle; release on tags), issue template
```

## License

MIT, see `LICENSE`. The app icons are adwaita-icon-theme's (LGPL-3.0 or
CC-BY-SA-3.0), see `data/icons/README`.
