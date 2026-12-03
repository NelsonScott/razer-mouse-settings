//! The window. Everything the mouse says arrives as a worker `Event`; every
//! user action becomes a worker `Request`. Slider writes are debounced here.

use std::cell::{Cell, RefCell};
use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gio, glib};

use razer_mouse_settings::device::{DeviceInfo, MouseState};
use razer_mouse_settings::dpi_scale::{dpi_from_pos, pos_from_dpi, step_dpi};
use razer_mouse_settings::models;
use razer_mouse_settings::protocol::{Rate, DPI_MAX, DPI_MIN, MAX_LEVELS};
use razer_mouse_settings::stages::{self, Change, Skip};
use razer_mouse_settings::window_state::{self, Saved, DEFAULT_WIDTH, MIN_HEIGHT, MIN_WIDTH};
use razer_mouse_settings::worker::{self, Event, Handle, Request};

pub const CSS: &str = include_str!("style.css");
pub const APP_ID: &str = "xyz.scottnelson.RazerMouseSettings";
pub const APP_NAME: &str = "Razer Mouse Settings";
const POINTER_SCHEMA: &str = "org.gnome.desktop.peripherals.mouse";

/// Arrow key / wheel step and page step along the DPI slider's curve (0..=1).
const SLIDER_STEP: f64 = 0.02;
const SLIDER_PAGE: f64 = 0.1;
const SLIDER_DEBOUNCE: Duration = Duration::from_millis(300);
/// The content column fills the window up to this width, then is centred.
const COLUMN_MAX: i32 = 640;
const DPI_RANGE: &str = "DPI goes from 100 to 20000.";
const PRESENT_FALLBACK: Duration = Duration::from_millis(1500);
const PROFILE_COLOURS: [&str; 5] = ["white", "red", "green", "blue", "cyan"];
const COPIED_FOR: Duration = Duration::from_secs(2);
pub const LOST: &str = "Lost contact with the mouse. Reopen the app.";
pub const NONE_FOUND: &str = "No supported mouse found.";

pub struct Options {
    pub handle: Handle,
    pub read_only: bool,
    pub mock: bool,
    pub mock_log: Option<PathBuf>,
    pub poll: Duration,
    /// Where the window size is remembered; None = not remembered.
    pub state_dir: Option<PathBuf>,
}

/// One saved speed: the DPI (click to switch to it) and a small x.
struct Chip {
    root: gtk::Box,
    main: gtk::Button,
    label: gtk::Label,
    remove: gtk::Button,
}

struct Widgets {
    window: adw::ApplicationWindow,
    toolbar: adw::ToolbarView,
    dot: gtk::Box,
    name: gtk::Label,
    /// "/dev/hidraw2, 1 of 2 Razer mice" when there are several.
    which: gtk::Label,
    status_card: gtk::Box,
    status_title: gtk::Label,
    status_body: gtk::Label,
    /// The udev command (no access) and its Copy button.
    cmd_row: gtk::Box,
    cmd: gtk::Label,
    cmd_copy: gtk::Button,
    /// Not tested yet / profile unknown: what is shown is read-only.
    notice: gtk::Box,
    notice_title: gtk::Label,
    notice_body: gtk::Label,
    report: gtk::Button,
    /// Everything that writes to the mouse, made insensitive when the
    /// mouse may not be written to.
    writers: Vec<gtk::Widget>,
    main: gtk::Box,
    /// The big DPI figure, or the number field in its place.
    dpi_stack: gtk::Stack,
    dpi_big: gtk::Label,
    entry: gtk::Entry,
    scale: gtk::Scale,
    chips: Vec<Chip>,
    add: gtk::Button,
    help: gtk::Label,
    unsaved: gtk::Box,
    save: gtk::Button,
    error: gtk::Label,
    ptr_scale: gtk::Scale,
    ptr_sub: gtk::Label,
    more_btn: gtk::Button,
    more_icon: gtk::Image,
    more_box: gtk::Box,
    rates: Vec<(Rate, gtk::Button)>,
    profile_dot: gtk::Box,
    profile_count: gtk::Label,
    profile_sub: gtk::Label,
}

struct App {
    w: Widgets,
    tx: mpsc::Sender<Request>,
    state: RefCell<Option<MouseState>>,
    /// Requests sent and not yet answered.
    outstanding: Cell<u32>,
    slider_timer: RefCell<Option<(glib::SourceId, Request)>>,
    /// The big figure is the number field right now.
    editing: Cell<bool>,
    /// The DPI the slider shows (its position is on a curve).
    slider_dpi: Cell<u16>,
    read_only: bool,
    pointer: Option<gio::Settings>,
    presented: Cell<bool>,
    more_open: Cell<bool>,
    /// The window heights before and after opening More grew it.
    more_grew: Cell<Option<(i32, i32)>>,
    /// The worker is gone (it stopped answering): nothing more happens.
    lost: Cell<bool>,
}

pub fn run(opts: Options) -> glib::ExitCode {
    let flags = if opts.mock {
        gio::ApplicationFlags::NON_UNIQUE
    } else {
        gio::ApplicationFlags::empty()
    };
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(flags)
        .build();
    app.connect_startup(|_| {
        let provider = gtk::CssProvider::new();
        provider.load_from_string(CSS);
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
    });
    let opts = RefCell::new(Some(opts));
    app.connect_activate(move |app| {
        if let Some(w) = app.active_window() {
            w.present();
            return;
        }
        if let Some(o) = opts.borrow_mut().take() {
            build(app, o);
        }
    });
    app.run_with_args::<String>(&[])
}

fn label(text: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.set_xalign(0.0);
    for c in classes {
        l.add_css_class(c);
    }
    l
}

/// A label that wraps to whatever width its parent gives it, instead of
/// asking for the width of its whole text.
fn wrapping(text: &str, classes: &[&str]) -> gtk::Label {
    let l = label(text, classes);
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    l.set_max_width_chars(1);
    l.set_hexpand(true);
    l
}

