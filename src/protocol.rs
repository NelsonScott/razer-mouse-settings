//! The Razer 90-byte report, as the Basilisk V2 (USB 1532:0085) speaks it.
//!
//! Pure: builds requests and parses replies, touches no device. Layout:
//! byte 1 = transaction id 0x1F, byte 5 = data size, byte 6 = class,
//! byte 7 = command, args from byte 8, byte 88 = XOR of bytes 2..=87.
//! In a reply byte 0 is the status (2 = ok).
//!
//! The command table follows OpenRazer's documentation of the protocol;
//! every reply format here was checked against a real Basilisk V2.
//!
//! Only the commands in [`Cmd`] can be built. Writes are limited to set
//! levels (04/06), set DPI (04/05) and set report rate (00/05). There is
//! deliberately no class 05 write: creating, deleting or switching profiles
//! is unverified on this mouse.

pub const REPORT_LEN: usize = 90;
/// Report id 0 plus the 90-byte report.
pub const FEATURE_LEN: usize = REPORT_LEN + 1;
pub const TRANSACTION_ID: u8 = 0x1F;
pub const STATUS_OK: u8 = 2;
/// The mouse has not finished the request yet: read the reply again.
pub const STATUS_BUSY: u8 = 1;

/// `_IOC(_IOC_READ | _IOC_WRITE, 'H', nr, len)`.
pub const fn hid_ioc(nr: u32, len: u32) -> u32 {
    (3 << 30) | (len << 16) | ((b'H' as u32) << 8) | nr
}
pub const HIDIOCSFEATURE_91: u32 = hid_ioc(0x06, FEATURE_LEN as u32);
pub const HIDIOCGFEATURE_91: u32 = hid_ioc(0x07, FEATURE_LEN as u32);

pub const DPI_STEP: u16 = 50;
pub const DPI_MIN: u16 = 100;
pub const DPI_MAX: u16 = 20000;
pub const MAX_LEVELS: usize = 5;
pub const PROFILE_SLOTS: u8 = 5;

pub const FACTORY_LEVELS: [u16; 5] = [800, 1800, 4000, 9000, 20000];
pub const FACTORY_ACTIVE: u8 = 2;

/// Every command this app can send. Nothing else can be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Cmd {
    GetDpi,
    GetLevels,
    GetRate,
    GetProfileSlots,
    GetProfileCount,
    GetProfileList,
    GetActiveProfile,
    SetLevels,
    SetDpi,
    SetRate,
}

impl Cmd {
    pub const ALL: [Cmd; 10] = [
        Cmd::GetDpi,
        Cmd::GetLevels,
        Cmd::GetRate,
        Cmd::GetProfileSlots,
        Cmd::GetProfileCount,
        Cmd::GetProfileList,
        Cmd::GetActiveProfile,
        Cmd::SetLevels,
        Cmd::SetDpi,
        Cmd::SetRate,
    ];

    /// (class, command, data size)
    pub const fn wire(self) -> (u8, u8, u8) {
        match self {
            Cmd::GetDpi => (0x04, 0x85, 0x07),
            Cmd::GetLevels => (0x04, 0x86, 0x26),
            Cmd::GetRate => (0x00, 0x85, 0x01),
            Cmd::GetProfileSlots => (0x05, 0x8a, 0x02),
            Cmd::GetProfileCount => (0x05, 0x80, 0x01),
            Cmd::GetProfileList => (0x05, 0x81, 0x06),
            Cmd::GetActiveProfile => (0x05, 0x84, 0x01),
            Cmd::SetLevels => (0x04, 0x06, 0x26),
            Cmd::SetDpi => (0x04, 0x05, 0x07),
            Cmd::SetRate => (0x00, 0x05, 0x01),
        }
    }

    pub const fn is_write(self) -> bool {
        matches!(self, Cmd::SetLevels | Cmd::SetDpi | Cmd::SetRate)
    }

