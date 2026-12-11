//! Xtream Codes accounts: the IPTV panel API most providers run. An
//! account is a server, a username and a password; its live channels and
//! their categories come from `player_api.php`, and its guide from
//! `xmltv.php`.
//!
//! Inari keeps an account as the address of its `player_api.php` with the
//! username and password in the query, the same way providers hand out
//! `get.php` playlist links, so it fits in the recent list like any link.

use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::Value;
use std::collections::HashMap;

use crate::iptv::{Channel, ChannelList};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    /// `http://host:port`, with no trailing slash.
    pub server: String,
    pub username: String,
    pub password: String,
}

impl Account {
    /// An account from what someone typed: the server may lack its scheme
    /// or carry a path (`host:8080/`, `http://host/player_api.php`).
    pub fn new(server: &str, username: &str, password: &str) -> Option<Self> {
        let server = server.trim().trim_end_matches('/');
        let username = username.trim();
        if server.is_empty() || username.is_empty() || password.is_empty() {
            return None;
        }
        let server = if crate::player::is_url(server) {
            server.to_owned()
        } else {
            format!("http://{server}")
        };
        let (scheme, rest) = server.split_once("://")?;
        let host = rest.split(['/', '?', '#']).next().filter(|h| !h.is_empty())?;
        Some(Self {
            server: format!("{scheme}://{host}"),
            username: username.to_owned(),
            password: password.to_owned(),
        })
    }

    /// The account in a link (`player_api.php` or `get.php`), if it is one.
    pub fn from_url(url: &str) -> Option<Self> {
        if !crate::player::is_url(url) {
            return None;
        }
        let (address, query) = url.split_once('?')?;
        let (server, script) = address.rsplit_once('/')?;
        if !matches!(script, "player_api.php" | "get.php") {
            return None;
        }
        let query = parse_query(query);
        Self::new(server, query.get("username")?, query.get("password")?)
    }

    /// The link Inari keeps the account as.
    pub fn url(&self) -> String {
        self.api(&[])
    }

    /// `host` as shown to people, without the credentials.
    pub fn host(&self) -> &str {
        self.server.split_once("://").map_or(&self.server, |(_, host)| host)
    }

    fn api(&self, extra: &[(&str, &str)]) -> String {
        let mut url = format!(
            "{}/player_api.php?username={}&password={}",
            self.server,
            encode(&self.username),
            encode(&self.password)
        );
        for (key, value) in extra {
            url.push_str(&format!("&{key}={}", encode(value)));
        }
        url
    }

    pub fn guide_url(&self) -> String {
        format!(
            "{}/xmltv.php?username={}&password={}",
            self.server,
            encode(&self.username),
            encode(&self.password)
        )
    }

    fn stream_url(&self, id: &str, extension: &str) -> String {
        format!(
            "{}/live/{}/{}/{id}.{extension}",
            self.server,
            encode(&self.username),
            encode(&self.password)
        )
    }
}