fn vbox(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, spacing)
}
fn hbox(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, spacing)
}
fn sep() -> gtk::Separator {
    let s = gtk::Separator::new(gtk::Orientation::Horizontal);
    s.add_css_class("sep");
    s
}
fn button(text: &str, classes: &[&str]) -> gtk::Button {
    let b = gtk::Button::with_label(text);
    for c in classes {
        b.add_css_class(c);
    }
    b
}

/// A row in More: title and subtitle on the left, `end` on the right.
fn item(title: &str, sub: &gtk::Label, end: &impl IsA<gtk::Widget>) -> gtk::Box {
    let row = hbox(12);
    let t = vbox(2);
    t.set_hexpand(true);
    t.set_valign(gtk::Align::Center);
    t.append(&label(title, &["item"]));
    t.append(sub);
    row.append(&t);
    row.append(end);
    row
}

fn snap(v: f64, step: f64) -> f64 {
    (v / step).round() * step
}

/// "1 of 1" and its subtitle for the Profile row in More.
fn profile_text(s: &MouseState) -> (String, String) {
    let count = s.profiles.len().max(1);
    let at = s.profiles.iter().position(|&p| p == s.profile).unwrap_or(0) + 1;
    let colour = PROFILE_COLOURS
        .get(usize::from(s.profile).saturating_sub(1))
        .copied()
        .unwrap_or("white");
    let sub = if count <= 1 {
        format!("The mouse has one profile, {colour}")
    } else {
        "Switch with the profile button under the mouse".to_string()
    };
    (format!("{at} of {count}"), sub)
}

fn env_flag(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| !v.is_empty() && v != "0")
}

/// The GNOME pointer speed, or None when the row is hidden: not on GNOME,
/// or the settings would not reach the desktop's (inside a Flatpak only the
/// local host-settings build, `MOUSE_HOST_SETTINGS=1`, reaches them). Mock
/// mode uses memory settings but still follows the GNOME check.
fn pointer_settings(mock: bool, log: Option<PathBuf>) -> Option<gio::Settings> {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    if !desktop.split(':').any(|d| d.eq_ignore_ascii_case("GNOME")) {
        log::info!("pointer speed hidden: the desktop is {desktop:?}, not GNOME");
        return None;
    }
    if !mock && std::env::var_os("FLATPAK_ID").is_some() && !env_flag("MOUSE_HOST_SETTINGS") {
        log::info!("pointer speed hidden: this Flatpak build cannot reach the desktop's settings");
        return None;
    }
    let schema = gio::SettingsSchemaSource::default()?.lookup(POINTER_SCHEMA, true)?;
    if mock {
        let backend = gio::memory_settings_backend_new();
        let s = gio::Settings::new_full(&schema, Some(&backend), None);
        let _ = s.set_double("speed", -0.35);
        let _ = s.set_string("accel-profile", "flat");
        s.connect_changed(None, move |s, key| {
            if let Some(path) = &log {
                if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
                    let ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis())
                        .unwrap_or(0);
                    let _ = writeln!(f, "{ms} gsettings {key} = {}", s.value(key));
                }
            }
        });
        return Some(s);
    }
    // Only the real dconf backend reaches the desktop's setting. Inside a
    // Flatpak without the dconf module GIO falls back to a private keyfile,
    // which would look like it works and change nothing.
    let backend = gio::SettingsBackend::default();
    let kind = backend.type_().name();
    if kind != "DConfSettingsBackend" {
        log::warn!("pointer speed unavailable: settings backend is {kind}");
        return None;
    }
    Some(gio::Settings::new_full(&schema, Some(&backend), None))
}