    pub fn from_wire(class: u8, id: u8) -> Option<Cmd> {
        Cmd::ALL.into_iter().find(|c| {
            let (cl, i, _) = c.wire();
            cl == class && i == id
        })
    }
}

pub type Report = [u8; REPORT_LEN];

pub fn crc(r: &Report) -> u8 {
    r[2..88].iter().fold(0, |x, b| x ^ b)
}

pub fn build(cmd: Cmd, args: &[u8]) -> Report {
    assert!(args.len() <= 80, "args overflow the report");
    let (class, id, size) = cmd.wire();
    let mut r = [0u8; REPORT_LEN];
    r[1] = TRANSACTION_ID;
    r[5] = size;
    r[6] = class;
    r[7] = id;
    r[8..8 + args.len()].copy_from_slice(args);
    r[88] = crc(&r);
    r
}

fn hi(d: u16) -> u8 {
    (d >> 8) as u8
}
fn lo(d: u16) -> u8 {
    (d & 0xFF) as u8
}

pub fn get_dpi(profile: u8) -> Report {
    build(Cmd::GetDpi, &[profile])
}
pub fn get_levels(profile: u8) -> Report {
    build(Cmd::GetLevels, &[profile])
}
pub fn get_rate() -> Report {
    build(Cmd::GetRate, &[])
}
pub fn get_profile_slots() -> Report {
    build(Cmd::GetProfileSlots, &[])
}
pub fn get_profile_count() -> Report {
    build(Cmd::GetProfileCount, &[])
}
pub fn get_profile_list() -> Report {
    build(Cmd::GetProfileList, &[])
}
pub fn get_active_profile() -> Report {
    build(Cmd::GetActiveProfile, &[])
}

/// 04/06: args [profile, active, count, then per level n, x hi, x lo, y hi, y lo, 0, 0].
pub fn set_levels(profile: u8, active: u8, levels: &[u16]) -> Report {
    assert!(!levels.is_empty() && levels.len() <= MAX_LEVELS);
    let mut args = vec![profile, active, levels.len() as u8];
    for (i, &d) in levels.iter().enumerate() {
        args.extend_from_slice(&[(i + 1) as u8, hi(d), lo(d), hi(d), lo(d), 0, 0]);
    }
    build(Cmd::SetLevels, &args)
}

/// 04/05: args [profile, x hi, x lo, y hi, y lo, 0, 0].
pub fn set_dpi(profile: u8, dpi: u16) -> Report {
    build(
        Cmd::SetDpi,
        &[profile, hi(dpi), lo(dpi), hi(dpi), lo(dpi), 0, 0],
    )
}

