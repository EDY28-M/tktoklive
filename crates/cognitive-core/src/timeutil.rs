//! Minimal civil-time helpers (no external date crate) for the Peruvian broadcast clock.
//!
//! Peru has a single offset (UTC-5) and no daylight saving, so a fixed offset is exact.

use std::time::{SystemTime, UNIX_EPOCH};

/// Peruvian civil date and time (UTC-5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeruDateTime {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    /// 0 = Monday … 6 = Sunday.
    pub weekday: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

/// Seconds since the Unix epoch.
pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Converts Unix seconds into the Peruvian civil clock.
pub fn peru_datetime(unix_secs: u64) -> PeruDateTime {
    let local = unix_secs as i64 - 5 * 3600;
    let days = local.div_euclid(86_400);
    let secs_of_day = local.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    // 1970-01-01 was a Thursday; with Monday = 0 that is index 3.
    let weekday = (days + 3).rem_euclid(7) as u32;
    PeruDateTime {
        year,
        month,
        day,
        weekday,
        hour: (secs_of_day / 3600) as u32,
        minute: ((secs_of_day % 3600) / 60) as u32,
        second: (secs_of_day % 60) as u32,
    }
}

/// H. Hinnant's civil-from-days algorithm (days since 1970-01-01).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month as u32, day as u32)
}

pub const WEEKDAYS_ES: [&str; 7] = [
    "lunes",
    "martes",
    "miércoles",
    "jueves",
    "viernes",
    "sábado",
    "domingo",
];
pub const MONTHS_ES: [&str; 12] = [
    "enero",
    "febrero",
    "marzo",
    "abril",
    "mayo",
    "junio",
    "julio",
    "agosto",
    "septiembre",
    "octubre",
    "noviembre",
    "diciembre",
];

pub fn weekday_es(index: u32) -> &'static str {
    WEEKDAYS_ES[(index as usize) % 7]
}

pub fn month_es(month: u32) -> &'static str {
    MONTHS_ES[((month.max(1) - 1) as usize) % 12]
}

/// "jueves 27 de noviembre de 2026"
pub fn date_es(unix_secs: u64) -> String {
    let dt = peru_datetime(unix_secs);
    format!(
        "{} {} de {} de {}",
        weekday_es(dt.weekday),
        dt.day,
        month_es(dt.month),
        dt.year
    )
}

/// "21:14"
pub fn time_es(unix_secs: u64) -> String {
    let dt = peru_datetime(unix_secs);
    format!("{:02}:{:02}", dt.hour, dt.minute)
}

/// Human duration for prompts and telemetry: "8 s", "3 min", "1 h 12 min".
pub fn duration_es(secs: u64) -> String {
    if secs < 90 {
        format!("{secs} s")
    } else if secs < 3_600 {
        format!("{} min", (secs + 30) / 60)
    } else {
        let hours = secs / 3_600;
        let minutes = (secs % 3_600) / 60;
        if minutes == 0 {
            format!("{hours} h")
        } else {
            format!("{hours} h {minutes:02} min")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_known_unix_instants_to_peru_civil_time() {
        // 2026-11-30T05:58:00Z is 2026-11-30 00:58 in Lima (Monday).
        let dt = peru_datetime(1_796_018_280);
        assert_eq!((dt.year, dt.month, dt.day), (2026, 11, 30));
        assert_eq!((dt.hour, dt.minute), (0, 58));
        assert_eq!(weekday_es(dt.weekday), "lunes");
        assert_eq!(date_es(1_796_018_280), "lunes 30 de noviembre de 2026");
        assert_eq!(time_es(1_796_018_280), "00:58");
    }

    #[test]
    fn formats_durations_compactly_for_the_prompt() {
        assert_eq!(duration_es(0), "0 s");
        assert_eq!(duration_es(45), "45 s");
        assert_eq!(duration_es(180), "3 min");
        assert_eq!(duration_es(3_900), "1 h 05 min");
        assert_eq!(duration_es(7_200), "2 h");
    }
}