fn build(gapp: &adw::Application, opts: Options) {
    let saved = opts.state_dir.as_deref().and_then(window_state::load);
    // -1: fit the content.
    let (width, height) = saved.map_or((DEFAULT_WIDTH, -1), |s| (s.width, s.height));
    let window = adw::ApplicationWindow::builder()
        .application(gapp)
        .title(APP_NAME)
        .icon_name(APP_ID)
        .resizable(true)
        .default_width(width)
        .default_height(height)
        .width_request(MIN_WIDTH)
        .height_request(MIN_HEIGHT)
        .build();
    window.add_css_class("mouse");
    let keys = gtk::ShortcutController::new();
    keys.set_scope(gtk::ShortcutScope::Global);
    for accel in ["<Control>w", "<Control>q"] {
        keys.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string(accel),
            Some(gtk::NamedAction::new("window.close")),
        ));
    }
    window.add_controller(keys);
    let style = adw::StyleManager::default();
    let apply_dark = {
        let window = window.clone();
        move |dark: bool| {
            if dark {
                window.add_css_class("dark");
            } else {
                window.remove_css_class("dark");
            }
        }
    };
    apply_dark(style.is_dark());
    style.connect_dark_notify(move |sm| apply_dark(sm.is_dark()));

    let header = adw::HeaderBar::new();
    header.add_css_class("flat");
    header.set_title_widget(Some(&label(APP_NAME, &["title"])));

    let content = vbox(18);
    content.set_margin_top(6);
    content.set_margin_start(28);
    content.set_margin_end(28);
    content.set_margin_bottom(24);
    content.set_valign(gtk::Align::Start);

    // Device: status dot and name.
    let device = hbox(9);
    let dot = hbox(0);
    dot.add_css_class("dot");
    dot.set_valign(gtk::Align::Center);
    let name = label("Razer mouse", &["name"]);
    name.set_ellipsize(gtk::pango::EllipsizeMode::End);
    name.set_hexpand(true);
    device.append(&dot);
    device.append(&name);
    if opts.read_only {
        device.append(&label("Read-only mode: nothing is sent", &["sub"]));
    }
    content.append(&device);
    let which = label("", &["sub"]);
    which.set_margin_top(-14);
    which.set_margin_start(18);
    which.set_visible(false);
    content.append(&which);

    // Not plugged in / no access.
    let status_card = vbox(7);
    status_card.add_css_class("status-card");
    let status_title = wrapping("", &["title"]);
    let status_body = wrapping("", &["body"]);
    for l in [&status_title, &status_body] {
        l.set_xalign(0.5);
        l.set_justify(gtk::Justification::Center);
    }
    status_card.append(&status_title);
    status_card.append(&status_body);
    let cmd_row = vbox(10);
    cmd_row.set_margin_top(8);
    let cmd = wrapping("", &["cmd"]);
    cmd.set_selectable(true);
    let cmd_copy = button("Copy command", &["pill"]);
    cmd_copy.set_halign(gtk::Align::Center);
    cmd_row.append(&cmd);
    cmd_row.append(&cmd_copy);
    cmd_row.set_visible(false);
    status_card.append(&cmd_row);
    status_card.set_visible(false);
    content.append(&status_card);

    let main = vbox(18);
    main.set_visible(false);
    content.append(&main);

    // Not tested yet / profile unknown.
    let notice = vbox(6);
    notice.add_css_class("notice");
    let notice_title = wrapping("", &["item"]);
    let notice_body = wrapping("", &["sub"]);
    let report = button("Copy report", &["pill"]);
    report.set_halign(gtk::Align::Start);
    report.set_margin_top(4);
    report.set_tooltip_text(Some(
        "Copies what the mouse answered, for an issue asking to support it",
    ));
    notice.append(&notice_title);
    notice.append(&notice_body);
    notice.append(&report);
    notice.set_visible(false);
    main.append(&notice);

    // Speed: the big figure (click it to type) and one slider.
    let speed = vbox(12);
    let top = hbox(6);
    let title = label("Speed", &["section"]);
    title.set_hexpand(true);
    title.set_valign(gtk::Align::BaselineFill);
    let dpi_big = label("", &["big"]);
    let dpi_btn = gtk::Button::builder()
        .child(&dpi_big)
        .valign(gtk::Align::BaselineFill)
        .css_classes(["big-btn"])
        .tooltip_text("Type an exact DPI")
        .build();
    dpi_btn.update_property(&[gtk::accessible::Property::Label("DPI, click to type it")]);
    let entry = gtk::Entry::new();
    entry.add_css_class("big-entry");
    entry.set_width_chars(5);
    entry.set_max_width_chars(5);
    entry.set_max_length(5);
    gtk::prelude::EditableExt::set_alignment(&entry, 1.0);
    entry.set_input_purpose(gtk::InputPurpose::Digits);
    entry.update_property(&[gtk::accessible::Property::Label("DPI, 100 to 20000")]);
    let dpi_stack = gtk::Stack::builder()
        .hhomogeneous(false)
        .vhomogeneous(true)
        .valign(gtk::Align::BaselineFill)
        .build();
    dpi_stack.add_named(&dpi_btn, Some("show"));
    dpi_stack.add_named(&entry, Some("edit"));
    dpi_stack.set_visible_child_name("show");
    let unit = label("DPI", &["sub"]);
    unit.set_valign(gtk::Align::BaselineFill);
    top.append(&title);
    top.append(&dpi_stack);
    top.append(&unit);
    speed.append(&top);

    let slider_row = hbox(12);
    // Position 0..=1 on a curve, 100 to 20000 DPI (see dpi_scale.rs).
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, SLIDER_STEP);
    scale.set_draw_value(false);
    // with_range rounds user changes to the step's 2 digits, which would be
    // about 1000 DPI per notch at the top end.
    scale.set_round_digits(-1);
    scale.set_hexpand(true);
    scale.update_property(&[gtk::accessible::Property::Label(
        "Mouse speed, 100 to 20,000 DPI",
    )]);
    slider_row.append(&label("Slow", &["sub"]));
    slider_row.append(&scale);
    slider_row.append(&label("Fast", &["sub"]));
    speed.append(&slider_row);
    main.append(&speed);

    // Saved speeds: one chip per stage in the mouse.
    let saved_box = vbox(10);
    let chip_row = adw::WrapBox::builder()
        .child_spacing(8)
        .child_spacing_unit(adw::LengthUnit::Px)
        .line_spacing(8)
        .line_spacing_unit(adw::LengthUnit::Px)
        .build();
    let mut chips = Vec::new();
    for _ in 0..MAX_LEVELS {
        let root = hbox(0);
        root.add_css_class("saved-chip");
        root.set_valign(gtk::Align::Center);
        let chip_label = label("", &[]);
        let main_btn = gtk::Button::builder()
            .child(&chip_label)
            .css_classes(["chip-main"])
            .build();
        let remove = button("×", &["chip-x"]);
        remove.set_tooltip_text(Some("Remove this saved speed"));
        root.append(&main_btn);
        root.append(&remove);
        chip_row.append(&root);
        chips.push(Chip {
            root,
            main: main_btn,
            label: chip_label,
            remove,
        });
    }
    let add = button("+ Save another speed", &["add"]);
    add.set_valign(gtk::Align::Center);
    chip_row.append(&add);
    saved_box.append(&chip_row);
    let help = wrapping("", &["help"]);
    saved_box.append(&help);
    let unsaved = hbox(12);
    let unsaved_text = wrapping("Not saved in the mouse yet", &["help"]);
    let save = button("Save", &["pill"]);
    save.set_valign(gtk::Align::Center);
    unsaved.append(&unsaved_text);
    unsaved.append(&save);
    unsaved.set_visible(false);
    saved_box.append(&unsaved);
    let error = wrapping("", &["err"]);
    error.set_visible(false);
    saved_box.append(&error);
    main.append(&saved_box);
    main.append(&sep());

    // Pointer speed (the GNOME setting; hidden where it cannot be reached).
    let pointer = vbox(10);
    let pth = hbox(0);
    let ptt = label("Pointer speed", &["section"]);
    ptt.set_hexpand(true);
    let ptr_sub = label("", &["sub"]);
    pth.append(&ptt);
    pth.append(&ptr_sub);
    pointer.append(&pth);
    let prow = hbox(12);
    let ptr_scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, -1.0, 1.0, 0.05);
    ptr_scale.set_draw_value(false);
    ptr_scale.set_hexpand(true);
    ptr_scale.update_property(&[gtk::accessible::Property::Label("Pointer speed")]);
    prow.append(&label("Slow", &["sub"]));
    prow.append(&ptr_scale);
    prow.append(&label("Fast", &["sub"]));
    pointer.append(&prow);
    main.append(&pointer);
    let pointer_sep = sep();
    main.append(&pointer_sep);

    // More, collapsed by default.
    let more_inner = hbox(0);
    let more_title = label("More", &["more-title"]);
    more_title.set_hexpand(true);
    let more_icon = gtk::Image::from_icon_name("pan-down-symbolic");
    more_inner.append(&more_title);
    more_inner.append(&more_icon);
    let more_btn = gtk::Button::builder()
        .child(&more_inner)
        .css_classes(["more"])
        .build();
    main.append(&more_btn);
    let more_box = vbox(16);
    more_box.set_visible(false);

    let seg = hbox(0);
    seg.add_css_class("segmented");
    seg.set_valign(gtk::Align::Center);
    let mut rates = Vec::new();
    for r in Rate::ALL {
        let b = button(&r.hz().to_string(), &["seg"]);
        seg.append(&b);
        rates.push((r, b));
    }
    more_box.append(&item(
        "Report rate",
        &wrapping("How often the mouse reports its position", &["sub"]),
        &seg,
    ));

    let pend = hbox(8);
    pend.set_valign(gtk::Align::Center);
    let profile_dot = hbox(0);
    profile_dot.add_css_class("pdot");
    profile_dot.set_valign(gtk::Align::Center);
    let profile_count = label("", &["count"]);
    pend.append(&profile_dot);
    pend.append(&profile_count);
    let profile_sub = wrapping("", &["sub"]);
    more_box.append(&item("Profile", &profile_sub, &pend));

    let restore = button("Restore", &["pill"]);
    restore.set_valign(gtk::Align::Center);
    more_box.append(&item(
        "Factory speeds",
        &wrapping("Back to the five speeds the mouse shipped with", &["sub"]),
        &restore,
    ));
    main.append(&more_box);

    // Fills the width up to COLUMN_MAX, centred beyond; scrolls when the
    // window is shorter than the content, empty space below when taller.
    let clamp = adw::Clamp::builder()
        .maximum_size(COLUMN_MAX)
        .tightening_threshold(COLUMN_MAX)
        .child(&content)
        .build();
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .child(&clamp)
        .build();
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&scroller));
    window.set_content(Some(&toolbar));

    let pointer_settings = pointer_settings(opts.mock, opts.mock_log.clone());
    pointer.set_visible(pointer_settings.is_some());
    pointer_sep.set_visible(pointer_settings.is_some());
    let writers: Vec<gtk::Widget> = vec![
        dpi_btn.clone().upcast(),
        scale.clone().upcast(),
        chip_row.clone().upcast(),
        unsaved.clone().upcast(),
        seg.clone().upcast(),
        restore.clone().upcast(),
    ];
    let app = Rc::new(App {
        w: Widgets {
            window: window.clone(),
            toolbar: toolbar.clone(),
            dot,
            name,
            which,
            status_card,
            status_title,
            status_body,
            cmd_row,
            cmd,
            cmd_copy,
            notice,
            notice_title,
            notice_body,
            report,
            writers,
            main,
            dpi_stack,
            dpi_big,
            entry,
            scale,
            chips,
            add,
            help,
            unsaved,
            save,
            error,
            ptr_scale,
            ptr_sub,
            more_btn,
            more_icon,
            more_box,
            rates,
            profile_dot,
            profile_count,
            profile_sub,
        },
        tx: opts.handle.tx.clone(),
        state: RefCell::new(None),
        outstanding: Cell::new(0),
        slider_timer: RefCell::new(None),
        editing: Cell::new(false),
        slider_dpi: Cell::new(DPI_MIN),
        read_only: opts.read_only,
        pointer: pointer_settings,
        presented: Cell::new(false),
        more_open: Cell::new(false),
        more_grew: Cell::new(None),
        lost: Cell::new(false),
    });
    app.set_more(saved.is_some_and(|s| s.more), false);

    if let Some(dir) = opts.state_dir.clone() {
        // default-width/height follow the user's resizing (not maximizing).
        let a = Rc::downgrade(&app);
        window.connect_close_request(move |w| {
            let (width, height) = w.default_size();
            let more = a.upgrade().is_some_and(|a| a.more_open.get());
            let s = Saved {
                width,
                height,
                more,
            };
            if let Err(e) = window_state::save(&dir, s) {
                log::warn!("could not save the window size: {e}");
            }
            glib::Propagation::Proceed
        });
    }

    wire(&app, &dpi_btn, &restore);
    wire_pointer(&app);

    // Events from the mouse.
    let rx = opts.handle.rx.clone();
    let a = app.clone();
    glib::spawn_future_local(async move {
        while let Ok(ev) = rx.recv().await {
            a.on_event(ev);
        }
        // The worker thread ended (it never does on its own).
        a.lose_contact();
    });
    app.send(Request::Refresh);

    // Poll every 2 s: the DPI buttons on the mouse, and plug / unplug.
    let a = Rc::downgrade(&app);
    glib::timeout_add_local(opts.poll, move || {
        let Some(a) = a.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if a.lost.get() {
            return glib::ControlFlow::Break;
        }
        if a.outstanding.get() == 0 && a.slider_timer.borrow().is_none() {
            a.send(Request::Poll);
        }
        glib::ControlFlow::Continue
    });

    // Show the window once the first answer is in (no size jump), or soon anyway.
    let a = Rc::downgrade(&app);
    glib::timeout_add_local_once(PRESENT_FALLBACK, move || {
        if let Some(a) = a.upgrade() {
            a.present();
        }
    });
}

