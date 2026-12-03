//! Saved speeds: the mouse's DPI stages, one to five of them. Pure: every
//! change is planned here as the complete list to write, the active stage
//! and the DPI to set, so the worker and the UI agree on what a click does.
//!
//! Every plan is sorted low to high, so the buttons behind the wheel step
//! through the stages in order.

use crate::device::MouseState;
use crate::dpi_scale::{dpi_from_pos, pos_from_dpi};
use crate::protocol::{DPI_MAX, DPI_MIN, DPI_STEP, FACTORY_ACTIVE, FACTORY_LEVELS, MAX_LEVELS};

/// A change to the saved speeds. Stage numbers are 1-based.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// Switch to this stage.
    Select(u8),
    /// Give this stage a new DPI and make it active (the slider).
    Edit { level: u8, dpi: u16 },
    /// "+ Save another speed": a new stage at double the current DPI.
    Add,
    /// Remove this stage.
    Remove(u8),
    /// Save the current DPI, which matches no stage, as a stage.
    SaveCurrent,
    /// 800 / 1800 / 4000 / 9000 / 20000, 1800 active.
    Factory,
}

/// What to send: set levels (`levels`, `active`), then set DPI (`dpi`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub levels: Vec<u16>,
    /// 1-based.
    pub active: u8,
    pub dpi: u16,
}

impl Plan {
    /// What the mouse should say after the plan is written.
    pub fn apply_to(&self, s: &mut MouseState) {
        s.levels = self.levels.clone();
        s.stored_active = self.active;
        s.current_dpi = self.dpi;
    }
}

fn in_range(d: u16) -> bool {
    (DPI_MIN..=DPI_MAX).contains(&d)
}

/// Nearest multiple of 50 inside 100..=20000.
pub fn round_step(d: u32) -> u16 {
    let step = u32::from(DPI_STEP);
    let r = (d + step / 2) / step * step;
    r.clamp(u32::from(DPI_MIN), u32::from(DPI_MAX)) as u16
}

/// Sorts low to high; the active stage (0-based `active`) stays the same entry.
fn sorted(levels: Vec<u16>, active: usize, dpi: u16) -> Plan {
    let mut idx: Vec<usize> = (0..levels.len()).collect();
    idx.sort_by_key(|&i| (levels[i], i)); // stable for equal values
    let pos = idx.iter().position(|&i| i == active).unwrap_or(0);
    Plan {
        levels: idx.iter().map(|&i| levels[i]).collect(),
        active: (pos + 1) as u8,
        dpi,
    }
}

/// The value "+ Save another speed" adds next to `base`: double it (at most
/// 20000); if that is saved already, half of it; if that is too, the nearest
/// free value along the slider's curve.
pub fn add_value(levels: &[u16], base: u16) -> Option<u16> {
    if levels.len() >= MAX_LEVELS {
        return None;
    }
    let free = |d: &u16| !levels.contains(d);
    let double = round_step(u32::from(base) * 2);
    let half = round_step(u32::from(base) / 2);
    [double, half].into_iter().find(free).or_else(|| {
        let p = pos_from_dpi(base);
        (1..=40)
            .flat_map(|k| [p + 0.025 * f64::from(k), p - 0.025 * f64::from(k)])
            .map(dpi_from_pos)
            .find(free)
    })
}

/// The stage the slider edits after removing stage `n` (1-based) from `len`
/// stages, when `lit` (1-based) was lit: the same stage if another one was
/// lit, else the neighbour below, else the one above.
fn after_removal(n: usize, lit: usize) -> usize {
    match lit.cmp(&n) {
        std::cmp::Ordering::Less => lit - 1,
        std::cmp::Ordering::Greater => lit - 2,
        std::cmp::Ordering::Equal => n.saturating_sub(2), // below, or the new first
    }
}

