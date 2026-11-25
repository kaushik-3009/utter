//! Your calendar, from its private iCal link (Google Calendar: Settings →
//! your calendar → "Secret address in iCal format"; Outlook: Publish
//! calendar → ICS; iCloud: Share → Public calendar). No sign-in needed.
//!
//! Utter uses it to show what's coming up, to offer notes when a meeting
//! starts, and to name a meeting (with who's in it) after its event.

use chrono::{
    DateTime, Datelike, Duration, Local, NaiveDate, NaiveDateTime, TimeZone, Utc, Weekday,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub title: String,
    /// Local time.
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    /// Display names (or emails) of the people invited.
    pub attendees: Vec<String>,
    /// A Zoom / Meet / Teams link, if the event has one.
    pub link: Option<String>,
}

impl Event {
    /// Whether it's on now, counting the few minutes before it starts.
    pub fn is_current(&self, now: NaiveDateTime) -> bool {
        now >= self.start - Duration::minutes(10) && now < self.end
    }

    /// "Now · until 10:00", "Today 9:30", "Tomorrow 9:30", "Friday 9:30".
    pub fn when(&self, now: NaiveDateTime) -> String {
        let time = self.start.format("%H:%M").to_string();
        if now >= self.start && now < self.end {
            return format!("Now · until {}", self.end.format("%H:%M"));
        }
        match (self.start.date() - now.date()).num_days() {
            0 => format!("Today {time}"),
            1 => format!("Tomorrow {time}"),
            _ => format!("{} {time}", self.start.format("%A")),
        }
    }
}

/// Downloads the calendar and returns events from `from` to `to`, sorted.
pub fn fetch(url: &str, from: NaiveDateTime, to: NaiveDateTime) -> Result<Vec<Event>, String> {
    let url = url.trim();
    // An exported .ics file on this computer works too.
    let local = url.strip_prefix("file:///").unwrap_or(url);
    if !local.contains("://") && local.to_ascii_lowercase().ends_with(".ics") {
        let text =
            std::fs::read_to_string(local).map_err(|e| format!("Couldn't read {local}: {e}"))?;
        if !text.contains("BEGIN:VCALENDAR") {
            return Err("That file isn't a calendar (.ics).".into());
        }
        return Ok(parse(&text, from, to));
    }
    let url = match url.strip_prefix("webcal://") {
        Some(rest) => format!("https://{rest}"),
        None => url.to_string(),
    };
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err("The calendar link should start with https:// or webcal://, or be an .ics file on this computer.".into());
    }
    let client = crate::net::client(30)?;
    let resp = client
        .get(&url)
        .send()
        .map_err(|e| format!("Couldn't reach your calendar: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!(
            "Your calendar link answered {}. Copy it again from your calendar's settings.",
            resp.status()
        ));
    }
    let text = resp
        .text()
        .map_err(|e| format!("Couldn't read your calendar: {e}"))?;
    if !text.contains("BEGIN:VCALENDAR") {
        return Err(
            "That link isn't an iCal calendar. Use the “secret address in iCal format”.".into(),
        );
    }
    Ok(parse(&text, from, to))
}

/// One property line: name, parameters (like TZID) and value.
struct Prop<'a> {
    name: &'a str,
    params: &'a str,
    value: &'a str,
}

fn prop(line: &str) -> Option<Prop<'_>> {
    let colon = line.find(':')?;
    let (head, value) = (&line[..colon], &line[colon + 1..]);
    let (name, params) = head.split_once(';').unwrap_or((head, ""));
    Some(Prop {
        name,
        params,
        value,
    })
}

