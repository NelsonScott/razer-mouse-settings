# Razer Mouse Settings: agent notes

A small GNOME window for the settings saved inside a Razer mouse: one speed
(DPI) slider, the saved speeds (the mouse's DPI stages, 1 to 5) as chips,
GNOME pointer speed where it can be reached, and under "More" report rate,
profile (read-only) and factory speeds. Tested on the Razer Basilisk V2 (USB
1532:0085) only; any other Razer mouse is found, read and shown read-only.
Rust + GTK4 + libadwaita, hidraw feature reports, no driver or daemon.

## Stack

- Rust 2021, gtk4-rs 0.11.5 (`v4_18`), libadwaita-rs 0.9.2 (`v1_8`),
  async-channel, libc, log/env_logger. Versions pinned with `=` in Cargo.toml.
- Name "Razer Mouse Settings" (`ui::APP_NAME`), app id
  `xyz.scottnelson.RazerMouseSettings` (`ui::APP_ID`; the desktop, metainfo,
  icon and manifest files are named after it because Flatpak exports only
  files with the app id's name), crate and binary `razer-mouse-settings`
  (library `razer_mouse_settings`), RPM `razer-mouse-settings`. The `MOUSE_`
  env vars, the `.mouse` CSS class and `70-razer-mouse.rules` name the
  device, not the app, and keep their names.
- Home: https://github.com/NelsonScott/razer-mouse-settings
- Built and run inside the `org.gnome.Sdk//51` Flatpak (no gtk4-devel needed
  on the host). Runtime GNOME 51, rust-stable extension 26.08.
- Talks to the mouse with hidraw feature reports (HIDIOCSFEATURE /
  HIDIOCGFEATURE, 91 bytes). The protocol facts follow OpenRazer's
  documentation of the 90-byte report. Needs `data/70-razer-mouse.rules`
  (uaccess on USB interface 0).

## Layout

- `src/protocol.rs`: report builder and parsers, pure, unit tested against
  bytes read from a real Basilisk V2. Status 2 = OK, 1 = busy.
- `src/models.rs`: the tested-models table, display names, the udev rule
  text and the one-line install command the app shows.
- `src/device.rs`: `Mouse`, the ONE place that sends. It refuses any report
  not in `protocol::Cmd`, every write in read-only mode and every write to an
  untested model; rereads busy replies; validates values instead of
  asserting. `report()` builds the "Copy report" text.
- `src/dpi_scale.rs`: the DPI slider's curve, pure, unit tested.
- `src/stages.rs`: saved speeds. Every change (switch, edit, add, remove,
  save, factory) is planned here as the full sorted stage list + active +
  DPI, or a `Skip` (nothing / duplicate / out of range). The worker sends
  the plan; the UI shows it before the readback.
- `src/hidraw.rs`: discovery (Razer vendor 1532 on USB, `:1.0/` in the
  sysfs path, `bInterfaceProtocol` 02; tested models first, then by node
  number) and the ioctls.
- `src/mock.rs`: the fake mouse for `MOUSE_MOCK=1` and the tests.
- `src/worker.rs`: one thread owns the mouse; one `Event` per `Request`.
- `src/ui/`: GTK. `style.css` holds both palettes.

## Commands

```sh
scripts/test.sh small|medium|heavy|all               # tests by cost, see Testing
scripts/perf.sh                                      # speed numbers, see Testing
scripts/dev.sh test                                  # unit + tests/*.rs
scripts/dev.sh clippy --all-targets -- -D warnings && scripts/dev.sh fmt --check
MOUSE_MOCK=1 scripts/dev.sh run                      # fake mouse + in-memory gsettings
MOUSE_READONLY=1 scripts/dev.sh run                  # real mouse, every write refused
scripts/qa.sh [--installed]                          # headless QA, see below
scripts/install.sh                                   # public Flatpak build + install --user
scripts/install.sh --host-settings                   # local-only: + pointer speed row
scripts/update-cargo-sources.sh                      # after any Cargo.lock change
packaging/rpm/make-srpm.sh                           # SRPM (then rpmbuild --rebuild)
```

Mock knobs (all optional): `MOUSE_MOCK_UNPLUGGED=1`, `MOUSE_MOCK_NO_ACCESS=1`,
`MOUSE_MOCK_REFUSE=<status>` (writes answered with that status),
`MOUSE_MOCK_FAIL_READS=<status>` (reads answered with that status),
`MOUSE_MOCK_BUSY=<n>` (every reply busy n times first),
`MOUSE_MOCK_NO_PROFILE=1` (the active profile cannot be read),
`MOUSE_MOCK_PRODUCT=<hex pid>` and `MOUSE_MOCK_NAME=<HID_NAME>` (another
model), `MOUSE_MOCK_COUNT=<n>` (Razer mice plugged in),
`MOUSE_MOCK_PLUG_AFTER_MS=<ms>` (starts unplugged, appears later),
`MOUSE_MOCK_UNPLUG_AFTER_MS=<ms>`, `MOUSE_MOCK_PRESS_AFTER_MS=<ms>` (the DPI
button behind the wheel is pressed once), `MOUSE_MOCK_PANIC_AFTER_MS=<ms>`
(the worker thread dies: "Lost contact"), `MOUSE_MOCK_LEVELS=1600,3200`
(the saved speeds), `MOUSE_MOCK_ACTIVE=<n>` (1-based, default the last),
`MOUSE_MOCK_DPI=<dpi>` (current DPI, default the active one's; another value
gives the "not saved" state), `MOUSE_MOCK_PROFILES=<n>`,
`MOUSE_MOCK_FIXED_COUNT=1` (set levels with other than five stages is
answered OK and ignored), `MOUSE_MOCK_LOG=<file>` (every report and settings
write, one line each; the sandbox /tmp is private, so put it under
`target/`). `MOUSE_POLL_MS` changes the 2 s poll; `MOUSE_STATE_DIR` where the
window size is kept.

Pointer speed row: shown only when `XDG_CURRENT_DESKTOP` contains GNOME and
the settings reach the desktop's: the native (RPM / cargo) build with
GIO's dconf backend, or the local `install.sh --host-settings` Flatpak
(`MOUSE_HOST_SETTINGS=1`). That build adds dconf's GIO module and the legacy
direct-dconf permissions (`packaging/flatpak/host-settings.json`), and
`main.rs` points `XDG_CONFIG_HOME` at the host's `~/.config` so dconf finds
the read-only mounted `~/.config/dconf/user`. The public Flatpak hides the
row. dev.sh has no dconf module, so the row is hidden there unless mocked.

## Safety rules

1. Develop and QA against a real mouse READ-ONLY: `MOUSE_READONLY=1`. Every
   write path is tested in mock mode only.
2. Never send any command outside `protocol::Cmd`. No class 05 writes ever
   (creating, deleting or switching profiles is unverified).
3. Never write to a model that is not in `models::TESTED`; adding a model
   means checking every read and write on that model first.
4. Never change the real `org.gnome.desktop.peripherals.mouse` settings in
   QA. Mock mode uses GIO's memory backend.
5. QA windows go on a private Xvfb display, not the desktop.

Checked by hand on a real Basilisk V2: changing a speed with five saved;
removing one (the mouse took four stages: 1200 1600 2400 9500); report rate
500 and back to 1000. Still unverified on real hardware: fewer than four
stages, Restore factory speeds, more than one profile. The readback check
("The mouse did not accept that.") covers a mouse that ignores a change.

## QA ("it compiles" is not "it works")

1. test, clippy `-D warnings`, `fmt --check` clean before any commit. CI runs
   the same in a Fedora container plus desktop-file, AppStream and udev rule
   checks and a Flatpak bundle build (`.github/workflows/ci.yml`).
2. Headless: `scripts/qa.sh` starts `Xvfb`, runs the app with
   `GDK_BACKEND=x11 GSK_RENDERER=gl MOUSE_MOCK=1` per scenario (light and
   dark via `ADW_DEBUG_COLOR_SCHEME`), clicks with `xdotool`, screenshots
   with `import -window <id>` and diffs the mock log against what it expects.
   LOOK at every PNG. `--installed` runs the installed Flatpak (still mock).
   Use `gl`, not `cairo`: under Xvfb the cairo renderer leaves stale pixels
   when content moves. The last block takes the README screenshots; copy
   `screenshot-*.png` to `data/screenshots/` by hand.
3. One real, read-only run (`MOUSE_READONLY=1`) of the installed Flatpak.

## Testing

Small before every commit, medium before merging, heavy before a release.

| command | what runs | needs | measured (Dec 24, 2026) |
| --- | --- | --- | --- |
| `scripts/test.sh small` | `cargo test`: 57 tests (29 unit, 24 mock mouse, 4 sysfs) | flatpak | 0.6 s once built |
| `scripts/test.sh medium` | fmt --check, clippy `-D warnings`, desktop file / AppStream / udev rule checks, `scripts/qa.sh` (46 checks, mock mouse, private Xvfb) | + Xvfb, xdotool, ImageMagick | about 3 min (QA 167 s, cold clippy 17 s) |
| `scripts/test.sh heavy` | `scripts/qa.sh --installed` (the same 46 checks on the installed Flatpak), then prints the by-hand real-mouse read-only run | + the app installed (`scripts/install.sh`), a person and a mouse for the last step | 168 s + the look by hand |
| `scripts/test.sh all` | small, medium, heavy; stops at the first failure | | |

No tier writes to a real mouse or the real desktop settings. A clean debug
build takes about 23 s, a rebuild after an edit under 1 s, a release build
about 29 s. The tests never sleep: the wait before rereading a busy reply is
the transport's (`Transport::busy_wait`, 30 ms on hidraw, zero on the fake).

`scripts/perf.sh` (about 45 s after the release build; mock mouse, private
Xvfb) writes `docs/perf/latest.*`; `docs/perf/baseline.*` is the committed
reference. Launch to window is about 270 ms. On a real mouse the first read
is 7 reports at a fixed 80 ms each (`hidraw.rs`), 560 ms; shortening that
wait needs checking on real hardware, reads and writes.

## Design notes

- Follows the system light/dark setting (`.dark` on the window from
  AdwStyleManager). Every text colour is 4.5:1 or better in both.
- DPI slider: position p in 0..=1 on a curve, dpi = 100 * 200^p rounded to
  50 (100 to 20000; about 800 at 39 %, 3200 at 65 %, 9000 at 85 %). The knob
  snaps to the exact position of the rounded DPI. Arrow keys, Page keys and
  the wheel step along the curve by at least 50 DPI (`step_dpi`), because a
  small position step rounds back to the same value near 100. GtkScale's
  `round_digits` is off (-1) or the top end would move ~1000 DPI per notch.
- Saved speeds are the mouse's DPI stages, 1 to 5 (`stages.rs`). Writes are
  set levels (count = number of chips, sorted low to high) then set DPI. A
  chip click switches; the x removes (the lit one: its neighbour below, else
  above, becomes active; hidden with one left); "+ Save another speed" adds
  double the current DPI (max 20000), or half if that exists, or the nearest
  free value on the curve, and makes it active (hidden at 5). The slider
  edits the lit chip but never onto another chip's value ("That speed is
  already saved."); with no chip lit (DPI changed elsewhere) it sends set
  DPI only and "Not saved in the mouse yet" offers Save (at 5 it replaces
  the closest). Stages read from the mouse outside 100..=20000 are never
  written back. If the readback differs from what was sent the UI says "The
  mouse did not accept that." and shows what the mouse has.
- The slider writes 300 ms after the last change. Clicking the big DPI
  figure turns it into a number field: Enter or focus-out applies, Esc
  cancels. After every write the worker reads the mouse back and the UI
  shows that. A pending slider write is dropped (not sent) when the mouse
  goes away.
- Polls the current DPI every 2 s (full read only when it changed), so the
  DPI buttons on the mouse show up. A chip is lit when its DPI is the current
  DPI.
- Errors: I/O errors or a vanished node mean "No supported mouse found."; a
  refused, busy (after 5 rereads) or garbled read means "Could not read the
  mouse", keeps the device and retries (the node is reopened after 3 in a
  row). Permission denied shows the udev command for that model with a Copy
  button. If the worker thread dies: "Lost contact with the mouse. Reopen the
  app." and nothing is shown as done. Changes are shown only after they were
  handed to the worker.
- Untested model or unknown active profile: a notice at the top, every
  write control insensitive. An untested model gets "Copy report" (every
  read once, raw hex, no writes) for an issue. With several Razer mice the
  window names the node it uses.
- Window: resizable, default 520 wide, minimum 400x300. The column fills the
  width up to 640 px (`adw::Clamp`) and scrolls when the window is shorter
  than the content. The size and whether More is open are remembered in
  `<data dir>/razer-mouse-settings/window-size` ("w h 0|1"; mock runs only when
  `MOUSE_STATE_DIR` is set). The window grows to fit when the full view
  replaces a short card or More opens, and shrinks back when More closes
  (unless resized in between). Ctrl+W / Ctrl+Q close it.
- Title buttons follow the desktop's `button-layout`; the app sets none.
- More (collapsed by default): report rate, profile (one read-only line,
  "N of M" with its colour; no class 05 writes) and factory speeds (Restore,
  with a confirm).
