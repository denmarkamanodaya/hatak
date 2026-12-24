//! Decisions with no network or disk in them: rights, schedule, sorting and numbered links.
use crate::engine::Kind;
use serde::{Deserialize, Serialize};

/// Most links one batch or playlist can add.
pub const MOST: usize = 500;

/// Hours when downloads may run. `start` and `end` are minutes after midnight, local time. Days run Monday to Sunday.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Schedule { pub on: bool, pub start: u16, pub end: u16, pub days: [bool; 7] }
impl Default for Schedule { fn default() -> Self { Schedule { on: false, start: 60, end: 360, days: [true; 7] } } }
impl Schedule {
    /// A window that crosses midnight belongs to the day it started on. Equal start and end means the whole day.
    pub fn open(&self, day: usize, minute: u16) -> bool {
        if !self.on { return true; }
        if self.start == self.end { return self.days[day]; }
        if self.start < self.end { return self.days[day] && (self.start..self.end).contains(&minute); }
        (self.days[day] && minute >= self.start) || (self.days[(day + 6) % 7] && minute < self.end)
    }
}

/// Today (Monday is 0) and minutes after midnight on this Mac's clock.
pub fn local_now() -> (usize, u16) {
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        (((tm.tm_wday + 6) % 7) as usize, (tm.tm_hour * 60 + tm.tm_min) as u16)
    }
}

/// True only when the site itself names a Creative Commons or public domain licence. Anything unclear is a no.
pub fn is_open(licence: &str) -> bool {
    let l = licence.trim().to_lowercase();
    ["creative commons", "public domain", "cc0", "cc by", "cc-by", "http://creativecommons.org/", "https://creativecommons.org/"].iter().any(|p| l.starts_with(p))
}

/// Folder a finished file is sorted into, or None to leave it in the main folder.
pub fn folder(name: &str) -> Option<&'static str> {
    let ext = std::path::Path::new(name).extension()?.to_str()?.to_lowercase();
    Some(match ext.as_str() {
        "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" => "Video",
        "mp3" | "m4a" | "wav" | "flac" | "aac" | "ogg" | "opus" => "Music",
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "epub" | "csv" | "rtf" | "pages" | "numbers" | "key" | "md" => "Documents",
        "dmg" | "pkg" => "Apps",
        _ => return None,
    })
}

/// The list a download shows under in the window. A video goes by what was asked for,
/// because its title has no file extension until it finishes.
pub fn category(kind: Kind, quality: &str, title: &str) -> &'static str {
    match kind {
        Kind::Video if matches!(quality, "mp3" | "m4a") => "Music",
        Kind::Video => "Video",
        Kind::File | Kind::Auto => folder(title).unwrap_or("Other"),
    }
}

/// The site a link belongs to, for running one video at a time per site.
pub fn site(url: &str) -> String {
    let host = url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_lowercase)).unwrap_or_default();
    host.strip_prefix("www.").unwrap_or(&host).to_string()
}

/// Splits pasted text into links. "page[01-50].tif" becomes 50 links and keeps the zeros.
pub fn expand(text: &str) -> Result<Vec<String>, String> {
    let mut out = vec![];
    for word in text.split_whitespace() {
        match range(word) {
            None => out.push(word.to_string()),
            Some((head, a, b, wide, tail)) => {
                if b < a { return Err(format!("The numbers in {word} run backwards.")); }
                if b - a >= MOST as u64 { return Err(too_many()); }
                out.extend((a..=b).map(|n| format!("{head}{n:0wide$}{tail}")));
            }
        }
        if out.len() > MOST { return Err(too_many()); }
    }
    Ok(out)
}
fn too_many() -> String { format!("Add up to {MOST} links at a time.") }

fn range(word: &str) -> Option<(&str, u64, u64, usize, &str)> {
    word.match_indices('[').find_map(|(i, _)| {
        let (inside, tail) = word[i + 1..].split_once(']')?;
        let (a, b) = inside.split_once('-')?;
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
        if !digits(a) || !digits(b) { return None; }
        Some((&word[..i], a.parse().ok()?, b.parse().ok()?, if a.starts_with('0') { a.len() } else { 1 }, tail))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_handles_plain_and_overnight_windows() {
        let mut s = Schedule { on: true, start: 60, end: 360, days: [true; 7] };
        assert!(s.open(0, 60) && s.open(0, 359) && !s.open(0, 360) && !s.open(0, 59));
        // Friday 23:00 to 02:00 runs into Saturday morning, but not into Friday morning.
        s = Schedule { on: true, start: 1380, end: 120, days: [false, false, false, false, true, false, false] };
        assert!(s.open(4, 1400) && s.open(5, 60) && !s.open(4, 60) && !s.open(5, 1400) && !s.open(5, 120));
        // Sunday night runs into Monday.
        s.days = [false, false, false, false, false, false, true];
        assert!(s.open(0, 10));
        s.on = false;
        assert!(s.open(2, 700));
        s = Schedule { on: true, start: 0, end: 0, days: [true, false, false, false, false, false, false] };
        assert!(s.open(0, 700) && !s.open(1, 700));
    }

    #[test]
    fn only_named_open_licences_count() {
        for l in ["Creative Commons Attribution license (reuse allowed)", "https://creativecommons.org/licenses/by/4.0/", "CC BY-SA 4.0", "Public Domain"] { assert!(is_open(l), "{l}"); }
        for l in ["", "Standard YouTube License", "All rights reserved", "Not Creative Commons", "by", "https://example.com/creativecommons.org/"] { assert!(!is_open(l), "{l}"); }
    }

    #[test]
    fn numbered_links_expand() {
        assert_eq!(expand("http://a/p[08-10].tif\nhttp://b/x").unwrap(), ["http://a/p08.tif", "http://a/p09.tif", "http://a/p10.tif", "http://b/x"]);
        assert_eq!(expand("http://a/[1-2]").unwrap(), ["http://a/1", "http://a/2"]);
        assert_eq!(expand("http://[::1]/f[1-2]").unwrap(), ["http://[::1]/f1", "http://[::1]/f2"]);
        assert_eq!(expand("http://a/[x-y]").unwrap(), ["http://a/[x-y]"]);
        assert_eq!(expand("http://a/[1-500]").unwrap().len(), 500);
        assert!(expand("http://a/[1-501]").is_err() && expand("http://a/[0-99999999999]").is_err() && expand("http://a/[9-1]").is_err());
        assert!(expand("http://a/[1-300] http://b/[1-300]").is_err());
    }

    #[test]
    fn files_sort_by_type() {
        assert_eq!(folder("A.MP4"), Some("Video"));
        assert_eq!(folder("a.m4a"), Some("Music"));
        assert_eq!(folder("a.pdf"), Some("Documents"));
        assert_eq!(folder("a.dmg"), Some("Apps"));
        assert_eq!(folder("a.zip"), None);
        assert_eq!(folder("noext"), None);
    }

    #[test]
    fn downloads_are_listed_by_category() {
        assert_eq!(category(Kind::File, "best", "a.pdf"), "Documents");
        assert_eq!(category(Kind::File, "best", "a.zip"), "Other");
        assert_eq!(category(Kind::Auto, "best", "a.dmg"), "Apps");
        assert_eq!(category(Kind::Video, "best", "Studio walkthrough"), "Video");
        assert_eq!(category(Kind::Video, "1080", "Notes on readme.md"), "Video");
        assert_eq!(category(Kind::Video, "mp3", "Studio walkthrough"), "Music");
    }
}