/// Why a change sends nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    /// Nothing to do (a stage that does not exist, the last stage, all five
    /// used, the current DPI already saved).
    Nothing,
    /// The slider would give a stage the DPI another stage has.
    Duplicate,
    /// A value read from the mouse is outside 100..=20000, or it reports
    /// more than five stages: nothing is written on top of that.
    OutOfRange,
}

impl Skip {
    /// What the UI says, if anything.
    pub fn message(self) -> Option<&'static str> {
        match self {
            Skip::Nothing => None,
            Skip::Duplicate => Some("That speed is already saved."),
            Skip::OutOfRange => {
                Some("The mouse reports a speed outside 100 to 20,000, so nothing was sent.")
            }
        }
    }
}

/// Plans `change` against what the mouse says now. Every plan is checked:
/// one to five stages, all in range, a valid active stage.
pub fn plan(s: &MouseState, change: &Change) -> Result<Plan, Skip> {
    let p = plan_unchecked(s, change)?;
    let ok = (1..=MAX_LEVELS).contains(&p.levels.len())
        && (1..=p.levels.len()).contains(&usize::from(p.active))
        && in_range(p.dpi)
        && p.levels.iter().all(|&d| in_range(d));
    if ok {
        Ok(p)
    } else {
        Err(Skip::OutOfRange)
    }
}

fn plan_unchecked(s: &MouseState, change: &Change) -> Result<Plan, Skip> {
    let levels = s.levels.clone();
    let n = levels.len();
    let lit = s.shown_level().map(usize::from);
    let stage = |k: u8| {
        (1..=n)
            .contains(&usize::from(k))
            .then(|| usize::from(k) - 1)
            .ok_or(Skip::Nothing)
    };
    match *change {
        Change::Select(k) => {
            let i = stage(k)?;
            let d = levels[i];
            Ok(sorted(levels, i, d))
        }
        Change::Edit { level, dpi } => {
            let i = stage(level)?;
            if !in_range(dpi) {
                return Err(Skip::OutOfRange);
            }
            let taken = levels.iter().enumerate().any(|(j, &d)| j != i && d == dpi);
            if taken {
                return Err(Skip::Duplicate);
            }
            let mut levels = levels;
            levels[i] = dpi;
            Ok(sorted(levels, i, dpi))
        }
        Change::Add => {
            let d = add_value(&levels, s.current_dpi).ok_or(Skip::Nothing)?;
            let mut levels = levels;
            levels.push(d);
            Ok(sorted(levels, n, d))
        }
        Change::Remove(k) => {
            let i = stage(k)?;
            if n <= 1 {
                return Err(Skip::Nothing);
            }
            let mut levels = levels;
            levels.remove(i);
            match lit {
                Some(l) => {
                    let a = after_removal(i + 1, l);
                    let d = levels[a];
                    Ok(sorted(levels, a, d))
                }
                // Nothing lit: keep the current (unsaved) DPI.
                None => {
                    let stored = usize::from(s.stored_active).clamp(1, n);
                    let a = after_removal(i + 1, stored);
                    Ok(sorted(levels, a, s.current_dpi))
                }
            }
        }
        Change::SaveCurrent => {
            let d = s.current_dpi;
            if lit.is_some() {
                return Err(Skip::Nothing);
            }
            if !in_range(d) {
                return Err(Skip::OutOfRange);
            }
            let mut levels = levels;
            if n < MAX_LEVELS {
                levels.push(d);
                Ok(sorted(levels, n, d))
            } else {
                // All five used: replace the closest one.
                let i = (0..n)
                    .min_by_key(|&i| levels[i].abs_diff(d))
                    .ok_or(Skip::Nothing)?;
                levels[i] = d;
                Ok(sorted(levels, i, d))
            }
        }
        Change::Factory => Ok(Plan {
            levels: FACTORY_LEVELS.to_vec(),
            active: FACTORY_ACTIVE,
            dpi: FACTORY_LEVELS[usize::from(FACTORY_ACTIVE) - 1],
        }),
    }
}