/// Connects `f` to a button's click with a weak reference to the app.
fn on_click(app: &Rc<App>, b: &gtk::Button, f: impl Fn(&Rc<App>) + 'static) {
    let a = Rc::downgrade(app);
    b.connect_clicked(move |_| {
        if let Some(a) = a.upgrade() {
            f(&a);
        }
    });
}

fn wire(app: &Rc<App>, dpi_btn: &gtk::Button, restore: &gtk::Button) {
    for (i, chip) in app.w.chips.iter().enumerate() {
        let n = (i + 1) as u8;
        on_click(app, &chip.main, move |a| a.select(n));
        on_click(app, &chip.remove, move |a| a.change(Change::Remove(n)));
    }
    on_click(app, &app.w.add, |a| a.change(Change::Add));
    on_click(app, &app.w.save, |a| a.change(Change::SaveCurrent));
    on_click(app, &app.w.more_btn, |a| {
        a.set_more(!a.more_open.get(), true)
    });
    on_click(app, restore, |a| a.confirm_factory());
    on_click(app, &app.w.report, |a| {
        a.w.report.set_sensitive(false);
        a.send(Request::Report);
    });
    on_click(app, &app.w.cmd_copy, |a| {
        a.copy(&a.w.cmd.text(), &a.w.cmd_copy, "Copy command")
    });
    for (r, b) in &app.w.rates {
        let r = *r;
        on_click(app, b, move |a| a.set_rate(r));
    }

    let a = Rc::downgrade(app);
    app.w.scale.connect_change_value(move |_, scroll, v| {
        use gtk::ScrollType as S;
        let Some(a) = a.upgrade() else {
            return glib::Propagation::Stop;
        };
        let cur = a.slider_dpi.get();
        // Keys step along the curve from the current value, by at least 50
        // DPI, so the low end never rounds back to where it was.
        let dpi = match scroll {
            S::StepForward | S::StepRight | S::StepUp => step_dpi(cur, SLIDER_STEP),
            S::StepBackward | S::StepLeft | S::StepDown => step_dpi(cur, -SLIDER_STEP),
            S::PageForward | S::PageRight | S::PageUp => step_dpi(cur, SLIDER_PAGE),
            S::PageBackward | S::PageLeft | S::PageDown => step_dpi(cur, -SLIDER_PAGE),
            S::Start => DPI_MIN,
            S::End => DPI_MAX,
            _ => dpi_from_pos(v),
        };
        a.set_slider(dpi);
        if dpi != cur {
            a.edit_dpi(dpi, SLIDER_DEBOUNCE);
        }
        glib::Propagation::Stop
    });
    // The wheel: GtkRange would move by a tiny position delta, which rounds
    // back to the same DPI near 100. Step like the arrow keys instead.
    let wheel = gtk::EventControllerScroll::new(
        gtk::EventControllerScrollFlags::VERTICAL | gtk::EventControllerScrollFlags::DISCRETE,
    );
    wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
    let a = Rc::downgrade(app);
    wheel.connect_scroll(move |_, _, dy| {
        let Some(a) = a.upgrade() else {
            return glib::Propagation::Stop;
        };
        if dy == 0.0 || a.state.borrow().is_none() {
            return glib::Propagation::Stop;
        }
        let cur = a.slider_dpi.get();
        let dpi = step_dpi(cur, if dy < 0.0 { SLIDER_STEP } else { -SLIDER_STEP });
        a.set_slider(dpi);
        if dpi != cur {
            a.edit_dpi(dpi, SLIDER_DEBOUNCE);
        }
        glib::Propagation::Stop
    });
    app.w.scale.add_controller(wheel);

    // The big figure turns into the number field: Enter or focus-out
    // applies, Esc cancels.
    on_click(app, dpi_btn, |a| a.start_typing());
    let a = Rc::downgrade(app);
    app.w.entry.connect_activate(move |_| {
        if let Some(a) = a.upgrade() {
            a.commit_entry(true);
        }
    });
    let a = Rc::downgrade(app);
    app.w.entry.connect_changed(move |e| {
        if let Some(a) = a.upgrade() {
            e.remove_css_class("error");
            if a.w.error.text() == DPI_RANGE {
                a.w.error.set_visible(false);
            }
        }
    });
    let focus = gtk::EventControllerFocus::new();
    let a = Rc::downgrade(app);
    focus.connect_leave(move |_| {
        if let Some(a) = a.upgrade() {
            if a.editing.get() {
                a.commit_entry(false);
            }
        }
    });
    app.w.entry.add_controller(focus);
    let esc = gtk::EventControllerKey::new();
    esc.set_propagation_phase(gtk::PropagationPhase::Capture);
    let a = Rc::downgrade(app);
    esc.connect_key_pressed(move |_, key, _, _| {
        if key != gtk::gdk::Key::Escape {
            return glib::Propagation::Proceed;
        }
        if let Some(a) = a.upgrade() {
            a.stop_typing();
        }
        glib::Propagation::Stop
    });
    app.w.entry.add_controller(esc);
}

