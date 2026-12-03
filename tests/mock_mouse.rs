//! Every write path, run against the in-process fake mouse.

use std::time::Duration;

use razer_mouse_settings::device::{Connector, Mouse, MouseError};
use razer_mouse_settings::mock::{FakeMouse, FakeProfile, FakeState};
use razer_mouse_settings::protocol::{self as p, Rate};
use razer_mouse_settings::stages::Change;
use razer_mouse_settings::worker::{self, Event, Request};

fn mouse(fake: &FakeMouse, read_only: bool) -> Mouse {
    let conn = fake.clone().connect().expect("fake connects");
    Mouse::new(conn, read_only, Duration::ZERO)
}

/// Commands (class/id) the fake received, without timestamps and args.
fn sent(fake: &FakeMouse) -> Vec<String> {
    fake.state()
        .log
        .iter()
        .map(|l| l.split_whitespace().nth(1).unwrap_or("").to_string())
        .collect()
}

fn writes(fake: &FakeMouse) -> Vec<String> {
    sent(fake)
        .into_iter()
        .filter(|c| matches!(c.as_str(), "04/06" | "04/05" | "00/05"))
        .collect()
}

#[test]
fn reads_the_state_of_the_real_mouse() {
    let fake = FakeMouse::default();
    let s = mouse(&fake, false).read_state().unwrap();
    assert_eq!(s.profile, 1);
    assert_eq!(s.current_dpi, 3200);
    assert_eq!(s.stored_active, 5);
    assert_eq!(s.levels, vec![800, 1200, 1600, 2400, 3200]);
    assert_eq!(s.rate, Some(Rate::Hz1000));
    assert_eq!(s.slots, 5);
    assert_eq!(s.profiles, vec![1]);
    assert_eq!(s.shown_level(), Some(5));
    assert!(s.profile_known && s.device.tested && s.writable());
    assert_eq!(s.device.name, "Razer Basilisk V2");
    assert!(writes(&fake).is_empty(), "a read must send no write");
}

#[test]
fn apply_levels_sends_levels_then_dpi() {
    let fake = FakeMouse::default();
    let mut m = mouse(&fake, false);
    m.apply_levels(1, 3, &[800, 1200, 1600, 2400, 3200], 1600)
        .unwrap();
    assert_eq!(writes(&fake), ["04/06", "04/05"]);
    let log = fake.state().log.clone();
    assert!(log[0].ends_with(
        "04/06 [01 03 05 01 03 20 03 20 00 00 02 04 b0 04 b0 00 00 03 06 40 06 40 00 00 \
         04 09 60 09 60 00 00 05 0c 80 0c 80 00 00]"
    ));
    assert!(log[1].ends_with("04/05 [01 06 40 06 40 00 00]"));
    let s = m.read_state().unwrap();
    assert_eq!((s.current_dpi, s.stored_active), (1600, 3));
}

#[test]
fn read_only_sends_no_write() {
    let fake = FakeMouse::default();
    let mut m = mouse(&fake, true);
    assert!(matches!(
        m.apply_levels(1, 1, &[800, 1200], 800),
        Err(MouseError::ReadOnly)
    ));
    assert!(matches!(m.set_rate(Rate::Hz125), Err(MouseError::ReadOnly)));
    m.read_state().unwrap();
    assert!(writes(&fake).is_empty());
}

#[test]
fn whitelist_blocks_anything_else() {
    let fake = FakeMouse::default();
    let mut m = mouse(&fake, false);
    // A class 05 write (switch profile) and an unknown class 0f command.
    for (class, id) in [(0x05u8, 0x04u8), (0x05, 0x02), (0x0f, 0x02), (0x04, 0x01)] {
        let mut r = p::build(p::Cmd::GetRate, &[]);
        r[6] = class;
        r[7] = id;
        r[88] = p::crc(&r);
        assert!(matches!(
            m.ask_raw_for_test(r),
            Err(MouseError::Forbidden(c, i)) if c == class && i == id
        ));
    }
    assert!(fake.state().log.is_empty(), "nothing may reach the device");
}

#[test]
fn fake_rejects_bad_crc() {
    let fake = FakeMouse::default();
    let mut m = mouse(&fake, false);
    let mut r = p::get_rate();
    r[88] ^= 0xff;
    assert!(matches!(
        m.ask_raw_for_test(r),
        Err(MouseError::Refused { status: 3, .. })
    ));
}