/// The line under the chips.
pub fn help(count: usize) -> &'static str {
    if count <= 1 {
        "One speed saved in the mouse. Save a second one and the two buttons \
         behind the scroll wheel will switch between them."
    } else {
        "The two buttons behind the scroll wheel switch between these. \
         The slider changes the one that is lit."
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Rate;

    fn st(levels: &[u16], active: u8, dpi: u16) -> MouseState {
        MouseState {
            device: crate::device::DeviceInfo {
                product_id: 0x0085,
                name: "Razer Basilisk V2".into(),
                node: "/dev/hidraw2".into(),
                tested: true,
                count: 1,
            },
            profile: 1,
            profile_known: true,
            current_dpi: dpi,
            stored_active: active,
            levels: levels.to_vec(),
            rate: Some(Rate::Hz1000),
            slots: 5,
            profiles: vec![1],
        }
    }

    fn p(levels: &[u16], active: u8, dpi: u16) -> Result<Plan, Skip> {
        Ok(Plan {
            levels: levels.to_vec(),
            active,
            dpi,
        })
    }

    #[test]
    fn add_doubles_then_halves() {
        assert_eq!(add_value(&[1600], 1600), Some(3200));
        assert_eq!(add_value(&[1600, 3200], 1600), Some(800));
        assert_eq!(add_value(&[20000], 20000), Some(10000));
        assert_eq!(add_value(&[12000, 20000], 12000), Some(6000));
        assert_eq!(add_value(&[100], 100), Some(200));
        assert_eq!(add_value(&[100, 200], 100), Some(150)); // half is 100 itself: the curve
        assert_eq!(add_value(&[800, 1200, 1600, 2400, 3200], 1600), None);
        // Double and half both taken: a free value near it on the curve.
        let d = add_value(&[800, 1600, 3200], 1600).unwrap();
        assert!(
            ![800, 1600, 3200].contains(&d) && d.is_multiple_of(50),
            "{d}"
        );
        // Off-step DPI from an outside change rounds to the 50 step.
        assert_eq!(add_value(&[1234], 1234), Some(2450));
    }

    #[test]
    fn add_is_sorted_and_active() {
        assert_eq!(
            plan(&st(&[1600], 1, 1600), &Change::Add),
            p(&[1600, 3200], 2, 3200)
        );
        assert_eq!(
            plan(&st(&[1600, 3200], 1, 1600), &Change::Add),
            p(&[800, 1600, 3200], 1, 800)
        );
        assert_eq!(
            plan(&st(&[800, 1200, 1600, 2400, 3200], 3, 1600), &Change::Add),
            Err(Skip::Nothing)
        );
    }

    #[test]
    fn remove_moves_to_a_neighbour() {
        let s = st(&[800, 1600, 3200], 2, 1600);
        // The lit one: the neighbour below becomes active.
        assert_eq!(plan(&s, &Change::Remove(2)), p(&[800, 3200], 1, 800));
        // The lit first one: the next one.
        let s1 = st(&[800, 1600, 3200], 1, 800);
        assert_eq!(plan(&s1, &Change::Remove(1)), p(&[1600, 3200], 1, 1600));
        // Another one: the lit one stays lit.
        assert_eq!(plan(&s, &Change::Remove(3)), p(&[800, 1600], 2, 1600));
        assert_eq!(plan(&s, &Change::Remove(1)), p(&[1600, 3200], 1, 1600));
        // The last one cannot go; out of range is nothing.
        assert_eq!(
            plan(&st(&[1600], 1, 1600), &Change::Remove(1)),
            Err(Skip::Nothing)
        );
        assert_eq!(plan(&s, &Change::Remove(4)), Err(Skip::Nothing));
        assert_eq!(plan(&s, &Change::Remove(0)), Err(Skip::Nothing));
        // Nothing lit: the current DPI is kept.
        let off = st(&[800, 1600, 3200], 2, 1750);
        assert_eq!(plan(&off, &Change::Remove(3)), p(&[800, 1600], 2, 1750));
        assert_eq!(plan(&off, &Change::Remove(2)), p(&[800, 3200], 1, 1750));
    }

    #[test]
    fn edit_and_select_keep_order() {
        let s = st(&[800, 1600, 3200], 1, 800);
        // The slider takes 800 past 1600: written sorted, still the active one.
        assert_eq!(
            plan(
                &s,
                &Change::Edit {
                    level: 1,
                    dpi: 2000
                }
            ),
            p(&[1600, 2000, 3200], 2, 2000)
        );
        assert_eq!(
            plan(
                &s,
                &Change::Edit {
                    level: 1,
                    dpi: 20050
                }
            ),
            Err(Skip::OutOfRange)
        );
        assert_eq!(
            plan(&s, &Change::Edit { level: 9, dpi: 800 }),
            Err(Skip::Nothing)
        );
        assert_eq!(plan(&s, &Change::Select(3)), p(&[800, 1600, 3200], 3, 3200));
        // Unsorted stages from elsewhere are sorted on the next write.
        let u = st(&[3200, 800], 1, 3200);
        assert_eq!(plan(&u, &Change::Select(2)), p(&[800, 3200], 1, 800));
    }

    #[test]
    fn save_current() {
        let s = st(&[800, 3200], 1, 1750);
        assert_eq!(
            plan(&s, &Change::SaveCurrent),
            p(&[800, 1750, 3200], 2, 1750)
        );
        // Five already: the closest one is replaced.
        let f = st(&[800, 1200, 1600, 2400, 3200], 5, 2200);
        assert_eq!(
            plan(&f, &Change::SaveCurrent),
            p(&[800, 1200, 1600, 2200, 3200], 4, 2200)
        );
        // Already saved: nothing.
        assert_eq!(
            plan(&st(&[800], 1, 800), &Change::SaveCurrent),
            Err(Skip::Nothing)
        );
    }

    /// The slider cannot give the lit stage another stage's value.
    #[test]
    fn edit_onto_another_stage_is_refused() {
        let s = st(&[800, 1600, 3200], 1, 800);
        assert_eq!(
            plan(
                &s,
                &Change::Edit {
                    level: 1,
                    dpi: 1600
                }
            ),
            Err(Skip::Duplicate)
        );
        // Its own value is fine (nothing changes).
        assert_eq!(
            plan(&s, &Change::Edit { level: 1, dpi: 800 }),
            p(&[800, 1600, 3200], 1, 800)
        );
    }

    /// Values read from the mouse that are out of range are never
    /// written back.
    #[test]
    fn out_of_range_from_the_mouse_is_not_written() {
        let bad = st(&[0, 1600, 3200], 2, 1600);
        assert_eq!(plan(&bad, &Change::Select(3)), Err(Skip::OutOfRange));
        assert_eq!(plan(&bad, &Change::Add), Err(Skip::OutOfRange));
        // Removing the bad one is fine.
        assert_eq!(plan(&bad, &Change::Remove(1)), p(&[1600, 3200], 1, 1600));
        let high = st(&[800], 1, 30000);
        assert_eq!(plan(&high, &Change::SaveCurrent), Err(Skip::OutOfRange));
        assert_eq!(
            plan(&high, &Change::Factory),
            p(&[800, 1800, 4000, 9000, 20000], 2, 1800)
        );
    }

    #[test]
    fn factory() {
        assert_eq!(
            plan(&st(&[1600], 1, 1600), &Change::Factory),
            p(&[800, 1800, 4000, 9000, 20000], 2, 1800)
        );
    }

    #[test]
    fn rounding() {
        assert_eq!(round_step(1234 * 2), 2450);
        assert_eq!(round_step(40000), 20000);
        assert_eq!(round_step(10), 100);
        assert_eq!(round_step(825), 850);
    }
}
