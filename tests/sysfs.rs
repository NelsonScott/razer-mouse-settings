//! `find_mice` against a fake /sys tree shaped like a real one.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use razer_mouse_settings::hidraw::{find_mice, Found};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("mouse-sysfs-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

/// A hidraw node on USB port `port`, interface `iface` ("1.0"), with
/// `bInterfaceProtocol` when `protocol` is set.
fn add(
    root: &Path,
    node: &str,
    port: &str,
    iface: &str,
    hid_id: &str,
    name: &str,
    protocol: Option<&str>,
) {
    let intf = root.join(format!("devices/pci0000:00/usb3/3-{port}/3-{port}:{iface}"));
    let dev = intf.join(format!("0003:{}.000C", &hid_id[13..]));
    fs::create_dir_all(&dev).unwrap();
    fs::write(
        dev.join("uevent"),
        format!("DRIVER=hid-generic\n{hid_id}\nHID_NAME={name}\n"),
    )
    .unwrap();
    if let Some(p) = protocol {
        fs::write(intf.join("bInterfaceProtocol"), format!("{p}\n")).unwrap();
    }
    let class = root.join("class/hidraw").join(node);
    fs::create_dir_all(&class).unwrap();
    symlink(&dev, class.join("device")).unwrap();
}

const BASILISK: &str = "HID_ID=0003:00001532:00000085";
const VIPER: &str = "HID_ID=0003:00001532:0000008A";
const NAME: &str = "Razer Razer Basilisk V2";

fn nodes(root: &Path) -> Vec<Found> {
    find_mice(&root.join("class/hidraw"), Path::new("/dev"))
}

#[test]
fn picks_interface_0_of_the_basilisk() {
    let root = tmp("pick");
    add(
        &root,
        "hidraw0",
        "1",
        "1.3",
        "HID_ID=0003:0000046D:00000AB7",
        "Logi",
        None,
    );
    add(&root, "hidraw2", "3.3", "1.0", BASILISK, NAME, Some("02"));
    add(&root, "hidraw4", "3.3", "1.1", BASILISK, NAME, Some("01"));
    add(&root, "hidraw5", "3.3", "1.2", BASILISK, NAME, Some("01"));
    assert_eq!(
        nodes(&root),
        vec![Found {
            node: PathBuf::from("/dev/hidraw2"),
            product_id: 0x0085,
            name: "Razer Basilisk V2".into(),
        }]
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn other_interfaces_only_is_not_found() {
    let root = tmp("none");
    add(&root, "hidraw4", "3.3", "1.1", BASILISK, NAME, None);
    add(
        &root,
        "hidraw1",
        "2",
        "1.0",
        "HID_ID=0003:00000DB0:00000076",
        "x",
        None,
    );
    // A Razer keyboard: interface 0 is a keyboard (protocol 01).
    add(
        &root,
        "hidraw3",
        "4",
        "1.0",
        "HID_ID=0003:00001532:00000241",
        "Razer Razer Huntsman",
        Some("01"),
    );
    assert!(nodes(&root).is_empty());
    fs::remove_dir_all(root).unwrap();
}

/// Hidraw10 sorts after hidraw9, tested models come first, and every
/// Razer mouse is listed.
#[test]
fn two_mice_numeric_order_tested_first() {
    let root = tmp("two");
    add(
        &root,
        "hidraw10",
        "5",
        "1.0",
        VIPER,
        "Razer Razer Viper Mini",
        Some("02"),
    );
    add(
        &root,
        "hidraw9",
        "6",
        "1.0",
        VIPER,
        "Razer Razer Viper Mini",
        Some("02"),
    );
    add(&root, "hidraw11", "3.3", "1.0", BASILISK, NAME, Some("02"));
    let got: Vec<(String, u16)> = nodes(&root)
        .into_iter()
        .map(|f| (f.node.display().to_string(), f.product_id))
        .collect();
    assert_eq!(
        got,
        [
            ("/dev/hidraw11".to_string(), 0x0085),
            ("/dev/hidraw9".to_string(), 0x008a),
            ("/dev/hidraw10".to_string(), 0x008a),
        ]
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn missing_class_dir_is_not_found() {
    assert!(find_mice(Path::new("/nonexistent/class/hidraw"), Path::new("/dev")).is_empty());
}