fn run(h: &worker::Handle, req: Request) -> Event {
    h.tx.send(req).unwrap();
    h.rx.recv_blocking().unwrap()
}

fn state(ev: Event) -> (razer_mouse_settings::device::MouseState, Option<String>) {
    match ev {
        Event::State { state, error, .. } => (state, error),
        other => panic!("expected state, got {other:?}"),
    }
}

fn stages(c: Change) -> Request {
    Request::Stages(c)
}

#[test]
fn worker_switch_edit_rate_factory() {
    let fake = FakeMouse::default();
    let h = worker::spawn(Box::new(fake.clone()), false, Duration::ZERO);
    let (s, _) = state(run(&h, Request::Refresh));
    assert_eq!(s.current_dpi, 3200);

    // Click the third chip.
    let (s, err) = state(run(&h, stages(Change::Select(3))));
    assert_eq!(err, None);
    assert_eq!(
        (s.current_dpi, s.stored_active, s.shown_level()),
        (1600, 3, Some(3))
    );
    assert_eq!(s.levels, vec![800, 1200, 1600, 2400, 3200]);

    // Slider: the lit one to 1750.
    let (s, _) = state(run(
        &h,
        stages(Change::Edit {
            level: 3,
            dpi: 1750,
        }),
    ));
    assert_eq!(s.levels, vec![800, 1200, 1750, 2400, 3200]);
    assert_eq!((s.current_dpi, s.stored_active), (1750, 3));

    // Number field: 12000 passes 2400 and 3200; the stages stay sorted.
    let (s, _) = state(run(
        &h,
        stages(Change::Edit {
            level: 3,
            dpi: 12000,
        }),
    ));
    assert_eq!(s.levels, vec![800, 1200, 2400, 3200, 12000]);
    assert_eq!((s.current_dpi, s.stored_active), (12000, 5));

    let (s, _) = state(run(&h, Request::SetRate(Rate::Hz500)));
    assert_eq!(s.rate, Some(Rate::Hz500));

    let (s, _) = state(run(&h, stages(Change::Factory)));
    assert_eq!(s.levels, p::FACTORY_LEVELS.to_vec());
    assert_eq!((s.stored_active, s.current_dpi), (2, 1800));

    assert_eq!(
        writes(&fake),
        ["04/06", "04/05", "04/06", "04/05", "04/06", "04/05", "00/05", "04/06", "04/05"]
    );
}

/// Set-levels args padded with zeros to the report's 38 data bytes.
fn padded(args: &str) -> String {
    let mut v: Vec<&str> = args.split_whitespace().collect();
    v.resize(0x26, "00");
    v.join(" ")
}

fn levels_args(fake: &FakeMouse) -> Vec<String> {
    fake.state()
        .log
        .iter()
        .filter(|l| l.contains(" 04/06 "))
        .map(|l| {
            l.split_once(" [")
                .unwrap()
                .1
                .trim_end_matches(']')
                .to_string()
        })
        .collect()
}

#[test]
fn worker_add_remove_down_to_one_stage() {
    let mut st = FakeState::default();
    st.profiles[0] = Some(FakeProfile {
        levels: vec![1600, 3200],
        active: 1,
        dpi: 1600,
    });
    let fake = FakeMouse::new(st);
    let h = worker::spawn(Box::new(fake.clone()), false, Duration::ZERO);
    state(run(&h, Request::Refresh));

    // + Save another speed: double 1600 is saved already, so half.
    let (s, err) = state(run(&h, stages(Change::Add)));
    assert_eq!(err, None);
    assert_eq!(s.levels, vec![800, 1600, 3200]);
    assert_eq!(
        (s.stored_active, s.current_dpi, s.shown_level()),
        (1, 800, Some(1))
    );
    // Count 3, active 1, stages 1..3 in order.
    assert_eq!(
        levels_args(&fake)[0],
        padded("01 01 03 01 03 20 03 20 00 00 02 06 40 06 40 00 00 03 0c 80 0c 80 00 00")
    );

    // Remove the lit 800: its neighbour 1600 becomes active.
    let (s, _) = state(run(&h, stages(Change::Remove(1))));
    assert_eq!((s.levels.clone(), s.current_dpi), (vec![1600, 3200], 1600));
    // Remove 3200 (not lit): one stage left, still 1600.
    let (s, _) = state(run(&h, stages(Change::Remove(2))));
    assert_eq!(
        (s.levels.clone(), s.stored_active, s.current_dpi),
        (vec![1600], 1, 1600)
    );
    assert_eq!(
        levels_args(&fake)[2],
        padded("01 01 01 01 06 40 06 40 00 00")
    );
    // The last one cannot be removed: nothing is sent.
    let before = writes(&fake).len();
    let (s, _) = state(run(&h, stages(Change::Remove(1))));
    assert_eq!(s.levels, vec![1600]);
    assert_eq!(writes(&fake).len(), before);

    // From one stage, Add doubles.
    let (s, _) = state(run(&h, stages(Change::Add)));
    assert_eq!(
        (s.levels.clone(), s.stored_active, s.current_dpi),
        (vec![1600, 3200], 2, 3200)
    );
}