fn wire_pointer(app: &Rc<App>) {
    let Some(settings) = app.pointer.clone() else {
        return;
    };
    app.w.ptr_sub.set_text("Same slider as in Settings");
    app.sync_pointer();
    let a = Rc::downgrade(app);
    settings.connect_changed(Some("speed"), move |_, _| {
        if let Some(a) = a.upgrade() {
            a.sync_pointer();
        }
    });
    let a = Rc::downgrade(app);
    app.w.ptr_scale.connect_change_value(move |scale, _, v| {
        let v = snap(v, 0.05).clamp(-1.0, 1.0);
        let Some(a) = a.upgrade() else {
            return glib::Propagation::Stop;
        };
        if a.read_only {
            log::warn!("read-only: not changing pointer speed");
            a.sync_pointer();
            return glib::Propagation::Stop;
        }
        scale.set_value(v);
        if let Some(s) = &a.pointer {
            if let Err(e) = s.set_double("speed", v) {
                log::warn!("pointer speed: {e}");
            }
        }
        glib::Propagation::Stop
    });
}

impl App {
    /// False when the worker is gone: the window then says so, and the
    /// caller must not show the change as done.
    fn send(self: &Rc<Self>, req: Request) -> bool {
        if self.lost.get() {
            return false;
        }
        log::debug!("-> {req:?}");
        if self.tx.send(req).is_ok() {
            self.outstanding.set(self.outstanding.get() + 1);
            true
        } else {
            self.lose_contact();
            false
        }
    }

