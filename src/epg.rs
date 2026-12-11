//! Programme guides in XMLTV, the format IPTV providers publish their EPG
//! in (often gzipped): the channels with their names, then every
//! programme with its channel, start and stop.

use std::collections::{HashMap, HashSet};
use std::io::BufRead;

use anyhow::{Context as _, Result};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use crate::iptv::Channel;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Programme {
    /// Unix seconds.
    pub start: i64,
    pub stop: i64,
    pub title: String,
    pub subtitle: Option<String>,
    pub description: Option<String>,
    pub category: Option<String>,
}

impl Programme {
    pub fn is_on(&self, now: i64) -> bool {
        self.start <= now && now < self.stop
    }

    /// How far through it `now` is, 0 to 1.
    pub fn progress(&self, now: i64) -> f32 {
        let length = (self.stop - self.start).max(1);
        ((now - self.start) as f32 / length as f32).clamp(0.0, 1.0)
    }
}

/// Programmes by guide channel id, each list sorted by start.
#[derive(Debug, Default)]
pub struct Guide {
    schedules: HashMap<String, Vec<Programme>>,
    /// Guide channel ids by lowercased display name, for playlists that
    /// name channels instead of giving their ids.
    ids_by_name: HashMap<String, String>,
    /// Guide channel ids by their id without the feed (see [`base_id`]).
    ids_by_base: HashMap<String, String>,
}

/// A channel id without its feed: `5Cops.us@UK` and `5Cops.us@SD` (the
/// iptv-org convention) are the same channel.
fn base_id(id: &str) -> String {
    id.split('@').next().unwrap_or(id).to_lowercase()
}

/// How much of the past a guide keeps.
const KEEP_PAST: i64 = 6 * 3600;

impl Guide {
    /// The schedule for a playlist channel: by its guide id, the id
    /// without its feed, then by its guide name or name.
    pub fn schedule(&self, channel: &Channel) -> &[Programme] {
        let by_id = channel.guide_id.as_deref().and_then(|id| {
            self.schedules.get(id).or_else(|| {
                self.ids_by_base.get(&base_id(id)).and_then(|id| self.schedules.get(id))
            })
        });
        let by_name = || {
            [channel.guide_name.as_deref(), Some(channel.name.as_str())]
                .into_iter()
                .flatten()
                .find_map(|name| self.ids_by_name.get(&name.to_lowercase()))
                .and_then(|id| self.schedules.get(id))
        };
        by_id.or_else(by_name).map_or(&[], Vec::as_slice)
    }

    /// What's on now and what's next.
    pub fn now_next(
        &self,
        channel: &Channel,
        now: i64,
    ) -> (Option<&Programme>, Option<&Programme>) {
        let schedule = self.schedule(channel);
        let i = schedule.partition_point(|p| p.stop <= now);
        let current = schedule.get(i).filter(|p| p.is_on(now));
        let next = schedule.get(if current.is_some() { i + 1 } else { i });
        (current, next)
    }

    pub fn is_empty(&self) -> bool {
        self.schedules.is_empty()
    }

    /// Adds another guide's programmes; for a channel in both, this one's
    /// are kept.
    pub fn merge(&mut self, other: Guide) {
        for (id, schedule) in other.schedules {
            self.schedules.entry(id).or_insert(schedule);
        }
        for (name, id) in other.ids_by_name {
            self.ids_by_name.entry(name).or_insert(id);
        }
        for (base, id) in other.ids_by_base {
            self.ids_by_base.entry(base).or_insert(id);
        }
    }
}