/// Signs in and lists the account's live channels. Blocking.
pub fn load(account: &Account) -> Result<ChannelList> {
    let info = get_json(&account.api(&[]))?;
    let user = info.get("user_info").ok_or_else(|| anyhow!("this isn't an Xtream server"))?;
    if !truthy(user.get("auth")) {
        bail!("the server didn't accept this username and password");
    }
    if let Some(status) = user.get("status").and_then(Value::as_str)
        && !status.eq_ignore_ascii_case("active")
    {
        bail!("the account is {}", status.to_lowercase());
    }
    let formats: Vec<String> = user
        .get("allowed_output_formats")
        .and_then(Value::as_array)
        .map(|f| f.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default();
    // HLS reconnects by itself; raw MPEG-TS is the fallback.
    let extension =
        if formats.is_empty() || formats.iter().any(|f| f == "m3u8") { "m3u8" } else { "ts" };

    let categories: HashMap<String, String> =
        get_json(&account.api(&[("action", "get_live_categories")]))?
            .as_array()
            .map(|list| {
                list.iter()
                    .filter_map(|c| {
                        Some((text(c.get("category_id"))?, text(c.get("category_name"))?))
                    })
                    .collect()
            })
            .unwrap_or_default();
    let streams = get_json(&account.api(&[("action", "get_live_streams")]))?;
    let streams = streams.as_array().ok_or_else(|| anyhow!("the server sent no channel list"))?;

    let channels = streams
        .iter()
        .filter_map(|s| {
            let id = text(s.get("stream_id"))?;
            Some(Channel {
                name: text(s.get("name")).unwrap_or_else(|| id.clone()),
                url: account.stream_url(&id, extension),
                guide_id: text(s.get("epg_channel_id")),
                guide_name: None,
                logo: text(s.get("stream_icon")).filter(|l| crate::player::is_url(l)),
                group: text(s.get("category_id")).and_then(|c| categories.get(&c).cloned()),
            })
        })
        .collect();
    Ok(ChannelList { channels, guide_urls: vec![account.guide_url()] })
}

fn get_json(url: &str) -> Result<Value> {
    let output = crate::net::curl()
        .args(["--silent", "--show-error", "--location", "--fail", "--compressed"])
        .args(["--connect-timeout", "15", "--max-time", "120", "--user-agent", "Inari"])
        .arg(url)
        .output()
        .context("couldn't run curl")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        // curl's message names the address, password and all.
        let message = stderr.trim().trim_start_matches("curl: ");
        let message = message.split(" for http").next().unwrap_or(message);
        bail!("{message}");
    }
    serde_json::from_slice(&output.stdout).context("the server's answer wasn't readable")
}

/// A JSON value as text: panels send ids as strings or numbers.
fn text(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(s) => Some(s.trim().to_owned()).filter(|s| !s.is_empty()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn truthy(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().is_some_and(|n| n != 0),
        Some(Value::String(s)) => s != "0" && !s.is_empty(),
        _ => false,
    }
}

/// Percent-encodes a query value.
fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(b) => {
                        out.push(b);
                        i += 3;
                        continue;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            b'+' => out.push(b' '),
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_query(query: &str) -> HashMap<String, String> {
    query
        .split('#')
        .next()
        .unwrap_or_default()
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(k, v)| (decode(k).to_lowercase(), decode(v)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_accounts_from_what_people_type() {
        let account = Account::new(" provider.example:8080/ ", "me", "p@ss word").unwrap();
        assert_eq!(account.server, "http://provider.example:8080");
        assert_eq!(account.host(), "provider.example:8080");
        assert_eq!(
            account.url(),
            "http://provider.example:8080/player_api.php?username=me&password=p%40ss%20word"
        );
        assert_eq!(Account::from_url(&account.url()), Some(account.clone()));
        assert_eq!(
            account.stream_url("42", "ts"),
            "http://provider.example:8080/live/me/p%40ss%20word/42.ts"
        );
        assert_eq!(Account::new("", "me", "x"), None);
    }

    #[test]
    fn recognises_playlist_links_as_accounts() {
        let link = "http://tv.example:80/get.php?username=a&password=b&type=m3u_plus&output=ts";
        let account = Account::from_url(link).unwrap();
        assert_eq!((account.username.as_str(), account.password.as_str()), ("a", "b"));
        assert_eq!(Account::from_url("http://tv.example/list.m3u"), None);
        assert_eq!(Account::from_url("http://tv.example/get.php?type=m3u"), None);
    }

    #[test]
    fn reads_ids_as_text() {
        let json: Value = serde_json::json!({"a": 5, "b": " x ", "c": "", "d": null});
        assert_eq!(text(json.get("a")).as_deref(), Some("5"));
        assert_eq!(text(json.get("b")).as_deref(), Some("x"));
        assert_eq!(text(json.get("c")), None);
        assert_eq!(text(json.get("d")), None);
        assert!(truthy(Some(&serde_json::json!(1))));
        assert!(!truthy(Some(&serde_json::json!("0"))));
    }
}
