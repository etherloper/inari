//! IPTV playlists: M3U files listing channels, with the `tvg-*` attributes
//! IPTV providers add (guide id, logo, group) and the guide's address in the
//! header. Plain playlists of files, and HLS playlists, are left to mpv.

use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Channel {
    pub name: String,
    pub url: String,
    /// The channel's id in the guide (`tvg-id`).
    pub guide_id: Option<String>,
    /// The channel's name in the guide (`tvg-name`), when it differs.
    pub guide_name: Option<String>,
    pub logo: Option<String>,
    pub group: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChannelList {
    pub channels: Vec<Channel>,
    /// XMLTV guides named in the header (`url-tvg`, `x-tvg-url`).
    pub guide_urls: Vec<String>,
}

impl ChannelList {
    /// The groups, in the order they first appear, with how many channels
    /// each has. One pass, for lists of tens of thousands of channels.
    pub fn group_counts(&self) -> Vec<(&str, usize)> {
        let mut index: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        let mut counts: Vec<(&str, usize)> = Vec::new();
        for group in self.channels.iter().filter_map(|c| c.group.as_deref()) {
            let at = *index.entry(group).or_insert_with(|| {
                counts.push((group, 0));
                counts.len() - 1
            });
            counts[at].1 += 1;
        }
        counts
    }
}

/// Whether `target` (a path or a link) looks like an M3U playlist worth
/// reading before playing: by its extension, or by the query string IPTV
/// panels use (`get.php?…&type=m3u_plus`).
pub fn is_playlist(target: &str) -> bool {
    let path = target.split(['?', '#']).next().unwrap_or(target);
    let extension = Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or("");
    extension.eq_ignore_ascii_case("m3u")
        || extension.eq_ignore_ascii_case("m3u8")
        || target.split_once('?').is_some_and(|(_, query)| {
            query.split('&').any(|pair| pair.to_ascii_lowercase().starts_with("type=m3u"))
        })
}

/// Reads `text` as a channel list. None when it's something mpv plays
/// better by itself: an HLS stream, or a playlist of files with no channel
/// information.
pub fn parse(text: &str, base: &str) -> Option<ChannelList> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut list = ChannelList::default();
    let mut pending: Option<Channel> = None;
    let mut group_line: Option<String> = None;
    let mut tagged = false;

    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if line.starts_with("#EXT-X-") {
            // HLS: a stream, not a list of channels.
            return None;
        }
        if let Some(header) = line.strip_prefix("#EXTM3U") {
            for key in ["url-tvg", "x-tvg-url", "tvg-url"] {
                if let Some(urls) = attribute(header, key) {
                    for url in urls.split(',').map(str::trim).filter(|u| !u.is_empty()) {
                        if !list.guide_urls.iter().any(|u| u == url) {
                            list.guide_urls.push(url.to_owned());
                        }
                    }
                }
            }
        } else if let Some(info) = line.strip_prefix("#EXTINF:") {
            let (attributes, name) = split_extinf(info);
            let channel = Channel {
                name: name.trim().to_owned(),
                guide_id: attribute(attributes, "tvg-id"),
                guide_name: attribute(attributes, "tvg-name"),
                logo: attribute(attributes, "tvg-logo"),
                group: attribute(attributes, "group-title"),
                ..Channel::default()
            };
            tagged |= channel.guide_id.is_some()
                || channel.guide_name.is_some()
                || channel.logo.is_some()
                || channel.group.is_some();
            pending = Some(channel);
        } else if let Some(group) = line.strip_prefix("#EXTGRP:") {
            group_line = Some(group.trim().to_owned()).filter(|g| !g.is_empty());
        } else if !line.starts_with('#') {
            let mut channel = pending.take().unwrap_or_default();
            channel.url = resolve(line, base);
            if channel.group.is_none() {
                channel.group = group_line.clone();
            }
            if channel.name.is_empty() {
                channel.name = channel.guide_name.clone().unwrap_or_else(|| short_name(line));
            }
            list.channels.push(channel);
        }
    }

    let streams =
        !list.channels.is_empty() && list.channels.iter().all(|c| crate::player::is_url(&c.url));
    let channels = tagged || !list.guide_urls.is_empty() || (streams && list.channels.len() > 1);
    channels.then_some(list)
}

/// Splits `-1 tvg-id="a" group-title="b",Name` at the comma that ends the
/// attributes; commas inside quotes don't count.
fn split_extinf(info: &str) -> (&str, &str) {
    let mut quoted = false;
    for (i, c) in info.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => return (&info[..i], &info[i + 1..]),
            _ => {}
        }
    }
    (info, "")
}

