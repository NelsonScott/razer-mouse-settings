//! The mouse as a whole: one place that sends reports, so the command
//! whitelist and the read-only guard cannot be bypassed.

use std::fmt;
use std::io;
use std::time::Duration;

use crate::protocol::{self as p, Cmd, Rate, Reply, Report};

/// Sends one 90-byte report and returns the 90-byte reply.
pub trait Transport: Send {
    fn exchange(&mut self, req: &Report) -> io::Result<Report>;
    /// Reads the reply to the last request again, without sending anything
    /// (after a busy answer).
    fn reread(&mut self) -> io::Result<Report>;
    /// How long to wait before the first reread of a busy reply (the n-th
    /// reread waits n times this). A real mouse needs the time; the fake
    /// answers at once, which keeps the tests free of sleeps.
    fn busy_wait(&self) -> Duration {
        BUSY_WAIT
    }
}

/// Which mouse a connection talks to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub product_id: u16,
    /// "Razer Basilisk V2".
    pub name: String,
    /// "/dev/hidraw2".
    pub node: String,
    /// In `models::TESTED`. Untested models are never written to.
    pub tested: bool,
    /// Razer mice found; this one is the first tested one, else the first.
    pub count: usize,
}

pub struct Connection {
    pub transport: Box<dyn Transport>,
    pub device: DeviceInfo,
}

/// Finds and opens the mouse. Called again after every failure.
pub trait Connector: Send {
    fn connect(&mut self) -> Result<Connection, MouseError>;
}

#[derive(Debug)]
pub enum MouseError {
    /// No Razer mouse is plugged in.
    NotFound,
    /// The node exists but could not be opened (udev rule missing).
    NoAccess(DeviceInfo),
    /// The node went away or the ioctl failed.
    Io(io::Error),
    /// The mouse answered with a status other than 2.
    Refused { cmd: Cmd, status: u8 },
    /// The mouse stayed busy after every retry.
    Busy(Cmd),
    /// The reply did not answer the request.
    Garbled(Cmd),
    /// A write was asked for in read-only mode. Nothing was sent.
    ReadOnly,
    /// A report outside the whitelist. Nothing was sent.
    Forbidden(u8, u8),
    /// A value this app will not send (out of range). Nothing was sent.
    Invalid(String),
}

impl fmt::Display for MouseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MouseError::NotFound => write!(f, "no Razer mouse found"),
            MouseError::NoAccess(d) => write!(f, "no access to {}", d.node),
            MouseError::Io(e) => write!(f, "{e}"),
            MouseError::Refused { cmd, status } => write!(f, "{cmd:?} refused (status {status})"),
            MouseError::Busy(cmd) => write!(f, "{cmd:?}: the mouse stayed busy"),
            MouseError::Garbled(cmd) => write!(f, "{cmd:?}: reply did not match"),
            MouseError::ReadOnly => write!(f, "read-only mode"),
            MouseError::Forbidden(c, i) => write!(f, "{c:02x}/{i:02x} is not allowed"),
            MouseError::Invalid(why) => write!(f, "not sent: {why}"),
        }
    }
}

impl std::error::Error for MouseError {}

impl MouseError {
    /// The device is gone: drop it and look for it again. Anything else
    /// (a refused, busy or garbled reply) means the mouse is still there.
    pub fn is_disconnect(&self) -> bool {
        matches!(self, MouseError::Io(_) | MouseError::NotFound)
    }
}

/// What the mouse says, all in one read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MouseState {
    pub device: DeviceInfo,
    /// The profile used for reads and writes (the active one).
    pub profile: u8,
    /// False when the mouse would not say which profile is active: the
    /// reads used profile 1 and nothing may be written.
    pub profile_known: bool,
    pub current_dpi: u16,
    /// The active level stored with the levels, 1-based.
    pub stored_active: u8,
    pub levels: Vec<u16>,
    pub rate: Option<Rate>,
    pub slots: u8,
    /// Profile numbers that exist, sorted.
    pub profiles: Vec<u8>,
}

impl MouseState {
    /// The level to highlight: the stored active level if its DPI is the
    /// current DPI, else the first level with the current DPI (the DPI
    /// button on the mouse was pressed), else none.
    pub fn shown_level(&self) -> Option<u8> {
        let a = usize::from(self.stored_active);
        if a >= 1 && self.levels.get(a - 1) == Some(&self.current_dpi) {
            return Some(self.stored_active);
        }
        self.levels
            .iter()
            .position(|&d| d == self.current_dpi)
            .map(|i| (i + 1) as u8)
    }