/// "20261118T093000Z" (UTC), "20261118T093000" (local or TZID; read as
/// local), or "20261118" (a whole day).
fn parse_time(p: &Prop) -> Option<(NaiveDateTime, bool)> {
    let v = p.value.trim();
    if p.params.contains("VALUE=DATE") && !v.contains('T') || v.len() == 8 {
        let d = NaiveDate::parse_from_str(v, "%Y%m%d").ok()?;
        return Some((d.and_hms_opt(0, 0, 0)?, true));
    }
    if let Some(utc) = v.strip_suffix('Z') {
        let t = NaiveDateTime::parse_from_str(utc, "%Y%m%dT%H%M%S").ok()?;
        let local: DateTime<Local> = Utc.from_utc_datetime(&t).into();
        return Some((local.naive_local(), false));
    }
    Some((
        NaiveDateTime::parse_from_str(v, "%Y%m%dT%H%M%S").ok()?,
        false,
    ))
}

fn unescape(s: &str) -> String {
    s.replace("\\n", " ")
        .replace("\\N", " ")
        .replace("\\,", ",")
        .replace("\\;", ";")
        .replace("\\\\", "\\")
        .trim()
        .to_string()
}

fn find_link(text: &str) -> Option<String> {
    for word in text.split(|c: char| c.is_whitespace() || c == '<' || c == '>' || c == '"') {
        let w = word.trim_end_matches([',', '.', ')', ';']);
        if w.starts_with("https://")
            && [
                "zoom.us/",
                "meet.google.com/",
                "teams.microsoft.com/",
                "teams.live.com/",
                "webex.com/",
            ]
            .iter()
            .any(|h| w.contains(h))
        {
            return Some(w.to_string());
        }
    }
    None
}

#[derive(Default)]
struct Raw {
    uid: String,
    title: String,
    start: Option<NaiveDateTime>,
    end: Option<NaiveDateTime>,
    all_day: bool,
    rrule: Option<String>,
    exdates: Vec<NaiveDateTime>,
    recurrence_id: Option<NaiveDateTime>,
    cancelled: bool,
    attendees: Vec<String>,
    text: String,
}