pub fn set_rate(rate: Rate) -> Report {
    build(Cmd::SetRate, &[rate.code()])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rate {
    Hz125,
    Hz500,
    Hz1000,
}

impl Rate {
    pub const ALL: [Rate; 3] = [Rate::Hz125, Rate::Hz500, Rate::Hz1000];
    pub const fn code(self) -> u8 {
        match self {
            Rate::Hz125 => 0x08,
            Rate::Hz500 => 0x02,
            Rate::Hz1000 => 0x01,
        }
    }
    pub fn from_code(c: u8) -> Option<Rate> {
        Rate::ALL.into_iter().find(|r| r.code() == c)
    }
    pub const fn hz(self) -> u16 {
        match self {
            Rate::Hz125 => 125,
            Rate::Hz500 => 500,
            Rate::Hz1000 => 1000,
        }
    }
}

/// A reply, checked against the request it answers.
#[derive(Debug, Clone)]
pub struct Reply {
    pub raw: Report,
}

impl Reply {
    pub fn status(&self) -> u8 {
        self.raw[0]
    }
    pub fn class(&self) -> u8 {
        self.raw[6]
    }
    pub fn id(&self) -> u8 {
        self.raw[7]
    }
    /// Data bytes from byte 8.
    pub fn data(&self) -> &[u8] {
        &self.raw[8..88]
    }
    /// The reply belongs to `req`: same transaction id, class and command,
    /// the same data size (except 05/81, which a real Basilisk V2 answers
    /// with size 02 to a size 06 request), and for the per-profile reads the
    /// same profile byte. (Another program talking to the mouse can
    /// interleave replies.)
    pub fn answers(&self, req: &Report) -> bool {
        let same = |i: usize| self.raw[i] == req[i];
        if !(same(1) && same(6) && same(7)) {
            return false;
        }
        match Cmd::from_wire(req[6], req[7]) {
            Some(Cmd::GetDpi | Cmd::GetLevels) => same(5) && same(8),
            Some(Cmd::GetProfileList) => true,
            _ => same(5),
        }
    }
}

/// 04/85 reply: profile, x hi, x lo, y hi, y lo. Returns the X DPI.
pub fn parse_dpi(r: &Reply) -> u16 {
    let d = r.data();
    u16::from(d[1]) << 8 | u16::from(d[2])
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Levels {
    /// 1-based.
    pub active: u8,
    pub dpis: Vec<u16>,
}

/// 04/86 reply: profile, active, count, then 7 bytes per level. None when
/// the count is not 1 to 5 (a garbled reply). The DPI values are not
/// range-checked here: `stages::plan` refuses to write any it cannot.
pub fn parse_levels(r: &Reply) -> Option<Levels> {
    let d = r.data();
    let count = usize::from(d[2]);
    if !(1..=MAX_LEVELS).contains(&count) {
        return None;
    }
    let dpis = (0..count)
        .map(|i| {
            let o = 3 + i * 7;
            u16::from(d[o + 1]) << 8 | u16::from(d[o + 2])
        })
        .collect();
    Some(Levels { active: d[1], dpis })
}

pub fn parse_rate(r: &Reply) -> Option<Rate> {
    Rate::from_code(r.data()[0])
}

/// 05/81 reply: slot count, then the numbers of the profiles that exist.
pub fn parse_profile_list(r: &Reply, count: u8) -> Vec<u8> {
    let d = r.data();
    let mut v: Vec<u8> = d[1..1 + usize::from(count).min(PROFILE_SLOTS as usize)]
        .iter()
        .copied()
        .filter(|p| (1..=PROFILE_SLOTS).contains(p))
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

pub fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xor_2_87(r: &Report) -> u8 {
        let mut x = 0u8;
        for b in &r[2..=87] {
            x ^= b;
        }
        x
    }

    #[test]
    fn set_levels_known_bytes() {
        let r = set_levels(1, 3, &[800, 1200, 1600, 2400, 3200]);
        assert_eq!(r.len(), 90);
        assert_eq!(r[1], 0x1F);
        assert_eq!(r[5..8], [0x26, 0x04, 0x06]);
        assert_eq!(r[8..11], [0x01, 0x03, 0x05]);
        assert_eq!(r[11..16], [0x01, 0x03, 0x20, 0x03, 0x20]);
        assert_eq!(r[25..30], [0x03, 0x06, 0x40, 0x06, 0x40]);
        assert_eq!(r[39..44], [0x05, 0x0C, 0x80, 0x0C, 0x80]);
        assert_eq!(r[88], xor_2_87(&r));
        assert_eq!(r[89], 0);
    }

    #[test]
    fn set_dpi_known_bytes() {
        let d = set_dpi(1, 1600);
        assert_eq!(d[5..8], [0x07, 0x04, 0x05]);
        assert_eq!(d[8..15], [1, 0x06, 0x40, 0x06, 0x40, 0, 0]);
        assert_eq!(d[88], xor_2_87(&d));
    }

    #[test]
    fn set_rate_bytes() {
        let r = set_rate(Rate::Hz500);
        assert_eq!(r[5..9], [0x01, 0x00, 0x05, 0x02]);
        assert_eq!(r[88], xor_2_87(&r));
    }

    #[test]
    fn read_requests_match_table() {
        assert_eq!(get_dpi(1)[5..9], [0x07, 0x04, 0x85, 0x01]);
        assert_eq!(get_levels(1)[5..9], [0x26, 0x04, 0x86, 0x01]);
        assert_eq!(get_rate()[5..8], [0x01, 0x00, 0x85]);
        assert_eq!(get_profile_slots()[5..8], [0x02, 0x05, 0x8a]);
        assert_eq!(get_profile_count()[5..8], [0x01, 0x05, 0x80]);
        assert_eq!(get_profile_list()[5..8], [0x06, 0x05, 0x81]);
        assert_eq!(get_active_profile()[5..8], [0x01, 0x05, 0x84]);
    }

    #[test]
    fn ioctl_numbers() {
        assert_eq!(HIDIOCSFEATURE_91, 0xC05B4806);
        assert_eq!(HIDIOCGFEATURE_91, 0xC05B4807);
    }

    #[test]
    fn only_three_writes_and_no_class_05_write() {
        let writes: Vec<_> = Cmd::ALL.into_iter().filter(|c| c.is_write()).collect();
        assert_eq!(writes, [Cmd::SetLevels, Cmd::SetDpi, Cmd::SetRate]);
        for c in Cmd::ALL {
            let (class, id, _) = c.wire();
            if class == 0x05 {
                assert!(id >= 0x80 && !c.is_write(), "{c:?} must be a read");
            }
            // Razer convention: reads have the high bit set.
            assert_eq!(id & 0x80 == 0, c.is_write(), "{c:?}");
        }
    }

    /// The reply bytes read from the real mouse on 2026-12-02.
    fn real_reply(hexs: &str) -> Reply {
        let mut raw = [0u8; REPORT_LEN];
        for (i, b) in hexs.split_whitespace().enumerate() {
            raw[i] = u8::from_str_radix(b, 16).unwrap();
        }
        Reply { raw }
    }

    #[test]
    fn parses_real_replies() {
        let dpi = real_reply("02 1f 00 00 00 07 04 85 01 0c 80 0c 80 00 00");
        assert_eq!(parse_dpi(&dpi), 3200);
        let lv = real_reply(
            "02 1f 00 00 00 26 04 86 01 05 05 01 03 20 03 20 00 00 02 04 b0 04 b0 00 00 \
             03 06 40 06 40 00 00 04 09 60 09 60 00 00 05 0c 80 0c 80 00 00",
        );
        assert_eq!(
            parse_levels(&lv),
            Some(Levels {
                active: 5,
                dpis: vec![800, 1200, 1600, 2400, 3200]
            })
        );
        // The reply matches its request, and not another profile's or
        // another command's.
        assert!(dpi.answers(&get_dpi(1)));
        assert!(!dpi.answers(&get_dpi(2)));
        assert!(!dpi.answers(&get_levels(1)));
        assert!(lv.answers(&get_levels(1)));
        let rate = real_reply("02 1f 00 00 00 01 00 85 01");
        assert!(rate.answers(&get_rate()));
        let mut other_tid = get_rate();
        other_tid[1] = 0xFF;
        assert!(!rate.answers(&other_tid));
        assert_eq!(parse_rate(&rate), Some(Rate::Hz1000));
        let list = real_reply("02 1f 00 00 00 02 05 81 05 01");
        assert_eq!(parse_profile_list(&list, 1), vec![1]);
        // The real mouse answers 05/81 with size 02 to a size 06 request.
        assert!(list.answers(&get_profile_list()));
        let mut size = rate.clone();
        size.raw[5] = 0x02;
        assert!(!size.answers(&get_rate()));
    }

    #[test]
    fn garbled_level_count_is_rejected() {
        let lv = real_reply("02 1f 00 00 00 26 04 86 01 01 09");
        assert_eq!(parse_levels(&lv), None);
        let empty = real_reply("02 1f 00 00 00 26 04 86 01 00 00");
        assert_eq!(parse_levels(&empty), None);
    }
}