    fn lose_contact(self: &Rc<Self>) {
        if self.lost.replace(true) {
            return;
        }
        log::error!("the mouse worker stopped");
        self.state.replace(None);
        self.show_status("off", LOST, "", None);
        self.present();
    }

    /// Puts `text` on the clipboard; the button says "Copied" for a moment.
    fn copy(&self, text: &str, b: &gtk::Button, label: &'static str) {
        self.w.window.clipboard().set_text(text);
        log::info!("{label}: {} lines copied", text.lines().count());
        b.set_label("Copied");
        let b = b.clone();
        glib::timeout_add_local_once(COPIED_FOR, move || b.set_label(label));
    }

    /// The device line: its name, and which node when there are several.
    fn show_device(&self, d: &DeviceInfo) {
        self.w.name.set_text(&d.name);
        self.w
            .which
            .set_text(&format!("{}, 1 of {} Razer mice found", d.node, d.count));
        self.w.which.set_visible(d.count > 1);
    }

    fn present(&self) {
        if !self.presented.replace(true) {
            self.w.window.present();
        }
    }

    fn on_event(self: &Rc<Self>, ev: Event) {
        log::debug!("<- {ev:?}");
        self.outstanding
            .set(self.outstanding.get().saturating_sub(1));
        if self.lost.get() {
            return;
        }
        match ev {
            Event::Unchanged => {}
            Event::Absent => {
                self.state.replace(None);
                self.w.name.set_text("Razer mouse");
                self.w.which.set_visible(false);
                self.show_status(
                    "off",
                    NONE_FOUND,
                    "Plug in a Razer mouse. Its speeds are saved inside the mouse, \
                     so they stay the same on any computer.",
                    None,
                );
            }
            Event::NoAccess(d) => {
                self.state.replace(None);
                log::warn!("no access to {}", d.node);
                self.show_device(&d);
                self.show_status(
                    "warn",
                    &format!("No access to {}", d.name),
                    &format!(
                        "The udev rule that lets you open {} is missing. Run this \
                         once in a terminal; the app picks the mouse up by itself.",
                        d.node
                    ),
                    Some(&models::udev_command(d.product_id)),
                );
            }
            Event::Unreadable {
                device,
                message,
                after_write,
            } => {
                self.show_device(&device);
                if self.state.borrow().is_some() && self.w.main.is_visible() {
                    // Keep what was read last; say what went wrong.
                    self.w.dot.set_css_classes(&["dot", "warn"]);
                    if after_write || self.slider_timer.borrow().is_none() {
                        self.show_error(&message);
                    }
                    // The next poll reads everything again.
                    self.state.replace(None);
                } else {
                    let body = if message == worker::UNREADABLE {
                        "It is plugged in but did not answer as expected. Trying again."
                    } else {
                        message.as_str()
                    };
                    self.show_status("warn", "Could not read the mouse", body, None);
                }
            }
            Event::Report(text) => {
                self.w.report.set_sensitive(true);
                match text {
                    Some(t) => self.copy(&t, &self.w.report, "Copy report"),
                    None => self.show_error("Could not open the mouse to read it."),
                }
            }
            Event::State {
                state,
                error,
                after_write,
            } => {
                if after_write {
                    match &error {
                        Some(e) => self.show_error(e),
                        None => self.w.error.set_visible(false),
                    }
                }
                if self.slider_timer.borrow().is_some() {
                    // The user is still dragging: keep the newest state for
                    // the write that follows (which reads the mouse back),
                    // but do not move the slider under them.
                    self.state.replace(Some(state));
                    return;
                }
                self.render(&state);
                self.state.replace(Some(state));
            }
        }
        self.present();
    }

    fn show_error(&self, text: &str) {
        self.w.error.set_text(text);
        self.w.error.set_visible(true);
    }

    /// The card instead of the controls. A pending slider write is dropped,
    /// not sent: it was meant for the mouse that just went away.
    fn show_status(self: &Rc<Self>, dot: &str, title: &str, body: &str, cmd: Option<&str>) {
        self.cancel_slider();
        self.stop_typing();
        self.w.dot.set_css_classes(&["dot", dot]);
        self.w.status_title.set_text(title);
        self.w.status_body.set_text(body);
        self.w.status_body.set_visible(!body.is_empty());
        self.w.cmd.set_text(cmd.unwrap_or(""));
        self.w.cmd_row.set_visible(cmd.is_some());
        self.w.main.set_visible(false);
        self.w.status_card.set_visible(true);
        self.w.error.set_visible(false);
        if cmd.is_some() {
            // Not the label: focusing it would select the whole command.
            self.w.cmd_copy.grab_focus();
        }
    }

    /// Grows the window when the content no longer fits (the full view
    /// replaced the short card, or More opened). Never shrinks it. Returns
    /// the heights before and after.
    fn fit_height(&self) -> Option<(i32, i32)> {
        let (win, bar) = (&self.w.window, &self.w.toolbar);
        let have = bar.height();
        if have <= 0 {
            return None;
        }
        let (_, need, _, _) = bar.measure(gtk::Orientation::Vertical, bar.width());
        if need <= have {
            return None;
        }
        // default_size() is the window's real size (GTK keeps it in step
        // with resizing); width()/height() leave out the frame on X11.
        let (dw, dh) = win.default_size();
        let base = if dh > 0 { dh } else { win.height() };
        let grown = base + (need - have);
        win.set_default_size(dw, grown);
        Some((base, grown))
    }