/// Reads the events of an .ics file that overlap `from`..`to`, repeating
/// ones included (daily and weekly; others show their first time only).
/// Asks for an exported .ics file with the system's Open dialog. None if
/// cancelled, or where there's no dialog (macOS and Linux paste a path instead).
pub fn pick_file() -> Option<String> {
    #[cfg(windows)]
    {
        win::pick_ics()
    }
    #[cfg(target_os = "macos")]
    {
        // The standard Open panel, through AppleScript (no extra crate). Cancel
        // makes osascript fail, which comes back as None.
        let out = std::process::Command::new("osascript")
            .args([
                "-e",
                "POSIX path of (choose file with prompt \"Pick a calendar file (.ics)\" of type {\"ics\", \"com.apple.ical.ics\", \"public.calendar-event\"})",
            ])
            .output()
            .ok()?;
        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
        (out.status.success() && !path.is_empty()).then_some(path)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        None
    }
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;

    #[repr(C)]
    struct OpenFileNameW {
        struct_size: u32,
        owner: *mut c_void,
        instance: *mut c_void,
        filter: *const u16,
        custom_filter: *mut u16,
        max_cust_filter: u32,
        filter_index: u32,
        file: *mut u16,
        max_file: u32,
        file_title: *mut u16,
        max_file_title: u32,
        initial_dir: *const u16,
        title: *const u16,
        flags: u32,
        file_offset: u16,
        file_extension: u16,
        def_ext: *const u16,
        cust_data: isize,
        hook: *const c_void,
        template_name: *const u16,
        reserved_ptr: *mut c_void,
        reserved: u32,
        flags_ex: u32,
    }

    const OFN_NOCHANGEDIR: u32 = 0x8;
    const OFN_PATHMUSTEXIST: u32 = 0x800;
    const OFN_FILEMUSTEXIST: u32 = 0x1000;

    #[link(name = "comdlg32")]
    unsafe extern "system" {
        fn GetOpenFileNameW(ofn: *mut OpenFileNameW) -> i32;
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetActiveWindow() -> *mut c_void;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    pub fn pick_ics() -> Option<String> {
        // Pairs of label and pattern, each ending in a NUL, then one more.
        let filter = wide("Calendar (*.ics)\0*.ics\0All files\0*.*\0\0");
        let title = wide("Choose your calendar file\0");
        let mut buf = vec![0u16; 1024];
        let mut ofn = OpenFileNameW {
            struct_size: std::mem::size_of::<OpenFileNameW>() as u32,
            owner: unsafe { GetActiveWindow() },
            instance: std::ptr::null_mut(),
            filter: filter.as_ptr(),
            custom_filter: std::ptr::null_mut(),
            max_cust_filter: 0,
            filter_index: 1,
            file: buf.as_mut_ptr(),
            max_file: buf.len() as u32,
            file_title: std::ptr::null_mut(),
            max_file_title: 0,
            initial_dir: std::ptr::null(),
            title: title.as_ptr(),
            flags: OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST | OFN_FILEMUSTEXIST,
            file_offset: 0,
            file_extension: 0,
            def_ext: std::ptr::null(),
            cust_data: 0,
            hook: std::ptr::null(),
            template_name: std::ptr::null(),
            reserved_ptr: std::ptr::null_mut(),
            reserved: 0,
            flags_ex: 0,
        };
        if unsafe { GetOpenFileNameW(&mut ofn) } == 0 {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }

    #[cfg(all(test, target_pointer_width = "64"))]
    #[test]
    fn struct_matches_windows() {
        // sizeof(OPENFILENAMEW) on 64-bit Windows.
        assert_eq!(std::mem::size_of::<OpenFileNameW>(), 152);
    }
}

pub fn parse(ics: &str, from: NaiveDateTime, to: NaiveDateTime) -> Vec<Event> {
    // Long lines are folded: a line starting with a space continues the last.
    let mut lines: Vec<String> = Vec::new();
    for line in ics.lines() {
        if let Some(rest) = line.strip_prefix([' ', '\t'])
            && let Some(last) = lines.last_mut()
        {
            last.push_str(rest);
            continue;
        }
        lines.push(line.trim_end_matches('\r').to_string());
    }

    let mut raws: Vec<Raw> = Vec::new();
    let mut cur: Option<Raw> = None;
    for line in &lines {
        match line.as_str() {
            "BEGIN:VEVENT" => cur = Some(Raw::default()),
            "END:VEVENT" => raws.extend(cur.take()),
            _ => {
                let (Some(r), Some(p)) = (cur.as_mut(), prop(line)) else {
                    continue;
                };
                match p.name {
                    "UID" => r.uid = p.value.to_string(),
                    "SUMMARY" => r.title = unescape(p.value),
                    "DTSTART" => {
                        if let Some((t, day)) = parse_time(&p) {
                            r.start = Some(t);
                            r.all_day = day;
                        }
                    }
                    "DTEND" => r.end = parse_time(&p).map(|t| t.0),
                    "RRULE" => r.rrule = Some(p.value.to_string()),
                    "EXDATE" => {
                        for v in p.value.split(',') {
                            let one = Prop {
                                name: "",
                                params: p.params,
                                value: v,
                            };
                            r.exdates.extend(parse_time(&one).map(|t| t.0));
                        }
                    }
                    "RECURRENCE-ID" => r.recurrence_id = parse_time(&p).map(|t| t.0),
                    "STATUS" => r.cancelled = p.value.eq_ignore_ascii_case("CANCELLED"),
                    "ATTENDEE" => {
                        let name = p
                            .params
                            .split(';')
                            .find_map(|kv| kv.strip_prefix("CN="))
                            .map(|n| n.trim_matches('"').to_string())
                            .unwrap_or_else(|| p.value.trim_start_matches("mailto:").to_string());
                        if !name.is_empty() {
                            r.attendees.push(name);
                        }
                    }
                    "LOCATION" | "DESCRIPTION" | "URL" | "X-GOOGLE-CONFERENCE" => {
                        r.text.push(' ');
                        r.text.push_str(&unescape(p.value));
                    }
                    _ => {}
                }
            }
        }
    }

    // Changed single times of a repeating event replace that time.
    let moved: Vec<(String, NaiveDateTime)> = raws
        .iter()
        .filter_map(|r| r.recurrence_id.map(|t| (r.uid.clone(), t)))
        .collect();

    let mut out = Vec::new();
    for r in &raws {
        let Some(start) = r.start else { continue };
        if r.cancelled || r.all_day {
            continue;
        }
        let length = r.end.map(|e| e - start).unwrap_or(Duration::minutes(30));
        let times = match (&r.rrule, r.recurrence_id) {
            (Some(rule), None) => repeat(start, rule, from - length, to),
            _ => vec![start],
        };
        for t in times {
            if t + length <= from || t >= to || r.exdates.contains(&t) {
                continue;
            }
            if r.recurrence_id.is_none() && moved.iter().any(|(u, m)| *u == r.uid && *m == t) {
                continue;
            }
            out.push(Event {
                title: if r.title.is_empty() {
                    "Busy".into()
                } else {
                    r.title.clone()
                },
                start: t,
                end: t + length,
                attendees: r.attendees.clone(),
                link: find_link(&r.text),
            });
        }
    }
    out.sort_by_key(|e| e.start);
    out
}

/// The start times of a repeating event between `from` and `to`.
fn repeat(
    start: NaiveDateTime,
    rule: &str,
    from: NaiveDateTime,
    to: NaiveDateTime,
) -> Vec<NaiveDateTime> {
    let mut freq = "";
    let mut interval = 1i64;
    let mut count: Option<usize> = None;
    let mut until: Option<NaiveDateTime> = None;
    let mut by_day: Vec<Weekday> = Vec::new();
    for part in rule.split(';') {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        match k {
            "FREQ" => freq = v,
            "INTERVAL" => interval = v.parse().unwrap_or(1).max(1),
            "COUNT" => count = v.parse().ok(),
            "UNTIL" => {
                let p = Prop {
                    name: "",
                    params: "",
                    value: v,
                };
                until = parse_time(&p).map(|t| t.0);
            }
            "BYDAY" => {
                for d in v.split(',') {
                    // "MO", or "1MO" (first Monday, monthly): take the day.
                    let day = d.trim_start_matches(|c: char| c == '-' || c.is_ascii_digit());
                    by_day.extend(match day {
                        "MO" => Some(Weekday::Mon),
                        "TU" => Some(Weekday::Tue),
                        "WE" => Some(Weekday::Wed),
                        "TH" => Some(Weekday::Thu),
                        "FR" => Some(Weekday::Fri),
                        "SA" => Some(Weekday::Sat),
                        "SU" => Some(Weekday::Sun),
                        _ => None,
                    });
                }
            }
            _ => {}
        }
    }
    let end = until.map_or(to, |u| u.min(to));
    let mut out = Vec::new();
    let mut n = 0usize;
    let mut push = |t: NaiveDateTime, out: &mut Vec<NaiveDateTime>| -> bool {
        if t > end || count.is_some_and(|c| n >= c) {
            return false;
        }
        n += 1;
        if t >= from {
            out.push(t);
        }
        true
    };
    match freq {
        "DAILY" => {
            let mut t = start;
            while push(t, &mut out) {
                t += Duration::days(interval);
            }
        }
        "WEEKLY" => {
            if by_day.is_empty() {
                by_day.push(start.weekday());
            }
            // Walk week by week from the start's week (weeks begin Monday).
            let mut week =
                start.date() - Duration::days(start.weekday().num_days_from_monday() as i64);
            'weeks: loop {
                for d in 0..7 {
                    let day = week + Duration::days(d);
                    if !by_day.contains(&day.weekday()) {
                        continue;
                    }
                    let t = day.and_time(start.time());
                    if t < start {
                        continue;
                    }
                    if !push(t, &mut out) {
                        break 'weeks;
                    }
                }
                week += Duration::weeks(interval);
                if week.and_time(start.time()) > end {
                    break;
                }
            }
        }
        _ => {
            push(start, &mut out);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    const ICS: &str = "BEGIN:VCALENDAR\r
BEGIN:VEVENT\r
UID:a\r
SUMMARY:Design review\\, v2\r
DTSTART;TZID=Asia/Kolkata:20261118T100000\r
DTEND;TZID=Asia/Kolkata:20261118T110000\r
ATTENDEE;CN=Priya Shah;ROLE=REQ-PARTICIPANT:mailto:priya@acme.com\r
ATTENDEE:mailto:sam@acme.com\r
DESCRIPTION:Join: https://meet.google.com/abc-defg-hij\\nThanks\r
END:VEVENT\r
BEGIN:VEVENT\r
UID:b\r
SUMMARY:Stand-up\r
DTSTART:20261116T093000\r
DTEND:20261116T094500\r
RRULE:FREQ=WEEKLY;BYDAY=MO,WE,FR\r
EXDATE:20261120T093000\r
END:VEVENT\r
BEGIN:VEVENT\r
UID:b\r
RECURRENCE-ID:20261118T093000\r
SUMMARY:Stand-up (moved)\r
DTSTART:20261118T120000\r
DTEND:20261118T121500\r
END:VEVENT\r
BEGIN:VEVENT\r
UID:c\r
SUMMARY:Holiday\r
DTSTART;VALUE=DATE:20261119\r
END:VEVENT\r
BEGIN:VEVENT\r
UID:d\r
SUMMARY:Cancelled thing\r
STATUS:CANCELLED\r
DTSTART:20261118T150000\r
END:VEVENT\r
END:VCALENDAR\r
";

    #[test]
    fn reads_events_and_repeats() {
        let ev = parse(ICS, at("2026-11-18 00:00"), at("2026-11-24 00:00"));
        let list: Vec<(String, String)> = ev
            .iter()
            .map(|e| (e.title.clone(), e.start.format("%a %H:%M").to_string()))
            .collect();
        assert_eq!(
            list,
            vec![
                ("Design review, v2".to_string(), "Wed 10:00".to_string()),
                ("Stand-up (moved)".to_string(), "Wed 12:00".to_string()),
                ("Stand-up".to_string(), "Mon 09:30".to_string()),
            ]
        );
        assert_eq!(ev[0].attendees, vec!["Priya Shah", "sam@acme.com"]);
        assert_eq!(
            ev[0].link.as_deref(),
            Some("https://meet.google.com/abc-defg-hij")
        );
        assert_eq!(ev[0].end, at("2026-11-18 11:00"));
    }

    #[test]
    fn daily_with_count() {
        let ics = "BEGIN:VEVENT\nUID:x\nSUMMARY:Sync\nDTSTART:20261101T080000\nDTEND:20261101T083000\nRRULE:FREQ=DAILY;INTERVAL=2;COUNT=10\nEND:VEVENT\n";
        let ev = parse(ics, at("2026-11-15 00:00"), at("2026-11-30 00:00"));
        // 1, 3, ..., 19 Nov: from the 15th on, that's 15, 17, 19.
        let days: Vec<u32> = ev.iter().map(|e| e.start.day()).collect();
        assert_eq!(days, vec![15, 17, 19]);
    }

    #[test]
    fn current_and_labels() {
        let e = Event {
            title: "x".into(),
            start: at("2026-11-18 10:00"),
            end: at("2026-11-18 11:00"),
            attendees: vec![],
            link: None,
        };
        assert!(e.is_current(at("2026-11-18 09:55")));
        assert!(!e.is_current(at("2026-11-18 09:40")));
        assert_eq!(e.when(at("2026-11-18 10:30")), "Now · until 11:00");
        assert_eq!(e.when(at("2026-11-17 08:00")), "Tomorrow 10:00");
        assert_eq!(e.when(at("2026-11-18 08:00")), "Today 10:00");
    }
}