/// Reads an XMLTV guide, keeping only the channels in `channels` and
/// programmes that haven't long finished (guides run to hundreds of MB).
pub fn parse(input: impl BufRead, channels: &[Channel], now: i64) -> Result<Guide> {
    let wanted_ids: HashSet<&str> = channels.iter().filter_map(|c| c.guide_id.as_deref()).collect();
    let wanted_bases: HashSet<String> = wanted_ids.iter().map(|id| base_id(id)).collect();
    let wanted_names: HashSet<String> = channels
        .iter()
        .flat_map(|c| [c.guide_name.as_deref(), Some(c.name.as_str())])
        .flatten()
        .map(str::to_lowercase)
        .collect();

    let mut reader = Reader::from_reader(input);
    // Text is trimmed once whole: trimming each piece would eat the spaces
    // around "&amp;".
    reader.config_mut().trim_text(false);
    let mut guide = Guide::default();
    // Ids we keep programmes for: wanted ids plus those found by name.
    let mut keep: HashSet<String> = wanted_ids.iter().map(|s| (*s).to_owned()).collect();

    let mut buf = Vec::new();
    let mut channel_id: Option<String> = None;
    let mut programme: Option<(String, Programme)> = None;
    // The element whose text is being read, and that text so far.
    let mut field: Option<Vec<u8>> = None;
    let mut text = String::new();

    loop {
        match reader.read_event_into(&mut buf).context("the guide isn't valid XMLTV")? {
            Event::Start(e) => match e.local_name().as_ref() {
                b"channel" => {
                    channel_id = attr(&e, b"id");
                    if let Some(id) = channel_id.as_ref().filter(|id| !keep.contains(*id)) {
                        let base = base_id(id);
                        if wanted_bases.contains(&base) {
                            keep.insert(id.clone());
                            guide.ids_by_base.entry(base).or_insert_with(|| id.clone());
                        }
                    }
                }
                b"programme" => {
                    programme = start_programme(&e, &keep, now);
                }
                name @ (b"display-name" | b"title" | b"sub-title" | b"desc" | b"category")
                    if channel_id.is_some() || programme.is_some() =>
                {
                    field = Some(name.to_vec());
                    text.clear();
                }
                _ => {}
            },
            Event::Text(e) if field.is_some() => text.push_str(&e.decode().unwrap_or_default()),
            Event::CData(e) if field.is_some() => text.push_str(&e.decode().unwrap_or_default()),
            Event::GeneralRef(e) if field.is_some() => {
                if let Ok(Some(c)) = e.resolve_char_ref() {
                    text.push(c);
                } else {
                    text.push_str(match e.decode().unwrap_or_default().as_ref() {
                        "amp" => "&",
                        "lt" => "<",
                        "gt" => ">",
                        "quot" => "\"",
                        "apos" => "'",
                        _ => "",
                    });
                }
            }
            Event::End(e) => match e.local_name().as_ref() {
                b"channel" => channel_id = None,
                b"programme" => {
                    if let Some((id, p)) = programme.take().filter(|(_, p)| !p.title.is_empty()) {
                        guide.schedules.entry(id).or_default().push(p);
                    }
                }
                name if field.as_deref() == Some(name) => {
                    field = None;
                    let value = text.trim().to_owned();
                    if value.is_empty() {
                        continue;
                    }
                    if let Some((_, p)) = programme.as_mut() {
                        // The first of each is the main language's.
                        match name {
                            b"title" if p.title.is_empty() => p.title = value,
                            b"sub-title" if p.subtitle.is_none() => p.subtitle = Some(value),
                            b"desc" if p.description.is_none() => p.description = Some(value),
                            b"category" if p.category.is_none() => p.category = Some(value),
                            _ => {}
                        }
                    } else if let Some(id) = channel_id.as_ref().filter(|_| name == b"display-name")
                    {
                        let key = value.to_lowercase();
                        if wanted_names.contains(&key) {
                            keep.insert(id.clone());
                            guide.ids_by_name.entry(key).or_insert_with(|| id.clone());
                        }
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    for schedule in guide.schedules.values_mut() {
        schedule.sort_by_key(|p| p.start);
        schedule.dedup_by_key(|p| p.start);
    }
    Ok(guide)
}

fn attr(e: &BytesStart, name: &[u8]) -> Option<String> {
    let value = e.try_get_attribute(name).ok().flatten()?;
    value
        .normalized_value(quick_xml::XmlVersion::Implicit1_0)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

/// A programme for a kept channel that hasn't long finished.
fn start_programme(
    e: &BytesStart,
    keep: &HashSet<String>,
    now: i64,
) -> Option<(String, Programme)> {
    let id = attr(e, b"channel")?;
    if !keep.contains(&id) {
        return None;
    }
    let start = parse_time(&attr(e, b"start")?)?;
    let stop = attr(e, b"stop").and_then(|s| parse_time(&s)).unwrap_or(start + 1800);
    (stop > now - KEEP_PAST && stop > start)
        .then(|| (id, Programme { start, stop, ..Programme::default() }))
}

/// XMLTV's `20250101203000 +0100` (the offset and seconds are optional) as
/// Unix seconds.
pub fn parse_time(text: &str) -> Option<i64> {
    let text = text.trim();
    let (digits, zone) = text.split_once(' ').unwrap_or((text, ""));
    let field = |range: std::ops::Range<usize>| -> Option<i64> {
        digits.get(range).filter(|s| s.bytes().all(|b| b.is_ascii_digit()))?.parse().ok()
    };
    let (year, month, day) = (field(0..4)?, field(4..6)?, field(6..8)?);
    let hour = field(8..10).unwrap_or(0);
    let minute = field(10..12).unwrap_or(0);
    let second = field(12..14).unwrap_or(0);
    let offset = parse_zone(zone.trim()).unwrap_or(0);
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second - offset)
}

/// `+0100` or `-0530` as seconds east of UTC.
fn parse_zone(zone: &str) -> Option<i64> {
    let (sign, digits) = match zone.as_bytes().first()? {
        b'+' => (1, &zone[1..]),
        b'-' => (-1, &zone[1..]),
        _ => return None,
    };
    let digits: String = digits.chars().filter(char::is_ascii_digit).collect();
    let hours: i64 = digits.get(0..2)?.parse().ok()?;
    let minutes: i64 = digits.get(2..4).and_then(|m| m.parse().ok()).unwrap_or(0);
    Some(sign * (hours * 3600 + minutes * 60))
}

/// Days since 1970-01-01 (Howard Hinnant's algorithm).
pub fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// (year, month, day) for days since 1970-01-01.
pub fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (if month <= 2 { yoe + era * 400 + 1 } else { yoe + era * 400 }, month, day)
}

/// The current time in Unix seconds.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// The local time zone's offset from UTC at `time`, in seconds.
#[cfg(windows)]
pub fn local_offset(time: i64) -> i64 {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::Time::SystemTimeToTzSpecificLocalTime;

    let (year, month, day) = civil_from_days(time.div_euclid(86_400));
    let secs = time.rem_euclid(86_400);
    let utc = SYSTEMTIME {
        wYear: year as u16,
        wMonth: month as u16,
        wDayOfWeek: 0,
        wDay: day as u16,
        wHour: (secs / 3600) as u16,
        wMinute: (secs / 60 % 60) as u16,
        wSecond: (secs % 60) as u16,
        wMilliseconds: 0,
    };
    let mut local = utc;
    // SAFETY: both pointers are to live SYSTEMTIMEs; a null zone means the
    // current one.
    if unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) } == 0 {
        return 0;
    }
    let local_secs =
        days_from_civil(i64::from(local.wYear), i64::from(local.wMonth), i64::from(local.wDay))
            * 86_400
            + i64::from(local.wHour) * 3600
            + i64::from(local.wMinute) * 60
            + i64::from(local.wSecond);
    local_secs - time
}

#[cfg(unix)]
pub fn local_offset(time: i64) -> i64 {
    let t = time as libc::time_t;
    let mut tm = unsafe { std::mem::zeroed::<libc::tm>() };
    // SAFETY: `t` and `tm` are live for the call.
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return 0;
    }
    i64::from(tm.tm_gmtoff)
}

/// `time` as a local "21:30".
pub fn clock(time: i64) -> String {
    let local = (time + local_offset(time)).rem_euclid(86_400);
    format!("{:02}:{:02}", local / 3600, local / 60 % 60)
}

/// The local day `time` falls on, as days since 1970-01-01.
pub fn local_day(time: i64) -> i64 {
    (time + local_offset(time)).div_euclid(86_400)
}

/// "Today", "Tomorrow", or "Saturday 14 June", for the local day `day`.
pub fn day_label(day: i64, today: i64) -> String {
    match day - today {
        0 => return "Today".to_owned(),
        1 => return "Tomorrow".to_owned(),
        -1 => return "Yesterday".to_owned(),
        _ => {}
    }
    const WEEKDAYS: [&str; 7] =
        ["Thursday", "Friday", "Saturday", "Sunday", "Monday", "Tuesday", "Wednesday"];
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let (_, month, date) = civil_from_days(day);
    format!("{} {date} {}", WEEKDAYS[day.rem_euclid(7) as usize], MONTHS[(month - 1) as usize])
}

#[cfg(test)]
mod tests {
    use super::*;

    const XMLTV: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<tv>
  <channel id="bbc1.uk"><display-name>BBC One</display-name></channel>
  <channel id="news.uk"><display-name lang="en">News 24</display-name></channel>
  <channel id="other"><display-name>Other</display-name></channel>
  <programme start="20250101200000 +0000" stop="20250101210000 +0000" channel="bbc1.uk">
    <title lang="en">Doctor &amp; Friends</title>
    <title lang="cy">Meddyg</title>
    <sub-title>Part 1</sub-title>
    <desc>An &#8220;episode&#8221;.</desc>
    <category>Drama</category>
  </programme>
  <programme start="20250101210000 +0000" stop="20250101220000 +0000" channel="bbc1.uk">
    <title><![CDATA[The News]]></title>
  </programme>
  <programme start="20250101200000 +0100" stop="20250101203000 +0100" channel="news.uk">
    <title>Headlines</title>
  </programme>
  <programme start="20250101200000 +0000" stop="20250101210000 +0000" channel="other">
    <title>Skipped</title>
  </programme>
</tv>"#;

    fn channel(name: &str, id: Option<&str>) -> Channel {
        Channel { name: name.into(), guide_id: id.map(Into::into), ..Channel::default() }
    }

    #[test]
    fn reads_programmes_for_playlist_channels() {
        let channels = [channel("BBC One HD", Some("bbc1.uk")), channel("News 24", None)];
        let start = parse_time("20250101200000 +0000").unwrap();
        let guide = parse(XMLTV.as_bytes(), &channels, start).unwrap();

        let bbc = guide.schedule(&channels[0]);
        assert_eq!(bbc.len(), 2);
        assert_eq!(bbc[0].title, "Doctor & Friends");
        assert_eq!(bbc[0].subtitle.as_deref(), Some("Part 1"));
        assert_eq!(bbc[0].description.as_deref(), Some("An \u{201c}episode\u{201d}."));
        assert_eq!(bbc[0].category.as_deref(), Some("Drama"));
        assert_eq!(bbc[1].title, "The News");

        // Matched by its display name, since the playlist gives no id.
        let news = guide.schedule(&channels[1]);
        assert_eq!(news.len(), 1);
        assert_eq!(news[0].start, start - 3600);

        assert!(guide.schedule(&channel("Other", Some("other-id"))).is_empty());
        let (now, next) = guide.now_next(&channels[0], start + 600);
        assert_eq!(now.map(|p| p.title.as_str()), Some("Doctor & Friends"));
        assert_eq!(next.map(|p| p.title.as_str()), Some("The News"));
    }

    #[test]
    fn matches_ids_across_feeds() {
        let xml = r#"<tv><channel id="5Cops.us@SD"><display-name>5 Cops</display-name></channel>
            <programme start="20250101200000 +0000" stop="20250101210000 +0000" channel="5Cops.us@SD">
            <title>Episode</title></programme></tv>"#;
        let channels = [channel("5 Cops UK", Some("5Cops.us@UK"))];
        let guide = parse(xml.as_bytes(), &channels, 0).unwrap();
        assert_eq!(guide.schedule(&channels[0]).len(), 1);
    }

    /// Reads a real playlist and guide: `INARI_TEST_M3U` and
    /// `INARI_TEST_EPG` (paths), and says how many channels have a schedule.
    #[test]
    #[ignore = "needs a real playlist and guide"]
    fn matches_a_real_guide() {
        let m3u = std::env::var("INARI_TEST_M3U").unwrap();
        let epg = std::env::var("INARI_TEST_EPG").unwrap();
        let text = std::fs::read_to_string(&m3u).unwrap();
        let list = crate::iptv::parse(&text, &m3u).unwrap();
        let started = std::time::Instant::now();
        let file = crate::net::open_maybe_gzipped(std::path::Path::new(&epg)).unwrap();
        let guide = parse(file, &list.channels, now()).unwrap();
        let matched: Vec<_> =
            list.channels.iter().filter(|c| !guide.schedule(c).is_empty()).collect();
        println!(
            "{} of {} channels have a schedule; read in {:?}",
            matched.len(),
            list.channels.len(),
            started.elapsed()
        );
        for c in matched.iter().take(5) {
            let (on, next) = guide.now_next(c, now());
            println!(
                "{}: now {:?}, next {:?}",
                c.name,
                on.map(|p| (&p.title, clock(p.start), clock(p.stop))),
                next.map(|p| (&p.title, clock(p.start)))
            );
        }
        assert!(!matched.is_empty());
    }

    #[test]
    fn parses_xmltv_times() {
        assert_eq!(parse_time("19700101000000 +0000"), Some(0));
        assert_eq!(parse_time("19700101010000 +0100"), Some(0));
        assert_eq!(parse_time("20000301000000"), Some(951_868_800));
        assert_eq!(parse_time("202501"), None);
    }

    #[test]
    fn round_trips_dates() {
        for days in [-1, 0, 59, 10_957, 20_000] {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days);
        }
        assert_eq!(day_label(20_100, 20_100), "Today");
        assert_eq!(day_label(0, 10), "Thursday 1 January");
    }
}