/// The value of `key="value"` (or `key=value`) in an attribute list.
fn attribute(attributes: &str, key: &str) -> Option<String> {
    let mut rest = attributes;
    while let Some(at) = rest.find(key) {
        let before = rest[..at].chars().next_back();
        let after = &rest[at + key.len()..];
        rest = after;
        if before.is_some_and(|c| !c.is_whitespace()) {
            continue;
        }
        let Some(value) = after.strip_prefix('=') else { continue };
        let value = match value.strip_prefix('"') {
            Some(quoted) => quoted.split('"').next().unwrap_or(""),
            None => value.split_whitespace().next().unwrap_or(""),
        };
        let value = value.trim();
        return (!value.is_empty()).then(|| value.to_owned());
    }
    None
}

/// An entry as mpv should open it: links as they are, relative entries
/// against the playlist's own folder or address.
fn resolve(entry: &str, base: &str) -> String {
    if crate::player::is_url(entry) || Path::new(entry).is_absolute() {
        return entry.to_owned();
    }
    if crate::player::is_url(base) {
        let base = base.split(['?', '#']).next().unwrap_or(base);
        if let Some(rest) = entry.strip_prefix('/') {
            // Against the host.
            let (scheme, after) = base.split_once("://").unwrap_or(("https", base));
            let host = after.split('/').next().unwrap_or(after);
            return format!("{scheme}://{host}/{rest}");
        }
        let folder = base.rsplit_once('/').map_or(base, |(folder, _)| folder);
        return format!("{folder}/{entry}");
    }
    Path::new(base)
        .parent()
        .map_or_else(|| entry.to_owned(), |dir| dir.join(entry).to_string_lossy().into_owned())
}

fn short_name(entry: &str) -> String {
    let path = entry.split(['?', '#']).next().unwrap_or(entry);
    path.rsplit(['/', '\\']).find(|s| !s.is_empty()).unwrap_or(entry).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const IPTV: &str = r#"#EXTM3U url-tvg="https://epg.example/guide.xml.gz, https://epg.example/b.xml"
#EXTINF:-1 tvg-id="bbc1.uk" tvg-name="BBC One" tvg-logo="https://logo.example/bbc1.png" group-title="UK, General",BBC One HD
https://tv.example/bbc1.m3u8
#EXTINF:-1 tvg-id="" group-title="News",News 24
#EXTVLCOPT:http-user-agent=Foo
https://tv.example/news.ts
#EXTINF:-1,Music
#EXTGRP:Radio
/live/music.m3u8
"#;

    #[test]
    fn reads_channels_and_their_guide() {
        let list = parse(IPTV, "https://tv.example/lists/all.m3u").unwrap();
        assert_eq!(
            list.guide_urls,
            ["https://epg.example/guide.xml.gz", "https://epg.example/b.xml"]
        );
        assert_eq!(list.channels.len(), 3);
        let bbc = &list.channels[0];
        assert_eq!(bbc.name, "BBC One HD");
        assert_eq!(bbc.guide_id.as_deref(), Some("bbc1.uk"));
        assert_eq!(bbc.guide_name.as_deref(), Some("BBC One"));
        assert_eq!(bbc.logo.as_deref(), Some("https://logo.example/bbc1.png"));
        assert_eq!(bbc.group.as_deref(), Some("UK, General"));
        assert_eq!(list.channels[1].guide_id, None);
        assert_eq!(list.channels[2].group.as_deref(), Some("Radio"));
        assert_eq!(list.channels[2].url, "https://tv.example/live/music.m3u8");
        assert_eq!(list.group_counts(), [("UK, General", 1), ("News", 1), ("Radio", 1)]);
    }

    #[test]
    fn leaves_streams_and_file_lists_to_mpv() {
        let hls = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-STREAM-INF:BANDWIDTH=1\nlow.m3u8\n";
        assert_eq!(parse(hls, "https://a.example/x.m3u8"), None);
        let files = "#EXTM3U\n#EXTINF:120,One\none.mkv\n#EXTINF:90,Two\ntwo.mkv\n";
        assert_eq!(parse(files, r"C:\Videos\list.m3u"), None);
    }

    #[test]
    fn untagged_lists_of_streams_are_channels() {
        let text =
            "#EXTM3U\n#EXTINF:-1,One\nhttp://a.example/1\n#EXTINF:-1,Two\nhttp://a.example/2\n";
        let list = parse(text, "list.m3u").unwrap();
        assert_eq!(list.channels[1].name, "Two");
    }

    #[test]
    fn spots_playlists() {
        assert!(is_playlist("https://a.example/list.M3U?token=1"));
        assert!(is_playlist(r"C:\tv\channels.m3u8"));
        assert!(is_playlist("http://panel.example/get.php?username=a&password=b&type=m3u_plus"));
        assert!(!is_playlist("https://a.example/video.mp4"));
    }
}