#[test]
fn worker_unsaved_dpi_edits_nothing_saved() {
    let mut st = FakeState::default();
    st.profiles[0] = Some(FakeProfile {
        levels: vec![800, 3200],
        active: 2,
        dpi: 1750, // set from elsewhere
    });
    let fake = FakeMouse::new(st);
    let h = worker::spawn(Box::new(fake.clone()), false, Duration::ZERO);
    let (s, _) = state(run(&h, Request::Refresh));
    assert_eq!(s.shown_level(), None);
    // The slider sends set DPI only.
    let (s, _) = state(run(&h, Request::SetDpi(1850)));
    assert_eq!((s.levels.clone(), s.current_dpi), (vec![800, 3200], 1850));
    assert_eq!(writes(&fake), ["04/05"]);
    // Save puts it between the two, lit.
    let (s, _) = state(run(&h, stages(Change::SaveCurrent)));
    assert_eq!(s.levels, vec![800, 1850, 3200]);
    assert_eq!((s.stored_active, s.shown_level()), (2, Some(2)));
}

#[test]
fn fake_takes_one_to_five_stages_only() {
    let fake = FakeMouse::default();
    let mut m = mouse(&fake, false);
    for n in 1..=5usize {
        let levels: Vec<u16> = (1..=n as u16).map(|i| i * 400).collect();
        m.apply_levels(1, 1, &levels, 400).unwrap();
        assert_eq!(m.read_state().unwrap().levels, levels);
    }
    // Count 0 and 6, built by hand: the fake answers "bad parameter".
    for count in [0u8, 6] {
        let mut r = p::set_levels(1, 1, &[800]);
        r[10] = count;
        r[88] = p::crc(&r);
        assert!(matches!(
            m.ask_raw_for_test(r),
            Err(MouseError::Refused { status: 3, .. })
        ));
    }
    assert_eq!(
        m.read_state().unwrap().levels,
        vec![400, 800, 1200, 1600, 2000]
    );
}

#[test]
fn worker_mouse_that_keeps_five_is_reported() {
    let fake = FakeMouse::default();
    fake.state().fixed_count = true;
    let h = worker::spawn(Box::new(fake.clone()), false, Duration::ZERO);
    state(run(&h, Request::Refresh));
    let (s, err) = state(run(&h, stages(Change::Remove(1))));
    assert_eq!(err.as_deref(), Some(worker::NOT_ACCEPTED));
    // The readback shows what the mouse really has.
    assert_eq!(s.levels, vec![800, 1200, 1600, 2400, 3200]);
    // Five stages still work.
    let (s, err) = state(run(&h, stages(Change::Select(2))));
    assert_eq!((err, s.current_dpi), (None, 1200));
}

#[test]
fn worker_out_of_range_is_not_sent() {
    let fake = FakeMouse::default();
    let h = worker::spawn(Box::new(fake.clone()), false, Duration::ZERO);
    state(run(&h, Request::Refresh));
    state(run(
        &h,
        stages(Change::Edit {
            level: 2,
            dpi: 20050,
        }),
    ));
    state(run(&h, stages(Change::Edit { level: 9, dpi: 800 })));
    state(run(&h, stages(Change::Select(0))));
    state(run(&h, stages(Change::Add))); // five already
    state(run(&h, stages(Change::SaveCurrent))); // 3200 is saved
    state(run(&h, Request::SetDpi(50)));
    assert!(writes(&fake).is_empty());
}

