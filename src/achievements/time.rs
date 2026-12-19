

/// Format a Unix timestamp as an ISO-8601 UTC string.
pub(super) fn format_unix_seconds(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64;
    let remainder = seconds % 86_400;
    let (year, month, day) = civil_from_days(days);
    let hour = remainder / 3_600;
    let minute = (remainder % 3_600) / 60;
    let second = remainder % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Convert days since the Unix epoch into a civil date.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = if month <= 2 { year + 1 } else { year };
    (year, month, day)
}

/// Render a UTC ISO-8601 unlock timestamp in the machine's local time zone.
///
/// Steam always reports UTC. The old launcher showed the unlock time in
/// local time, so the list does the same. The original text is returned when
/// the timestamp cannot be parsed or converted.
pub fn format_unlock_time_local(iso: &str) -> String {
    let Some((year, month, day, hour, minute, second)) = parse_utc_iso(iso) else {
        return iso.to_string();
    };
    match utc_to_local(year, month, day, hour, minute, second) {
        Some((year, month, day, hour, minute)) => {
            format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}")
        }
        None => iso.to_string(),
    }
}

/// Parse the `YYYY-MM-DDTHH:MM:SSZ` form produced by `format_unix_seconds`.
pub(super) fn parse_utc_iso(value: &str) -> Option<(u16, u16, u16, u16, u16, u16)> {
    let year = value.get(0..4)?.parse::<u16>().ok()?;
    let month = value.get(5..7)?.parse::<u16>().ok()?;
    let day = value.get(8..10)?.parse::<u16>().ok()?;
    let hour = value.get(11..13)?.parse::<u16>().ok()?;
    let minute = value.get(14..16)?.parse::<u16>().ok()?;
    let second = value.get(17..19)?.parse::<u16>().ok()?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    Some((year, month, day, hour, minute, second))
}

/// Convert a UTC wall clock into the local time zone.
#[cfg(windows)]
fn utc_to_local(
    year: u16,
    month: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
) -> Option<(u16, u16, u16, u16, u16)> {
    use windows_sys::Win32::Foundation::SYSTEMTIME;

    #[link(name = "kernel32")]
    extern "system" {
        fn SystemTimeToTzSpecificLocalTime(
            timezone: *const std::ffi::c_void,
            utc: *const SYSTEMTIME,
            local: *mut SYSTEMTIME,
        ) -> i32;
    }

    // A null time zone means the current one, which also covers daylight
    // saving time.
    let utc = SYSTEMTIME {
        wYear: year,
        wMonth: month,
        wDayOfWeek: 0,
        wDay: day,
        wHour: hour,
        wMinute: minute,
        wSecond: second,
        wMilliseconds: 0,
    };
    let mut local = SYSTEMTIME::default();
    if unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) } == 0 {
        return None;
    }
    Some((local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute))
}

/// Without a platform time zone the UTC wall clock is kept as it is.
#[cfg(not(windows))]
fn utc_to_local(
    year: u16,
    month: u16,
    day: u16,
    hour: u16,
    minute: u16,
    _second: u16,
) -> Option<(u16, u16, u16, u16, u16)> {
    Some((year, month, day, hour, minute))
}