    /// Opens or closes More. When opening grew the window, closing shrinks
    /// it back, unless the window was resized in between.
    fn set_more(self: &Rc<Self>, open: bool, resize: bool) {
        log::info!("More {}", if open { "open" } else { "closed" });
        self.more_open.set(open);
        let w = &self.w;
        w.more_box.set_visible(open);
        w.more_icon.set_icon_name(Some(if open {
            "pan-up-symbolic"
        } else {
            "pan-down-symbolic"
        }));
        w.more_btn
            .update_state(&[gtk::accessible::State::Expanded(Some(open))]);
        if !resize {
            return;
        }
        if open {
            let weak = Rc::downgrade(self);
            glib::idle_add_local_once(move || {
                if let Some(a) = weak.upgrade() {
                    a.more_grew.set(a.fit_height());
                }
            });
        } else if let Some((before, after)) = self.more_grew.take() {
            let (dw, dh) = w.window.default_size();
            if dh == after {
                w.window.set_default_size(dw, before);
            }
        }
    }

    fn render(self: &Rc<Self>, s: &MouseState) {
        if self.w.status_card.is_visible() {
            let weak = Rc::downgrade(self);
            glib::idle_add_local_once(move || {
                if let Some(a) = weak.upgrade() {
                    a.fit_height();
                }
            });
        }
        let w = &self.w;
        self.show_device(&s.device);
        let writable = s.writable();
        w.dot
            .set_css_classes(&["dot", if writable { "on" } else { "warn" }]);
        w.status_card.set_visible(false);
        w.main.set_visible(true);
        if !s.device.tested {
            w.notice_title
                .set_text(&format!("{} is not tested yet", s.device.name));
            w.notice_body.set_text(
                "This app only changes settings on models it has been tested \
                 with, so nothing here can be changed. What the mouse says is \
                 shown below. To help add it, copy a report and attach it to an \
                 issue.",
            );
        } else if !s.profile_known {
            w.notice_title.set_text("The active profile is unknown");
            w.notice_body.set_text(
                "The mouse did not say which profile is in use, so nothing is \
                 changed. This shows profile 1.",
            );
        }
        w.notice.set_visible(!writable);
        w.report.set_visible(!s.device.tested);
        for wd in &w.writers {
            wd.set_sensitive(writable);
        }

        let n = s.levels.len();
        let lit = s.shown_level();
        w.dpi_big.set_text(&s.current_dpi.to_string());
        self.set_slider(s.current_dpi);
        for (i, chip) in w.chips.iter().enumerate() {
            let Some(&d) = s.levels.get(i) else {
                chip.root.set_visible(false);
                continue;
            };
            let on = lit == Some((i + 1) as u8);
            chip.root.set_visible(true);
            chip.label.set_text(&d.to_string());
            let mut classes = vec!["saved-chip"];
            if on {
                classes.push("on");
            }
            if n == 1 {
                classes.push("single");
            }
            chip.root.set_css_classes(&classes);
            chip.remove.set_visible(n > 1);
            chip.main
                .update_property(&[gtk::accessible::Property::Label(&if on {
                    format!("{d} DPI, in use")
                } else {
                    format!("{d} DPI")
                })]);
            chip.remove
                .update_property(&[gtk::accessible::Property::Label(&format!("Remove {d} DPI"))]);
        }
        w.add.set_visible(n < MAX_LEVELS);
        w.help.set_text(stages::help(n));
        w.help.set_visible(lit.is_some());
        w.unsaved.set_visible(lit.is_none());
        w.save.set_tooltip_text(Some(if n < MAX_LEVELS {
            "Save this speed in the mouse"
        } else {
            "Replaces the saved speed closest to it"
        }));

        for (r, b) in &w.rates {
            if s.rate == Some(*r) {
                b.set_label(&format!("{} Hz", r.hz()));
                b.add_css_class("on");
            } else {
                b.set_label(&r.hz().to_string());
                b.remove_css_class("on");
            }
        }
        let (count, sub) = profile_text(s);
        w.profile_count.set_text(&count);
        w.profile_sub.set_text(&sub);
        w.profile_dot
            .set_css_classes(&["pdot", &format!("p{}", s.profile.clamp(1, 5))]);
    }

    /// Shows a change before the mouse confirms it; the readback corrects it.
    fn optimistic(self: &Rc<Self>, f: impl FnOnce(&mut MouseState)) {
        let mut st = self.state.borrow_mut();
        if let Some(s) = st.as_mut() {
            f(s);
            let s = s.clone();
            drop(st);
            self.render(&s);
        }
    }

    /// Sends a change to the saved speeds, if it changes anything. Shown at
    /// once, but only after it was handed to the worker.
    fn change(self: &Rc<Self>, c: Change) {
        self.flush_slider();
        let plan = match self.state.borrow().as_ref() {
            Some(s) => stages::plan(s, &c),
            None => return,
        };
        match plan {
            Ok(plan) => {
                if self.send(Request::Stages(c)) {
                    self.optimistic(|s| plan.apply_to(s));
                }
            }
            Err(skip) => self.skipped(skip),
        }
    }

    /// Nothing was sent: say why, and put the controls back.
    fn skipped(self: &Rc<Self>, skip: Skip) {
        log::info!("nothing sent: {skip:?}");
        if let Some(m) = skip.message() {
            self.show_error(m);
        }
        let s = self.state.borrow().clone();
        if let Some(s) = s {
            self.render(&s);
        }
    }

    fn select(self: &Rc<Self>, n: u8) {
        let current = self
            .state
            .borrow()
            .as_ref()
            .is_some_and(|s| s.shown_level() == Some(n) && s.stored_active == n);
        if !current {
            self.change(Change::Select(n));
        }
    }

    /// Puts the DPI slider at the exact position of `dpi`.
    fn set_slider(&self, dpi: u16) {
        self.slider_dpi.set(dpi);
        self.w.scale.set_value(pos_from_dpi(dpi));
        self.w
            .scale
            .update_property(&[gtk::accessible::Property::ValueText(&format!("{dpi} DPI"))]);
    }