    pub fn level_dpi(&self, level: u8) -> Option<u16> {
        self.levels.get(usize::from(level).checked_sub(1)?).copied()
    }

    /// Writes are allowed: a tested model whose active profile is known.
    pub fn writable(&self) -> bool {
        self.device.tested && self.profile_known
    }
}

/// How often and how long to wait for a busy mouse.
const BUSY_RETRIES: u32 = 5;
const BUSY_WAIT: Duration = Duration::from_millis(30);

pub struct Mouse {
    t: Box<dyn Transport>,
    device: DeviceInfo,
    read_only: bool,
    /// Pause after writes before reading back.
    settle: Duration,
}

impl Mouse {
    /// An untested model is always read-only.
    pub fn new(conn: Connection, read_only: bool, settle: Duration) -> Mouse {
        let read_only = read_only || !conn.device.tested;
        Mouse {
            t: conn.transport,
            device: conn.device,
            read_only,
            settle,
        }
    }

    pub fn device(&self) -> &DeviceInfo {
        &self.device
    }

    /// Sends one report through the whitelist and the read-only guard and
    /// returns the raw reply, rereading while the mouse says busy.
    fn send(&mut self, req: &Report) -> Result<(Cmd, Reply), MouseError> {
        let Some(cmd) = Cmd::from_wire(req[6], req[7]) else {
            return Err(MouseError::Forbidden(req[6], req[7]));
        };
        if cmd.is_write() && self.read_only {
            log::warn!("read-only: not sending {cmd:?}");
            return Err(MouseError::ReadOnly);
        }
        let mut raw = self.t.exchange(req).map_err(MouseError::Io)?;
        let mut tries = 0;
        while raw[0] == p::STATUS_BUSY && tries < BUSY_RETRIES {
            tries += 1;
            let wait = self.t.busy_wait() * tries;
            if !wait.is_zero() {
                std::thread::sleep(wait);
            }
            raw = self.t.reread().map_err(MouseError::Io)?;
        }
        let reply = Reply { raw };
        log::debug!(
            "{cmd:?} [{}] -> status {} [{}]{}",
            p::hex(&req[8..8 + usize::from(req[5])]),
            reply.status(),
            p::hex(&reply.data()[..8]),
            if tries > 0 {
                format!(" after {tries} busy")
            } else {
                String::new()
            }
        );
        Ok((cmd, reply))
    }

    /// The only function that sends anything, apart from `report`.
    fn ask(&mut self, req: Report) -> Result<Reply, MouseError> {
        let (cmd, reply) = self.send(&req)?;
        match reply.status() {
            p::STATUS_OK if reply.answers(&req) => Ok(reply),
            p::STATUS_OK => Err(MouseError::Garbled(cmd)),
            p::STATUS_BUSY => Err(MouseError::Busy(cmd)),
            status => Err(MouseError::Refused { cmd, status }),
        }
    }

    /// The active profile, or None when the mouse will not say. Slots and
    /// the profile list are best effort (they are only shown).
    fn read_profiles(&mut self) -> Result<(Option<u8>, u8, Vec<u8>), MouseError> {
        fn soft<T>(r: Result<T, MouseError>, d: T) -> Result<T, MouseError> {
            match r {
                Err(e) if e.is_disconnect() => Err(e),
                Err(e) => {
                    log::warn!("profile read: {e}");
                    Ok(d)
                }
                Ok(v) => Ok(v),
            }
        }
        let active = soft(
            self.ask(p::get_active_profile()).map(|r| Some(r.data()[0])),
            None,
        )?
        .filter(|a| (1..=p::PROFILE_SLOTS).contains(a));
        let slots = soft(
            self.ask(p::get_profile_slots()).map(|r| r.data()[0]),
            p::PROFILE_SLOTS,
        )?
        .clamp(1, p::PROFILE_SLOTS);
        let count = soft(self.ask(p::get_profile_count()).map(|r| r.data()[0]), 1)?;
        let shown = active.unwrap_or(1);
        let mut list = soft(
            self.ask(p::get_profile_list())
                .map(|r| p::parse_profile_list(&r, count)),
            vec![shown],
        )?;
        if !list.contains(&shown) {
            list.push(shown);
            list.sort_unstable();
        }
        Ok((active, slots, list))
    }