#[test]
fn worker_refused_write_reads_back_and_reports() {
    let fake = FakeMouse::default();
    fake.state().refuse_writes = Some(3);
    let h = worker::spawn(Box::new(fake.clone()), false, Duration::ZERO);
    let (s, err) = state(run(&h, stages(Change::Select(2))));
    assert_eq!(err.as_deref(), Some(worker::REFUSED));
    assert_eq!(s.current_dpi, 3200, "readback shows what the mouse says");
    assert_eq!(writes(&fake), ["04/06"], "stops after the first refusal");
}

#[test]
fn worker_read_only_reports() {
    let fake = FakeMouse::default();
    let h = worker::spawn(Box::new(fake.clone()), true, Duration::ZERO);
    let (_, err) = state(run(&h, stages(Change::Factory)));
    assert_eq!(err.as_deref(), Some(worker::READ_ONLY));
    assert!(writes(&fake).is_empty());
}

#[test]
fn worker_poll_sees_the_dpi_button() {
    let fake = FakeMouse::default();
    let h = worker::spawn(Box::new(fake.clone()), false, Duration::ZERO);
    state(run(&h, Request::Refresh));
    assert_eq!(run(&h, Request::Poll), Event::Unchanged);
    fake.press_dpi_button(); // 3200 -> wraps to 800
    let (s, _) = state(run(&h, Request::Poll));
    assert_eq!(s.current_dpi, 800);
    assert_eq!(s.stored_active, 5);
    assert_eq!(s.shown_level(), Some(1));
    // Editing now changes stage 1 and makes it active.
    let (s, _) = state(run(&h, stages(Change::Edit { level: 1, dpi: 900 })));
    assert_eq!((s.levels[0], s.stored_active, s.current_dpi), (900, 1, 900));
}

#[test]
fn worker_unplug_and_replug() {
    let fake = FakeMouse::default();
    fake.state().unplugged = true;
    let h = worker::spawn(Box::new(fake.clone()), false, Duration::ZERO);
    assert_eq!(run(&h, Request::Refresh), Event::Absent);
    assert_eq!(run(&h, Request::Poll), Event::Absent);
    fake.state().unplugged = false;
    let (s, _) = state(run(&h, Request::Poll));
    assert_eq!(s.current_dpi, 3200);
    fake.state().unplugged = true;
    assert_eq!(run(&h, Request::Poll), Event::Absent);
    assert_eq!(run(&h, stages(Change::Select(1))), Event::Absent);
    fake.state().unplugged = false;
    state(run(&h, Request::Poll));
}

#[test]
fn worker_no_access() {
    let fake = FakeMouse::default();
    fake.state().no_access = true;
    let h = worker::spawn(Box::new(fake.clone()), false, Duration::ZERO);
    match run(&h, Request::Refresh) {
        Event::NoAccess(d) => assert_eq!((d.product_id, d.node.as_str()), (0x0085, "/dev/hidraw2")),
        other => panic!("{other:?}"),
    }
}

/// A busy reply is read again (nothing is sent twice); a mouse that
/// stays busy is "could not read", not "not plugged in".
#[test]
fn busy_replies_are_reread() {
    let fake = FakeMouse::default();
    fake.state().busy = 2;
    let mut m = mouse(&fake, false);
    let s = m.read_state().unwrap();
    assert_eq!(s.current_dpi, 3200);
    m.apply_levels(1, 1, &[800, 1600], 800).unwrap();
    assert_eq!(writes(&fake), ["04/06", "04/05"], "each write sent once");
    assert_eq!(m.read_state().unwrap().levels, vec![800, 1600]);

    fake.state().busy = 50;
    assert!(matches!(m.read_state(), Err(MouseError::Busy(_))));
    let h = worker::spawn(Box::new(fake.clone()), false, Duration::ZERO);
    match run(&h, Request::Refresh) {
        Event::Unreadable { message, .. } => assert_eq!(message, worker::UNREADABLE),
        other => panic!("{other:?}"),
    }
    fake.state().busy = 0;
    state(run(&h, Request::Refresh));
}

/// A refused read keeps the device; when reads work again the state
/// comes back without a replug.
#[test]
fn refused_read_is_not_unplugged() {
    let fake = FakeMouse::default();
    let h = worker::spawn(Box::new(fake.clone()), false, Duration::ZERO);
    state(run(&h, Request::Refresh));
    fake.state().refuse_reads = Some(3);
    for _ in 0..4 {
        assert!(matches!(
            run(&h, Request::Refresh),
            Event::Unreadable { .. }
        ));
    }
    fake.state().refuse_reads = None;
    let (s, _) = state(run(&h, Request::Poll));
    assert_eq!(s.current_dpi, 3200);
}

