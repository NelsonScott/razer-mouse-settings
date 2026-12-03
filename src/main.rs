//! Razer Mouse Settings: saved speeds (DPI stages), report rate and pointer
//! speed for Razer mice. Only tested models are written to.
//!
//! `MOUSE_MOCK=1` runs against an in-process fake mouse and in-memory
//! settings; `MOUSE_READONLY=1` refuses every write. See CLAUDE.md for the
//! mock knobs.

mod ui;

use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use razer_mouse_settings::device::Connector;
use razer_mouse_settings::hidraw::HidrawConnector;
use razer_mouse_settings::mock::{FakeMouse, FakeState};
use razer_mouse_settings::worker;

fn flag(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| !v.is_empty() && v != "0")
}

fn ms(name: &str) -> Option<Duration> {
    std::env::var(name)
        .ok()?
        .parse::<u64>()
        .ok()
        .map(Duration::from_millis)
}

fn after(delay: Option<Duration>, f: impl FnOnce() + Send + 'static) {
    if let Some(d) = delay {
        thread::spawn(move || {
            thread::sleep(d);
            f();
        });
    }
}

fn num<T: std::str::FromStr>(name: &str) -> Option<T> {
    std::env::var(name).ok()?.trim().parse().ok()
}

/// `MOUSE_MOCK_LEVELS=1600,3200` (the saved speeds), `MOUSE_MOCK_ACTIVE=1`
/// (1-based; default the last), `MOUSE_MOCK_DPI=1750` (default the active
/// one's), `MOUSE_MOCK_PROFILES=2` (profiles 1..=n exist).
fn mock_profile(st: &mut FakeState) {
    let levels: Option<Vec<u16>> = std::env::var("MOUSE_MOCK_LEVELS")
        .ok()
        .map(|v| v.split(',').filter_map(|t| t.trim().parse().ok()).collect());
    let Some(pr) = st.profiles[0].as_mut() else {
        return;
    };
    if let Some(l) = levels.filter(|l| (1..=5).contains(&l.len())) {
        pr.levels = l;
    }
    let n = pr.levels.len() as u8;
    pr.active = num("MOUSE_MOCK_ACTIVE").unwrap_or(n).clamp(1, n);
    pr.dpi = num("MOUSE_MOCK_DPI").unwrap_or(pr.levels[usize::from(pr.active) - 1]);
    let first = pr.clone();
    let count = num::<usize>("MOUSE_MOCK_PROFILES").unwrap_or(1).min(5);
    for slot in st.profiles.iter_mut().take(count).skip(1) {
        *slot = Some(first.clone());
    }
}

fn mock_mouse(log: Option<PathBuf>) -> FakeMouse {
    let plug_after = ms("MOUSE_MOCK_PLUG_AFTER_MS");
    let product_id = std::env::var("MOUSE_MOCK_PRODUCT")
        .ok()
        .and_then(|v| u16::from_str_radix(v.trim().trim_start_matches("0x"), 16).ok());
    let defaults = FakeState::default();
    let mut state = FakeState {
        refuse_reads: num("MOUSE_MOCK_FAIL_READS"),
        busy: num("MOUSE_MOCK_BUSY").unwrap_or(0),
        no_active_profile: flag("MOUSE_MOCK_NO_PROFILE"),
        product_id: product_id.unwrap_or(defaults.product_id),
        hid_name: std::env::var("MOUSE_MOCK_NAME").unwrap_or_else(|_| {
            if product_id.is_some() {
                String::new()
            } else {
                defaults.hid_name.clone()
            }
        }),
        count: num("MOUSE_MOCK_COUNT").unwrap_or(1),
        unplugged: flag("MOUSE_MOCK_UNPLUGGED") || plug_after.is_some(),
        no_access: flag("MOUSE_MOCK_NO_ACCESS"),
        refuse_writes: std::env::var("MOUSE_MOCK_REFUSE")
            .ok()
            .and_then(|v| v.parse().ok()),
        fixed_count: flag("MOUSE_MOCK_FIXED_COUNT"),
        log_file: log,
        ..defaults
    };
    mock_profile(&mut state);
    let fake = FakeMouse::new(state);
    let f = fake.clone();
    after(plug_after, move || f.state().unplugged = false);
    let f = fake.clone();
    after(ms("MOUSE_MOCK_UNPLUG_AFTER_MS"), move || {
        f.state().unplugged = true
    });
    let f = fake.clone();
    after(ms("MOUSE_MOCK_PRESS_AFTER_MS"), move || {
        f.press_dpi_button()
    });
    let f = fake.clone();
    after(ms("MOUSE_MOCK_PANIC_AFTER_MS"), move || {
        f.state().panic = true
    });
    fake
}

/// Only in the local host-settings Flatpak build (`scripts/install.sh
/// --host-settings` sets `MOUSE_HOST_SETTINGS=1`): dconf reads the user
/// database from `g_get_user_config_dir()/dconf/user`, which is the app's
/// private config dir. That build mounts the host's `~/.config/dconf`
/// read-only (writes go over D-Bus to the host's dconf service), so point
/// GLib at the host config dir before it caches the value. Nothing else
/// under ~/.config is visible.
fn use_host_dconf_db() {
    let in_flatpak = std::env::var_os("FLATPAK_ID").is_some();
    let dconf = std::env::var("GSETTINGS_BACKEND").is_ok_and(|b| b == "dconf");
    if in_flatpak && dconf && flag("MOUSE_HOST_SETTINGS") {
        if let Some(home) = std::env::var_os("HOME") {
            std::env::set_var("XDG_CONFIG_HOME", PathBuf::from(home).join(".config"));
        }
    }
}

/// Where the window size is remembered: `MOUSE_STATE_DIR` if set, else the
/// app's data dir. Mock runs (QA) only remember when `MOUSE_STATE_DIR` is set,
/// so screenshots always start from the default size.
fn state_dir(mock: bool) -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("MOUSE_STATE_DIR").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(d));
    }
    (!mock).then(|| gtk::glib::user_data_dir().join("razer-mouse-settings"))
}

fn main() -> gtk::glib::ExitCode {
    // Before any thread exists and before GLib reads the variable.
    use_host_dconf_db();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let mock = flag("MOUSE_MOCK");
    let read_only = flag("MOUSE_READONLY");
    let mock_log = std::env::var_os("MOUSE_MOCK_LOG").map(PathBuf::from);
    let (connector, settle): (Box<dyn Connector>, Duration) = if mock {
        log::info!("mock mode: fake mouse, in-memory settings");
        (
            Box::new(mock_mouse(mock_log.clone())),
            Duration::from_millis(20),
        )
    } else {
        (
            Box::new(HidrawConnector::default()),
            Duration::from_millis(100),
        )
    };
    if read_only {
        log::info!("read-only mode: no writes to the mouse or to settings");
    }
    let handle = worker::spawn(connector, read_only, settle);
    ui::run(ui::Options {
        handle,
        read_only,
        mock,
        mock_log,
        poll: ms("MOUSE_POLL_MS").unwrap_or(Duration::from_secs(2)),
        state_dir: state_dir(mock),
    })
}
