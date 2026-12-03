//! The real mouse over Linux hidraw feature reports (no driver needed).

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::device::{Connection, Connector, DeviceInfo, MouseError, Transport};
use crate::models;
use crate::protocol::{Report, FEATURE_LEN, HIDIOCGFEATURE_91, HIDIOCSFEATURE_91, REPORT_LEN};

/// One Razer mouse: the hidraw node of its USB interface 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub node: PathBuf,
    pub product_id: u16,
    pub name: String,
}

/// `HID_ID=0003:00001532:00000085` -> Some(0x0085) for a Razer USB device.
fn razer_product(uevent: &str) -> Option<u16> {
    let id = uevent
        .lines()
        .find_map(|l| l.trim().strip_prefix("HID_ID="))?;
    let mut parts = id.split(':');
    let bus = u32::from_str_radix(parts.next()?, 16).ok()?;
    let vendor = u32::from_str_radix(parts.next()?, 16).ok()?;
    let product = u32::from_str_radix(parts.next()?, 16).ok()?;
    (bus == 0x0003 && vendor == u32::from(models::RAZER_VENDOR))
        .then(|| u16::try_from(product).ok())
        .flatten()
}

/// `hidraw12` -> 12, so hidraw10 sorts after hidraw9.
fn node_number(name: &str) -> Option<u32> {
    name.strip_prefix("hidraw")?.parse().ok()
}

/// Every Razer mouse's interface 0 node: Razer USB (`HID_ID`), `:1.0/` in
/// the resolved sysfs path and, where sysfs says, a mouse interface
/// (`bInterfaceProtocol` 02; Razer keyboards say 01). Tested models first,
/// then by node number. `class_dir` is normally `/sys/class/hidraw`.
pub fn find_mice(class_dir: &Path, dev_dir: &Path) -> Vec<Found> {
    let Ok(entries) = fs::read_dir(class_dir) else {
        return Vec::new();
    };
    let mut names: Vec<(u32, String)> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            Some((node_number(&n)?, n))
        })
        .collect();
    names.sort();
    let mut found: Vec<Found> = names
        .into_iter()
        .filter_map(|(_, name)| {
            let dev = class_dir.join(&name).join("device");
            let uevent = fs::read_to_string(dev.join("uevent")).ok()?;
            let product_id = razer_product(&uevent)?;
            let real = fs::canonicalize(&dev).ok()?;
            if !format!("{}/", real.display()).contains(":1.0/") {
                return None;
            }
            let protocol = real
                .parent()
                .and_then(|i| fs::read_to_string(i.join("bInterfaceProtocol")).ok());
            if protocol.is_some_and(|p| p.trim() != "02") {
                return None;
            }
            let hid_name = uevent
                .lines()
                .find_map(|l| l.trim().strip_prefix("HID_NAME="))
                .unwrap_or("");
            Some(Found {
                node: dev_dir.join(&name),
                product_id,
                name: models::display_name(hid_name, product_id),
            })
        })
        .collect();
    // Stable: node order within each group.
    found.sort_by_key(|f| models::tested(f.product_id).is_none());
    found
}

pub struct Hidraw {
    file: File,
}

impl Hidraw {
    fn get(&mut self) -> io::Result<Report> {
        let mut out = [0u8; FEATURE_LEN];
        // SAFETY: out is FEATURE_LEN bytes, which the ioctl number encodes.
        if unsafe {
            libc::ioctl(
                self.file.as_raw_fd(),
                HIDIOCGFEATURE_91 as _,
                out.as_mut_ptr(),
            )
        } < 0
        {
            return Err(io::Error::last_os_error());
        }
        let mut r = [0u8; REPORT_LEN];
        r.copy_from_slice(&out[1..]);
        Ok(r)
    }
}

impl Transport for Hidraw {
    fn exchange(&mut self, req: &Report) -> io::Result<Report> {
        let mut buf = [0u8; FEATURE_LEN];
        buf[1..].copy_from_slice(req);
        // SAFETY: buf is FEATURE_LEN bytes, which the ioctl number encodes.
        if unsafe {
            libc::ioctl(
                self.file.as_raw_fd(),
                HIDIOCSFEATURE_91 as _,
                buf.as_mut_ptr(),
            )
        } < 0
        {
            return Err(io::Error::last_os_error());
        }
        std::thread::sleep(Duration::from_millis(80));
        self.get()
    }

    fn reread(&mut self) -> io::Result<Report> {
        self.get()
    }
}

pub struct HidrawConnector {
    pub class_dir: PathBuf,
    pub dev_dir: PathBuf,
}

impl Default for HidrawConnector {
    fn default() -> Self {
        HidrawConnector {
            class_dir: PathBuf::from("/sys/class/hidraw"),
            dev_dir: PathBuf::from("/dev"),
        }
    }
}

impl Connector for HidrawConnector {
    fn connect(&mut self) -> Result<Connection, MouseError> {
        let mice = find_mice(&self.class_dir, &self.dev_dir);
        let first = mice.first().ok_or(MouseError::NotFound)?;
        let device = DeviceInfo {
            product_id: first.product_id,
            name: first.name.clone(),
            node: first.node.display().to_string(),
            tested: models::tested(first.product_id).is_some(),
            count: mice.len(),
        };
        if mice.len() > 1 {
            log::info!(
                "{} Razer mice: {}; using {}",
                mice.len(),
                mice.iter()
                    .map(|m| format!("{} at {}", m.name, m.node.display()))
                    .collect::<Vec<_>>()
                    .join(", "),
                device.node
            );
        }
        match OpenOptions::new().read(true).write(true).open(&first.node) {
            Ok(file) => {
                log::info!("opened {} ({})", device.node, device.name);
                Ok(Connection {
                    transport: Box::new(Hidraw { file }),
                    device,
                })
            }
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                Err(MouseError::NoAccess(device))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Err(MouseError::NotFound),
            Err(e) => Err(MouseError::Io(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hid_ids() {
        assert_eq!(
            razer_product("DRIVER=hid-generic\nHID_ID=0003:00001532:00000085\n"),
            Some(0x0085)
        );
        assert_eq!(razer_product("HID_ID=0003:0000046D:00000AB7"), None);
        // Bluetooth (bus 0005) Razer: not a USB feature-report device.
        assert_eq!(razer_product("HID_ID=0005:00001532:00000085"), None);
        assert_eq!(razer_product("HID_NAME=x"), None);
        assert_eq!(node_number("hidraw12"), Some(12));
        assert_eq!(node_number("hidrawx"), None);
    }
}