    pub fn read_state(&mut self) -> Result<MouseState, MouseError> {
        let (active, slots, profiles) = self.read_profiles()?;
        if active.is_none() {
            log::warn!("the active profile is unknown: showing profile 1, writing nothing");
        }
        let profile = active.unwrap_or(1);
        let current_dpi = p::parse_dpi(&self.ask(p::get_dpi(profile))?);
        let levels = p::parse_levels(&self.ask(p::get_levels(profile))?)
            .ok_or(MouseError::Garbled(Cmd::GetLevels))?;
        let rate = p::parse_rate(&self.ask(p::get_rate())?);
        Ok(MouseState {
            device: self.device.clone(),
            profile,
            profile_known: active.is_some(),
            current_dpi,
            stored_active: levels.active,
            levels: levels.dpis,
            rate,
            slots,
            profiles,
        })
    }

    pub fn read_current_dpi(&mut self, profile: u8) -> Result<u16, MouseError> {
        Ok(p::parse_dpi(&self.ask(p::get_dpi(profile))?))
    }

    /// Set levels (1 to 5 stages), then set DPI. `dpi` is the active stage's
    /// DPI, or the current DPI when it matches no stage. Values out of range
    /// are refused before anything is sent.
    pub fn apply_levels(
        &mut self,
        profile: u8,
        active: u8,
        levels: &[u16],
        dpi: u16,
    ) -> Result<(), MouseError> {
        if !(1..=p::MAX_LEVELS).contains(&levels.len()) {
            return Err(MouseError::Invalid(format!("{} stages", levels.len())));
        }
        if !(1..=levels.len()).contains(&usize::from(active)) {
            return Err(MouseError::Invalid(format!("active stage {active}")));
        }
        if let Some(d) = levels.iter().chain([&dpi]).find(|d| !dpi_ok(**d)) {
            return Err(MouseError::Invalid(format!("{d} DPI")));
        }
        self.ask(p::set_levels(profile, active, levels))?;
        self.ask(p::set_dpi(profile, dpi))?;
        std::thread::sleep(self.settle);
        Ok(())
    }

    /// Set DPI only: the current DPI, which matches no saved stage.
    pub fn set_dpi(&mut self, profile: u8, dpi: u16) -> Result<(), MouseError> {
        if !dpi_ok(dpi) {
            return Err(MouseError::Invalid(format!("{dpi} DPI")));
        }
        self.ask(p::set_dpi(profile, dpi))?;
        std::thread::sleep(self.settle);
        Ok(())
    }

    pub fn set_rate(&mut self, rate: Rate) -> Result<(), MouseError> {
        self.ask(p::set_rate(rate))?;
        std::thread::sleep(self.settle);
        Ok(())
    }

    /// Every read once, with the raw replies whatever they say: for a bug
    /// report about a model that is not tested yet. Sends no write.
    pub fn report(&mut self) -> String {
        let d = &self.device;
        let mut out = format!(
            "{} {}\ndevice: {} (USB 1532:{:04x}) at {}, tested: {}\n",
            env!("CARGO_PKG_NAME"),
            env!("CARGO_PKG_VERSION"),
            d.name,
            d.product_id,
            d.node,
            if d.tested { "yes" } else { "no" },
        );
        let reads = [
            p::get_active_profile(),
            p::get_profile_slots(),
            p::get_profile_count(),
            p::get_profile_list(),
            p::get_dpi(1),
            p::get_levels(1),
            p::get_rate(),
        ];
        for req in reads {
            let args = p::hex(&req[5..8 + usize::from(req[5])]);
            let line = match self.send(&req) {
                Ok((cmd, r)) => format!(
                    "{cmd:?} [{args}] -> status {} [{}]",
                    r.status(),
                    p::hex(&r.raw[1..8 + usize::from(r.raw[5]).min(80)])
                ),
                Err(e) => format!("[{args}] -> error: {e}"),
            };
            out.push_str(&line);
            out.push('\n');
        }
        out
    }

    /// Sends a raw report through the whitelist. Only for tests that prove
    /// the whitelist holds.
    #[doc(hidden)]
    pub fn ask_raw_for_test(&mut self, req: Report) -> Result<Reply, MouseError> {
        self.ask(req)
    }
}

fn dpi_ok(d: u16) -> bool {
    (p::DPI_MIN..=p::DPI_MAX).contains(&d)
}