/// When the active profile cannot be read nothing is written.
#[test]
fn unknown_active_profile_blocks_writes() {
    let fake = FakeMouse::default();
    fake.state().no_active_profile = true;
    let h = worker::spawn(Box::new(fake.clone()), false, Duration::ZERO);
    let (s, _) = state(run(&h, Request::Refresh));
    assert!(!s.profile_known && !s.writable());
    assert_eq!(s.levels, vec![800, 1200, 1600, 2400, 3200]);
    for req in [
        stages(Change::Select(1)),
        Request::SetDpi(1000),
        Request::SetRate(Rate::Hz500),
    ] {
        let (_, err) = state(run(&h, req));
        assert_eq!(err.as_deref(), Some(worker::NO_PROFILE));
    }
    assert!(writes(&fake).is_empty());
}

/// Another Razer model is read but never written, and "Copy report"
/// has every read's raw reply.
#[test]
fn untested_model_is_read_only() {
    let fake = FakeMouse::default();
    {
        let mut s = fake.state();
        s.product_id = 0x008a;
        s.hid_name = "Razer Razer Viper Mini".into();
    }
    let mut m = mouse(&fake, false);
    assert!(!m.device().tested);
    assert!(matches!(
        m.apply_levels(1, 1, &[800], 800),
        Err(MouseError::ReadOnly)
    ));
    let h = worker::spawn(Box::new(fake.clone()), false, Duration::ZERO);
    let (s, _) = state(run(&h, Request::Refresh));
    assert_eq!(s.device.name, "Razer Viper Mini");
    assert!(!s.writable());
    let (_, err) = state(run(&h, stages(Change::Factory)));
    assert_eq!(err.as_deref(), Some(worker::UNTESTED));
    let Event::Report(Some(report)) = run(&h, Request::Report) else {
        panic!("no report");
    };
    assert!(report.contains("USB 1532:008a"), "{report}");
    assert!(report.contains("tested: no"));
    assert!(report.contains("GetLevels [26 04 86 01 00"), "{report}");
    assert!(
        report.contains("-> status 2 [1f 00 00 00 26 04 86 01 05 05 01 03 20"),
        "{report}"
    );
    assert_eq!(report.lines().count(), 9, "{report}");
    assert!(writes(&fake).is_empty());
}

#[test]
fn report_without_a_mouse() {
    let fake = FakeMouse::default();
    fake.state().unplugged = true;
    let h = worker::spawn(Box::new(fake.clone()), false, Duration::ZERO);
    assert_eq!(run(&h, Request::Report), Event::Report(None));
}

/// The slider cannot make two stages the same.
#[test]
fn worker_duplicate_edit_is_not_sent() {
    let fake = FakeMouse::default();
    let h = worker::spawn(Box::new(fake.clone()), false, Duration::ZERO);
    state(run(&h, Request::Refresh));
    let (s, err) = state(run(&h, stages(Change::Edit { level: 5, dpi: 800 })));
    assert_eq!(err.as_deref(), Some("That speed is already saved."));
    assert_eq!(s.levels, vec![800, 1200, 1600, 2400, 3200]);
    assert!(writes(&fake).is_empty());
}

/// The worker thread dying closes the event channel; the UI shows
/// "Lost contact" instead of pretending the write went through.
#[test]
fn worker_panic_closes_the_channel() {
    let fake = FakeMouse::default();
    let h = worker::spawn(Box::new(fake.clone()), false, Duration::ZERO);
    state(run(&h, Request::Refresh));
    fake.state().panic = true;
    h.tx.send(Request::Poll).unwrap();
    assert!(h.rx.recv_blocking().is_err());
    assert!(h.tx.send(Request::Poll).is_err());
}

#[test]
fn several_profiles_are_listed() {
    let mut st = FakeState::default();
    st.profiles[2] = Some(FakeProfile {
        levels: vec![400, 800],
        active: 1,
        dpi: 400,
    });
    st.active_profile = 3;
    let fake = FakeMouse::new(st);
    let s = mouse(&fake, false).read_state().unwrap();
    assert_eq!(s.profiles, vec![1, 3]);
    assert_eq!(
        (s.profile, s.levels.clone(), s.current_dpi),
        (3, vec![400, 800], 400)
    );
}
