//! One thread owns the mouse. Requests run strictly in order; every request
//! gets exactly one [`Event`] back, so the UI can count what is in flight.

use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use crate::device::{Connector, DeviceInfo, Mouse, MouseError, MouseState};
use crate::protocol::Rate;
use crate::stages::{self, Change};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// Full read.
    Refresh,
    /// Cheap check of the current DPI; full read only if it changed.
    Poll,
    /// A change to the saved speeds: set levels, then set DPI.
    Stages(Change),
    /// Set DPI only, while the current DPI matches no saved speed.
    SetDpi(u16),
    SetRate(Rate),
    /// Every read once, raw, for a bug report. Sends no write.
    Report,
}

impl Request {
    pub fn is_write(&self) -> bool {
        matches!(
            self,
            Request::Stages(_) | Request::SetDpi(_) | Request::SetRate(_)
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// What the mouse says now, after the request. `error` is set when a
    /// write was refused or not sent.
    State {
        state: MouseState,
        error: Option<String>,
        after_write: bool,
    },
    /// Poll found nothing new.
    Unchanged,
    /// No Razer mouse is plugged into this computer.
    Absent,
    /// The node exists but cannot be opened (udev rule missing).
    NoAccess(DeviceInfo),
    /// The mouse is there but a read failed (refused, busy, garbled). The
    /// worker keeps trying; this is not "unplugged".
    Unreadable {
        device: DeviceInfo,
        message: String,
        after_write: bool,
    },
    /// The text for "Copy report", or None when no mouse could be opened.
    Report(Option<String>),
}

pub const REFUSED: &str = "The mouse refused that change.";
pub const READ_ONLY: &str = "Read-only mode: nothing was sent to the mouse.";
pub const GARBLED: &str = "The mouse gave an unexpected answer. Try again.";
pub const BUSY: &str = "The mouse was busy. Try again.";
pub const OUT_OF_RANGE: &str = "That speed is outside 100 to 20,000, so nothing was sent.";
pub const UNTESTED: &str = "This model is not tested yet, so nothing was sent to it.";
pub const NO_PROFILE: &str = "The mouse did not say which profile is active, so nothing was sent.";
/// Set levels was answered OK, but the readback shows other stages (four
/// was checked on a real Basilisk V2; fewer than four is unverified).
pub const NOT_ACCEPTED: &str = "The mouse did not accept that.";
/// A read failed but the mouse is still there.
pub const UNREADABLE: &str = "Could not read the mouse. Trying again.";

/// After this many failed requests in a row the node is closed and opened
/// again (it may have been replaced).
const REOPEN_AFTER: u32 = 3;

struct Worker {
    connector: Box<dyn Connector>,
    mouse: Option<Mouse>,
    last: Option<MouseState>,
    read_only: bool,
    settle: Duration,
    failures: u32,
}

pub struct Handle {
    pub tx: mpsc::Sender<Request>,
    pub rx: async_channel::Receiver<Event>,
}

pub fn spawn(connector: Box<dyn Connector>, read_only: bool, settle: Duration) -> Handle {
    let (tx, req_rx) = mpsc::channel::<Request>();
    let (ev_tx, rx) = async_channel::unbounded();
    let mut w = Worker {
        connector,
        mouse: None,
        last: None,
        read_only,
        settle,
        failures: 0,
    };
    thread::Builder::new()
        .name("mouse-io".into())
        .spawn(move || {
            while let Ok(req) = req_rx.recv() {
                let ev = w.handle(req);
                if ev_tx.send_blocking(ev).is_err() {
                    break;
                }
            }
        })
        .expect("spawn mouse-io thread");
    Handle { tx, rx }
}

/// The message for a write that failed without losing the mouse.
fn write_error(e: &MouseError) -> String {
    match e {
        MouseError::Refused { cmd, status } => {
            log::warn!("{cmd:?} refused with status {status}");
            REFUSED.into()
        }
        MouseError::ReadOnly => READ_ONLY.into(),
        MouseError::Busy(_) => BUSY.into(),
        MouseError::Invalid(why) => {
            log::warn!("not sent: {why}");
            OUT_OF_RANGE.into()
        }
        e => {
            log::warn!("write: {e}");
            GARBLED.into()
        }
    }
}

impl Worker {
    /// Opens the mouse if needed; the event to answer with if that fails.
    fn connect(&mut self) -> Option<Event> {
        if self.mouse.is_some() {
            return None;
        }
        self.last = None;
        match self.connector.connect() {
            Ok(conn) => {
                self.mouse = Some(Mouse::new(conn, self.read_only, self.settle));
                None
            }
            Err(MouseError::NoAccess(device)) => Some(Event::NoAccess(device)),
            Err(e) => {
                if !matches!(e, MouseError::NotFound) {
                    log::warn!("connect: {e}");
                }
                Some(Event::Absent)
            }
        }
    }

    fn handle(&mut self, req: Request) -> Event {
        if let Some(ev) = self.connect() {
            return match req {
                Request::Report => Event::Report(None),
                _ => ev,
            };
        }
        if req == Request::Report {
            return Event::Report(Some(self.mouse().report()));
        }
        let res = match (&req, self.last.is_none()) {
            (Request::Poll, false) => self.poll(),
            (Request::Poll | Request::Refresh, _) => self.read(None, false),
            _ => self.write(&req),
        };
        match res {
            Ok(ev) => {
                self.failures = 0;
                ev
            }
            Err(e) if e.is_disconnect() => {
                log::info!("{req:?}: {e}; looking for the mouse again");
                self.mouse = None;
                self.last = None;
                self.failures = 0;
                Event::Absent
            }
            Err(e) => {
                // Refused, busy or garbled: the mouse is still there.
                log::warn!("{req:?}: {e}");
                let device = self.mouse().device().clone();
                self.failures += 1;
                if self.failures >= REOPEN_AFTER {
                    log::info!("{} failures in a row: reopening", self.failures);
                    self.mouse = None;
                    self.failures = 0;
                }
                let message = match (req.is_write(), &e) {
                    (true, MouseError::Busy(_)) => BUSY.into(),
                    _ => UNREADABLE.into(),
                };
                Event::Unreadable {
                    device,
                    message,
                    after_write: req.is_write(),
                }
            }
        }
    }

    fn mouse(&mut self) -> &mut Mouse {
        self.mouse.as_mut().expect("connected")
    }

    fn read(&mut self, error: Option<String>, after_write: bool) -> Result<Event, MouseError> {
        let state = self.mouse().read_state()?;
        self.last = Some(state.clone());
        Ok(Event::State {
            state,
            error,
            after_write,
        })
    }

    fn poll(&mut self) -> Result<Event, MouseError> {
        let last = self.last.clone().expect("polled with state");
        let dpi = self.mouse().read_current_dpi(last.profile)?;
        if dpi == last.current_dpi {
            Ok(Event::Unchanged)
        } else {
            self.read(None, false)
        }
    }

    /// Unchanged state plus a message: nothing was sent.
    fn not_sent(last: MouseState, why: &str) -> Event {
        Event::State {
            state: last,
            error: Some(why.into()),
            after_write: true,
        }
    }

    fn write(&mut self, req: &Request) -> Result<Event, MouseError> {
        if self.last.is_none() {
            self.read(None, false)?;
        }
        let last = self.last.clone().expect("state read");
        if !last.device.tested {
            return Ok(Self::not_sent(last, UNTESTED));
        }
        if !last.profile_known {
            return Ok(Self::not_sent(last, NO_PROFILE));
        }
        let profile = last.profile;
        // The stages the mouse should have afterwards, to check the readback.
        let mut expect = None;
        let result = match req {
            Request::Stages(change) => match stages::plan(&last, change) {
                Ok(plan) => {
                    expect = Some(plan.levels.clone());
                    self.mouse()
                        .apply_levels(profile, plan.active, &plan.levels, plan.dpi)
                }
                Err(skip) => {
                    log::info!("nothing to send for {change:?}: {skip:?}");
                    return Ok(match skip.message() {
                        Some(m) => Self::not_sent(last, m),
                        None => Event::State {
                            state: last,
                            error: None,
                            after_write: true,
                        },
                    });
                }
            },
            Request::SetDpi(dpi) => self.mouse().set_dpi(profile, *dpi),
            Request::SetRate(rate) => self.mouse().set_rate(*rate),
            Request::Refresh | Request::Poll | Request::Report => unreachable!("not a write"),
        };
        let error = match result {
            Ok(()) => None,
            Err(e) if e.is_disconnect() => return Err(e),
            Err(e) => Some(write_error(&e)),
        };
        let ev = match self.read(error.clone(), true) {
            Ok(ev) => ev,
            // The write's own message says more than "could not read".
            Err(e) if !e.is_disconnect() && error.is_some() => {
                log::warn!("readback: {e}");
                return Ok(Event::Unreadable {
                    device: last.device,
                    message: error.unwrap_or_default(),
                    after_write: true,
                });
            }
            Err(e) => return Err(e),
        };
        match (ev, expect) {
            (
                Event::State {
                    state,
                    error: None,
                    after_write,
                },
                Some(levels),
            ) if state.levels != levels => {
                log::warn!("sent stages {levels:?}, the mouse has {:?}", state.levels);
                Ok(Event::State {
                    state,
                    error: Some(NOT_ACCEPTED.to_string()),
                    after_write,
                })
            }
            (ev, _) => Ok(ev),
        }
    }
}
