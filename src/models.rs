//! Razer mice this app knows. Any Razer mouse (USB vendor 1532) is found and
//! read; only the models in [`TESTED`] are ever written to. Adding a model
//! means checking every read and write on that model first.

pub const RAZER_VENDOR: u16 = 0x1532;

/// The rule file shipped in `data/`, installed to /usr/lib/udev/rules.d by
/// the RPM and by hand for the Flatpak.
pub const UDEV_RULE_FILE: &str = "70-razer-mouse.rules";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Model {
    pub product_id: u16,
    pub name: &'static str,
    pub dpi_max: u16,
}

/// Models whose every read and write has been checked on a real mouse.
pub const TESTED: [Model; 1] = [Model {
    product_id: 0x0085,
    name: "Razer Basilisk V2",
    dpi_max: 20000,
}];

pub fn tested(product_id: u16) -> Option<&'static Model> {
    TESTED.iter().find(|m| m.product_id == product_id)
}

/// "Razer Razer Basilisk V2" (the kernel's HID_NAME) -> "Razer Basilisk V2".
pub fn display_name(hid_name: &str, product_id: u16) -> String {
    if let Some(m) = tested(product_id) {
        return m.name.to_string();
    }
    let n = hid_name.trim();
    let n = n
        .strip_prefix("Razer Razer ")
        .map_or(n.to_string(), |rest| format!("Razer {rest}"));
    if n.is_empty() {
        format!("Razer mouse {product_id:04x}")
    } else if n.starts_with("Razer") {
        n
    } else {
        format!("Razer {n}")
    }
}

/// The udev rule for one model: the logged-in user may open the hidraw node
/// of USB interface 0, which carries the settings reports. Interfaces 1 and
/// 2 (keyboard-like extra buttons) are left alone.
///
/// It matches the `ID_*` properties of systemd's usb_id builtin, not
/// `ATTRS{idVendor}` plus `ATTRS{bInterfaceNumber}`: those two sit on
/// different parent devices, and udev matches all `ATTRS` of one rule on a
/// single parent, so that rule never matches.
pub fn udev_rule(product_id: u16) -> String {
    format!(
        "SUBSYSTEM==\"hidraw\", SUBSYSTEMS==\"usb\", IMPORT{{builtin}}=\"usb_id\", \
         ENV{{ID_VENDOR_ID}}==\"{RAZER_VENDOR:04x}\", ENV{{ID_MODEL_ID}}==\"{product_id:04x}\", \
         ENV{{ID_USB_INTERFACE_NUM}}==\"00\", TAG+=\"uaccess\""
    )
}

/// One command that installs the rule for this model and applies it to the
/// plugged-in mouse at once (no replug).
pub fn udev_command(product_id: u16) -> String {
    let file = if tested(product_id).is_some() {
        UDEV_RULE_FILE.to_string()
    } else {
        format!("70-razer-mouse-{product_id:04x}.rules")
    };
    format!(
        "echo '{}' | sudo tee /etc/udev/rules.d/{file} >/dev/null && sudo udevadm control --reload && sudo udevadm trigger --subsystem-match=hidraw --action=add",
        udev_rule(product_id)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(
            display_name("Razer Razer Basilisk V2", 0x0085),
            "Razer Basilisk V2"
        );
        assert_eq!(
            display_name("Razer Razer Viper Mini", 0x008a),
            "Razer Viper Mini"
        );
        assert_eq!(display_name("DeathAdder", 0x0001), "Razer DeathAdder");
        assert_eq!(display_name("", 0x0001), "Razer mouse 0001");
    }

    /// The shipped rule file has exactly one rule per tested model, the same
    /// text the app prints.
    #[test]
    fn rule_file_matches_the_table() {
        let file = include_str!("../data/70-razer-mouse.rules");
        let rules: Vec<&str> = file
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .collect();
        let want: Vec<String> = TESTED.iter().map(|m| udev_rule(m.product_id)).collect();
        assert_eq!(rules, want);
    }

    #[test]
    fn command_names_the_file() {
        let c = udev_command(0x0085);
        assert!(c.contains("/etc/udev/rules.d/70-razer-mouse.rules"), "{c}");
        assert!(c.contains("ENV{ID_MODEL_ID}==\"0085\""));
        assert!(udev_command(0x008a).contains("70-razer-mouse-008a.rules"));
    }
}
