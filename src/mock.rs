//! An in-process fake Razer mouse (a Basilisk V2 unless told otherwise) for
//! `MOUSE_MOCK=1` and the tests.
//!
//! It checks every request the way the real mouse would care about
//! (transaction id, CRC, known command), answers the reads and applies the
//! three allowed writes (set levels with 1 to 5 stages). Knobs: unplugged, no
//! access, refuse writes, refuse reads, busy replies, unknown active profile,
//! keep five stages, another model, several mice. Every request is recorded
//! in `log` (and appended to a file when `log_file` is set) as
//! `<epoch ms> cc/ii [args]`.

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::device::{Connection, Connector, DeviceInfo, MouseError, Transport};
use crate::models;
use crate::protocol::{self as p, Cmd, Rate, Report, REPORT_LEN};

#[derive(Debug, Clone)]
pub struct FakeProfile {
    pub levels: Vec<u16>,
    pub active: u8,
    pub dpi: u16,
}

#[derive(Debug, Clone)]
pub struct FakeState {
    pub unplugged: bool,
    pub no_access: bool,
    /// Answer writes with this status instead of 2.
    pub refuse_writes: Option<u8>,
    /// Answer set levels with fewer or more than five stages OK but keep
    /// the old stages (in case the real mouse insists on five).
    pub fixed_count: bool,
    /// Answer reads with this status instead of 2.
    pub refuse_reads: Option<u8>,
    /// Answer every request busy (status 1) this many times first; the
    /// app must reread until the real answer comes.
    pub busy: u32,
    /// Refuse "get active profile" (status 5).
    pub no_active_profile: bool,
    /// USB product id (0x0085 = Basilisk V2, the tested one).
    pub product_id: u16,
    /// The kernel's HID_NAME.
    pub hid_name: String,
    /// Razer mice plugged in (this one is the first).
    pub count: usize,
    /// The next request panics the worker thread (the app loses contact).
    pub panic: bool,
    /// Index 0 = profile 1. `None` = slot empty.
    pub profiles: [Option<FakeProfile>; 5],
    pub active_profile: u8,
    pub rate: Rate,
    pub log: Vec<String>,
    pub log_file: Option<PathBuf>,
}

impl Default for FakeState {
    /// The real mouse as read on 2026-12-02.
    fn default() -> Self {
        FakeState {
            unplugged: false,
            no_access: false,
            refuse_writes: None,
            fixed_count: false,
            refuse_reads: None,
            busy: 0,
            no_active_profile: false,
            product_id: 0x0085,
            hid_name: "Razer Razer Basilisk V2".into(),
            count: 1,
            panic: false,
            profiles: [
                Some(FakeProfile {
                    levels: vec![800, 1200, 1600, 2400, 3200],
                    active: 5,
                    dpi: 3200,
                }),
                None,
                None,
                None,
                None,
            ],
            active_profile: 1,
            rate: Rate::Hz1000,
            log: Vec::new(),
            log_file: None,
        }
    }
}

/// Shared handle: the transport, the connector and the test all see the
/// same state.
#[derive(Clone, Default)]
pub struct FakeMouse(Arc<Mutex<FakeState>>);

impl FakeMouse {
    pub fn new(state: FakeState) -> FakeMouse {
        FakeMouse(Arc::new(Mutex::new(state)))
    }

    pub fn state(&self) -> MutexGuard<'_, FakeState> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Simulates a press of the DPI button behind the wheel: the next level
    /// becomes the current DPI. The stored active level is left alone, as
    /// the app cannot know what the real mouse does with it.
    pub fn press_dpi_button(&self) {
        let mut s = self.state();
        let i = usize::from(s.active_profile - 1);
        if let Some(pr) = s.profiles[i].as_mut() {
            let at = pr.levels.iter().position(|&d| d == pr.dpi).unwrap_or(0);
            pr.dpi = pr.levels[(at + 1) % pr.levels.len()];
        }
        s.record("button dpi-cycle".into());
    }