    /// The slider or the number field changed the DPI: the lit saved speed
    /// changes with it; with none lit only the current DPI does.
    fn edit_dpi(self: &Rc<Self>, dpi: u16, debounce: Duration) {
        let Some(s) = self.state.borrow().clone() else {
            return;
        };
        if !s.writable() {
            return;
        }
        if let Some((id, _)) = self.slider_timer.borrow_mut().take() {
            id.remove();
        }
        // Show it at once, everywhere but the control being used.
        self.w.dpi_big.set_text(&dpi.to_string());
        let req = match s.shown_level() {
            Some(level) => {
                if let Some(chip) = self.w.chips.get(usize::from(level) - 1) {
                    chip.label.set_text(&dpi.to_string());
                }
                Request::Stages(Change::Edit { level, dpi })
            }
            None => Request::SetDpi(dpi),
        };
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(debounce, move || {
            if let Some(a) = weak.upgrade() {
                let taken = a.slider_timer.borrow_mut().take();
                if let Some((_, req)) = taken {
                    a.fire(req);
                }
            }
        });
        *self.slider_timer.borrow_mut() = Some((id, req));
    }

    /// Sends a debounced slider write now (before another write).
    fn flush_slider(self: &Rc<Self>) {
        let taken = self.slider_timer.borrow_mut().take();
        if let Some((id, req)) = taken {
            id.remove();
            self.fire(req);
        }
    }

    /// Drops a debounced slider write without sending it.
    fn cancel_slider(&self) {
        if let Some((id, req)) = self.slider_timer.borrow_mut().take() {
            id.remove();
            log::info!("dropped {req:?}: the mouse is gone");
        }
    }

    fn fire(self: &Rc<Self>, req: Request) {
        let plan = match (&req, self.state.borrow().as_ref()) {
            (_, None) => return,
            (Request::Stages(c), Some(s)) => Some(stages::plan(s, c)),
            _ => None,
        };
        match plan {
            Some(Err(skip)) => self.skipped(skip),
            Some(Ok(plan)) => {
                if self.send(req) {
                    self.optimistic(|s| plan.apply_to(s));
                }
            }
            None => {
                let dpi = match req {
                    Request::SetDpi(d) => Some(d),
                    _ => None,
                };
                if self.send(req) {
                    if let Some(d) = dpi {
                        self.optimistic(|s| s.current_dpi = d);
                    }
                }
            }
        }
    }

    fn start_typing(&self) {
        if self.state.borrow().is_none() {
            return;
        }
        self.editing.set(true);
        let e = &self.w.entry;
        e.set_text(&self.slider_dpi.get().to_string());
        e.remove_css_class("error");
        self.w.dpi_stack.set_visible_child_name("edit");
        e.grab_focus();
        e.select_region(0, -1);
    }

    /// Back to the big figure without applying anything.
    fn stop_typing(&self) {
        if self.editing.replace(false) {
            self.w.dpi_stack.set_visible_child_name("show");
            self.w.entry.remove_css_class("error");
        }
    }

    /// Enter (`from_enter`) or focus-out. Out of range: Enter keeps the
    /// field open to fix it; focus-out puts the old value back.
    fn commit_entry(self: &Rc<Self>, from_enter: bool) {
        let text = self.w.entry.text();
        match text.trim().parse::<u32>() {
            Ok(v) if (u32::from(DPI_MIN)..=u32::from(DPI_MAX)).contains(&v) => {
                let v = v as u16;
                self.stop_typing();
                if v != self.slider_dpi.get() {
                    self.set_slider(v);
                    self.edit_dpi(v, Duration::ZERO);
                }
            }
            _ => {
                self.w.error.set_text(DPI_RANGE);
                self.w.error.set_visible(true);
                if from_enter {
                    self.w.entry.add_css_class("error");
                } else {
                    self.stop_typing();
                }
            }
        }
    }

    fn set_rate(self: &Rc<Self>, r: Rate) {
        let current = self.state.borrow().as_ref().and_then(|s| s.rate);
        if current == Some(r) || self.state.borrow().is_none() {
            return;
        }
        self.flush_slider();
        if self.send(Request::SetRate(r)) {
            self.optimistic(|s| s.rate = Some(r));
        }
    }

    fn confirm_factory(self: &Rc<Self>) {
        let d = adw::AlertDialog::new(
            Some("Restore factory speeds?"),
            Some(
                "The saved speeds become 800, 1800, 4000, 9000 and 20000 DPI, \
                 and 1800 is the one in use. This is saved in the mouse.",
            ),
        );
        d.add_response("cancel", "Cancel");
        d.add_response("restore", "Restore");
        d.set_response_appearance("restore", adw::ResponseAppearance::Destructive);
        d.set_default_response(Some("cancel"));
        d.set_close_response("cancel");
        let a = Rc::downgrade(self);
        d.connect_response(None, move |_, resp| {
            if resp != "restore" {
                return;
            }
            if let Some(a) = a.upgrade() {
                a.change(Change::Factory);
            }
        });
        d.present(Some(&self.w.window));
    }

    fn sync_pointer(&self) {
        let Some(s) = &self.pointer else { return };
        self.w.ptr_scale.set_value(s.double("speed"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(profile: u8, profiles: &[u8]) -> MouseState {
        MouseState {
            device: DeviceInfo {
                product_id: 0x0085,
                name: "Razer Basilisk V2".into(),
                node: "/dev/hidraw2".into(),
                tested: true,
                count: 1,
            },
            profile_known: true,
            profile,
            current_dpi: 1600,
            stored_active: 1,
            levels: vec![1600],
            rate: Some(Rate::Hz1000),
            slots: 5,
            profiles: profiles.to_vec(),
        }
    }

    #[test]
    fn profile_line() {
        assert_eq!(
            profile_text(&st(1, &[1])),
            ("1 of 1".into(), "The mouse has one profile, white".into())
        );
        assert_eq!(
            profile_text(&st(3, &[3])).1,
            "The mouse has one profile, green"
        );
        assert_eq!(
            profile_text(&st(3, &[1, 3])),
            (
                "2 of 2".into(),
                "Switch with the profile button under the mouse".into()
            )
        );
    }
}
