//! How full the computer's battery is, from the kernel's
//! `/sys/class/power_supply`. A PC without one has none, and the batteries of
//! mice, keyboards and the like (scope Device) aren't it.

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Battery {
    /// 0 to 100.
    pub percent: i32,
    pub charging: bool,
    /// On the mains, charging or not.
    pub plugged: bool,
    /// Minutes until it's empty, or full while it charges.
    pub minutes: Option<i64>,
}

impl Battery {
    /// Little enough left to do something about.
    pub fn low(&self) -> bool {
        self.percent <= 10 && !self.charging
    }

    /// What the taskbar says of it when the pointer's on it.
    pub fn said(&self) -> String {
        let mut s = format!("Battery: {}%", self.percent);
        match (self.charging, self.plugged) {
            (true, _) => s.push_str(", charging"),
            (_, true) => s.push_str(", plugged in"),
            _ => {}
        }
        if let Some(m) = self.minutes {
            let time = if m >= 60 { format!("{} h {} min", m / 60, m % 60) } else { format!("{m} min") };
            s.push_str(&if self.charging { format!(", full in about {time}") } else { format!(", about {time} left") });
        }
        s
    }
}

/// Where the kernel lists them (FERRO_POWER_SUPPLY: elsewhere, for the tests).
fn folder() -> PathBuf {
    std::env::var_os("FERRO_POWER_SUPPLY").map_or_else(|| PathBuf::from("/sys/class/power_supply"), PathBuf::from)
}

pub fn read() -> Option<Battery> {
    read_in(&folder())
}

/// All of the computer's batteries as one.
fn read_in(dir: &Path) -> Option<Battery> {
    let (mut full, mut left, mut power) = (0i64, 0i64, 0i64);
    let (mut percents, mut count) = (0i64, 0i64);
    let (mut charging, mut discharging, mut mains, mut in_amps, mut measured) = (false, false, false, false, true);
    for e in fs::read_dir(dir).ok()?.flatten() {
        let text = |name: &str| fs::read_to_string(e.path().join(name)).map(|t| t.trim().to_string()).unwrap_or_default();
        let number = |name: &str| text(name).parse::<i64>().ok().filter(|v| *v >= 0);
        if text("type") != "Battery" {
            // A charger's plugged in.
            mains |= number("online").is_some_and(|v| v > 0) && text("scope") != "Device";
            continue;
        }
        if text("scope") == "Device" || number("present") == Some(0) {
            continue;
        }
        // Its energy, or its charge: one or the other, by the maker.
        let of = |e: &str, c: &str| number(e).or_else(|| number(c));
        let amount = of("energy_full", "charge_full").zip(of("energy_now", "charge_now")).filter(|a| a.0 > 0);
        let Some(percent) = number("capacity").or_else(|| amount.map(|(f, n)| n * 100 / f)) else { continue };
        in_amps |= number("energy_full").is_none();
        measured &= amount.is_some();
        let (f, n) = amount.unwrap_or_default();
        (full, left) = (full + f, left + n);
        power += if number("energy_full").is_some() { number("power_now") } else { number("current_now") }.unwrap_or(0);
        (percents, count) = (percents + percent.min(100), count + 1);
        match text("status").as_str() {
            "Charging" => charging = true,
            "Discharging" => discharging = true,
            _ => {}
        }
    }
    if count == 0 {
        return None;
    }
    // Two of them, by what each holds (when both are told the same way).
    let sums = measured && full > 0 && !(in_amps && count > 1);
    let percent = if sums && count > 1 { left * 100 / full } else { percents / count };
    let minutes = (sums && power > 0 && (charging || discharging))
        .then(|| (if charging { (full - left).max(0) } else { left }) * 60 / power)
        .filter(|m| (1..=48 * 60).contains(m));
    Some(Battery { percent: percent.clamp(0, 100) as i32, charging, plugged: mains || charging, minutes })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn supply(dir: &Path, name: &str, files: &[(&str, &str)]) {
        let d = dir.join(name);
        fs::create_dir_all(&d).unwrap();
        for (f, t) in files {
            fs::write(d.join(f), format!("{t}\n")).unwrap();
        }
    }

    #[test]
    fn reads_the_batteries() {
        let dir = std::env::temp_dir().join(format!("ferro-battery-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(read_in(&dir), None, "no such folder");
        // A desktop PC with a cordless mouse: none.
        supply(&dir, "hidpp_battery_6", &[("type", "Battery"), ("scope", "Device"), ("capacity", "50"), ("status", "Discharging")]);
        assert_eq!(read_in(&dir), None);
        let bat = [("type", "Battery"), ("capacity", "73"), ("status", "Discharging"), ("energy_full", "50000000"), ("energy_now", "36500000")];
        supply(&dir, "BAT0", &bat);
        supply(&dir, "BAT0", &[("power_now", "10000000")]);
        supply(&dir, "AC", &[("type", "Mains"), ("online", "0")]);
        let b = read_in(&dir).unwrap();
        assert_eq!(b, Battery { percent: 73, charging: false, plugged: false, minutes: Some(219) });
        assert_eq!(b.said(), "Battery: 73%, about 3 h 39 min left");
        supply(&dir, "BAT0", &[("status", "Charging")]);
        supply(&dir, "AC", &[("online", "1")]);
        assert_eq!(read_in(&dir).unwrap().said(), "Battery: 73%, charging, full in about 1 h 21 min");
        // Full, on the mains.
        supply(&dir, "BAT0", &[("status", "Full"), ("capacity", "100"), ("power_now", "0")]);
        assert_eq!(read_in(&dir).unwrap().said(), "Battery: 100%, plugged in");
        // A second one, empty.
        supply(&dir, "BAT1", &[("type", "Battery"), ("capacity", "0"), ("energy_full", "50000000"), ("energy_now", "0")]);
        supply(&dir, "BAT0", &[("energy_now", "50000000")]);
        assert_eq!(read_in(&dir).unwrap().percent, 50);
        // Only a percentage to go by.
        let _ = fs::remove_dir_all(&dir);
        supply(&dir, "BAT0", &[("type", "Battery"), ("capacity", "7"), ("status", "Discharging")]);
        let b = read_in(&dir).unwrap();
        assert!(b.low() && b.minutes.is_none() && b.percent == 7);
        let _ = fs::remove_dir_all(&dir);
    }
}