    pub fn device(&self) -> DeviceInfo {
        let s = self.state();
        DeviceInfo {
            product_id: s.product_id,
            name: models::display_name(&s.hid_name, s.product_id),
            node: "/dev/hidraw2".into(),
            tested: models::tested(s.product_id).is_some(),
            count: s.count,
        }
    }

    fn answer(&self, req: &Report) -> io::Result<Report> {
        let mut s = self.state();
        if s.panic {
            s.panic = false;
            drop(s);
            panic!("mock: MOUSE_MOCK_PANIC_AFTER_MS");
        }
        if s.unplugged {
            return Err(io::Error::from_raw_os_error(libc::ENODEV));
        }
        let size = usize::from(req[5]).min(80);
        s.record(format!(
            "{:02x}/{:02x} [{}]",
            req[6],
            req[7],
            p::hex(&req[8..8 + size])
        ));
        let mut r = [0u8; REPORT_LEN];
        r[1..8].copy_from_slice(&req[1..8]);
        let status = s.apply(req, &mut r);
        r[0] = status;
        if Cmd::from_wire(req[6], req[7]) == Some(Cmd::GetProfileList) {
            // Like the real mouse: the size of what it sends (slots plus
            // one byte per profile), not the request's 06.
            r[5] = 1 + r[9..14].iter().filter(|&&b| b != 0).count() as u8;
        }
        r[88] = p::crc(&r);
        Ok(r)
    }
}

impl FakeState {
    fn record(&mut self, line: String) {
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let line = format!("{ms} {line}");
        if let Some(path) = &self.log_file {
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
                let _ = writeln!(f, "{line}");
            }
        }
        self.log.push(line);
    }

    fn profile_mut(&mut self, n: u8) -> Option<&mut FakeProfile> {
        let n = if n == 0 { self.active_profile } else { n };
        self.profiles
            .get_mut(usize::from(n).checked_sub(1)?)?
            .as_mut()
    }

    /// Returns the status byte and fills `r` from byte 8.
    fn apply(&mut self, req: &Report, r: &mut Report) -> u8 {
        const BAD: u8 = 3;
        const UNSUPPORTED: u8 = 5;
        if req[1] != p::TRANSACTION_ID || req[88] != p::crc(req) {
            return BAD;
        }
        let Some(cmd) = Cmd::from_wire(req[6], req[7]) else {
            return UNSUPPORTED;
        };
        if req[5] != cmd.wire().2 {
            return BAD;
        }
        let refuse = if cmd.is_write() {
            self.refuse_writes
        } else {
            self.refuse_reads
        };
        if let Some(st) = refuse {
            return st;
        }
        if cmd == Cmd::GetActiveProfile && self.no_active_profile {
            return UNSUPPORTED;
        }
        let a = &req[8..88];
        let d = &mut r[8..88];
        let be = |h: u8, l: u8| u16::from(h) << 8 | u16::from(l);
        match cmd {
            Cmd::GetActiveProfile => d[0] = self.active_profile,
            Cmd::GetProfileSlots => d[0] = p::PROFILE_SLOTS,
            Cmd::GetProfileCount => {
                d[0] = self.profiles.iter().filter(|p| p.is_some()).count() as u8
            }
            Cmd::GetProfileList => {
                d[0] = p::PROFILE_SLOTS;
                let mut i = 1;
                for (n, pr) in self.profiles.iter().enumerate() {
                    if pr.is_some() {
                        d[i] = (n + 1) as u8;
                        i += 1;
                    }
                }
            }
            Cmd::GetRate => d[0] = self.rate.code(),
            Cmd::GetDpi => {
                let Some(pr) = self.profile_mut(a[0]) else {
                    return BAD;
                };
                let dpi = pr.dpi;
                d[..5].copy_from_slice(&[
                    a[0],
                    (dpi >> 8) as u8,
                    dpi as u8,
                    (dpi >> 8) as u8,
                    dpi as u8,
                ]);
            }
            Cmd::GetLevels => {
                let Some(pr) = self.profile_mut(a[0]).cloned() else {
                    return BAD;
                };
                d[0] = a[0];
                d[1] = pr.active;
                d[2] = pr.levels.len() as u8;
                for (i, &v) in pr.levels.iter().enumerate() {
                    let o = 3 + i * 7;
                    d[o..o + 7].copy_from_slice(&[
                        (i + 1) as u8,
                        (v >> 8) as u8,
                        v as u8,
                        (v >> 8) as u8,
                        v as u8,
                        0,
                        0,
                    ]);
                }
            }
            Cmd::SetLevels => {
                let (active, count) = (a[1], usize::from(a[2]));
                if !(1..=5).contains(&count) || !(1..=count as u8).contains(&active) {
                    return BAD;
                }
                let mut levels = Vec::with_capacity(count);
                for i in 0..count {
                    let o = 3 + i * 7;
                    let x = be(a[o + 1], a[o + 2]);
                    if a[o] != (i + 1) as u8 || x != be(a[o + 3], a[o + 4]) {
                        return BAD;
                    }
                    if !(p::DPI_MIN..=p::DPI_MAX).contains(&x) {
                        return BAD;
                    }
                    levels.push(x);
                }
                let fixed = self.fixed_count;
                let Some(pr) = self.profile_mut(a[0]) else {
                    return BAD;
                };
                if fixed && count != 5 {
                    return p::STATUS_OK;
                }
                pr.levels = levels;
                pr.active = active;
            }
            Cmd::SetDpi => {
                let x = be(a[1], a[2]);
                if x != be(a[3], a[4]) || !(p::DPI_MIN..=p::DPI_MAX).contains(&x) {
                    return BAD;
                }
                let Some(pr) = self.profile_mut(a[0]) else {
                    return BAD;
                };
                pr.dpi = x;
            }
            Cmd::SetRate => match Rate::from_code(a[0]) {
                Some(rate) => self.rate = rate,
                None => return BAD,
            },
        }
        p::STATUS_OK
    }
}

struct FakeTransport {
    mouse: FakeMouse,
    /// The answer to the last request and how many busy replies are left
    /// before it.
    pending: Report,
    busy_left: u32,
}

impl FakeTransport {
    fn next(&mut self) -> Report {
        if self.busy_left == 0 {
            return self.pending;
        }
        self.busy_left -= 1;
        let mut r = self.pending;
        r[0] = p::STATUS_BUSY;
        r[8..88].fill(0);
        r[88] = p::crc(&r);
        r
    }
}

impl Transport for FakeTransport {
    fn exchange(&mut self, req: &Report) -> io::Result<Report> {
        self.pending = self.mouse.answer(req)?;
        self.busy_left = self.mouse.state().busy;
        Ok(self.next())
    }

    fn reread(&mut self) -> io::Result<Report> {
        if self.mouse.state().unplugged {
            return Err(io::Error::from_raw_os_error(libc::ENODEV));
        }
        Ok(self.next())
    }

    /// The fake is never really busy: no wait between rereads.
    fn busy_wait(&self) -> std::time::Duration {
        std::time::Duration::ZERO
    }
}

impl Connector for FakeMouse {
    fn connect(&mut self) -> Result<Connection, MouseError> {
        let device = self.device();
        let s = self.state();
        if s.unplugged {
            return Err(MouseError::NotFound);
        }
        if s.no_access {
            return Err(MouseError::NoAccess(device));
        }
        drop(s);
        Ok(Connection {
            transport: Box::new(FakeTransport {
                mouse: self.clone(),
                pending: [0; REPORT_LEN],
                busy_left: 0,
            }),
            device,
        })
    }
}
