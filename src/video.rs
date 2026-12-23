//! Video pages: yt-dlp finds and fetches the pieces, FFmpeg joins them.
use crate::{engine::*, rules::MOST};
use serde::Serialize;
use serde_json::Value;
use std::{collections::HashSet, path::{Path, PathBuf}, process::Stdio, sync::{Arc, Mutex}, time::Duration};
use tokio::{io::{AsyncBufReadExt, AsyncRead, BufReader}, process::Command};
use tokio_util::sync::CancellationToken;

static GROUPS: Mutex<Vec<i32>> = Mutex::new(Vec::new());
pub fn kill_all() { for g in GROUPS.lock().unwrap().iter() { unsafe { libc::killpg(*g, libc::SIGKILL); } } }

/// Kills yt-dlp and any FFmpeg it started when dropped.
pub struct Group(i32);
impl Group { pub fn new(pid: i32) -> Self { GROUPS.lock().unwrap().push(pid); Group(pid) } }
impl Drop for Group {
    fn drop(&mut self) {
        unsafe { libc::killpg(self.0, libc::SIGKILL); }
        GROUPS.lock().unwrap().retain(|g| *g != self.0);
    }
}

#[derive(Serialize, Debug, Clone)]
pub struct VideoInfo { pub title: String, pub site: String, pub seconds: Option<f64>, pub heights: Vec<u64>, pub subs: bool, pub has_video: bool, pub licence: Option<String> }
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Item { pub url: String, pub title: String, pub seconds: Option<f64> }
#[derive(Serialize, Debug, Clone)]
pub struct Playlist { pub title: String, pub site: String, pub items: Vec<Item>, pub more: bool }
pub enum Look { One(VideoInfo), Many(Playlist) }

pub fn work_dir(dir: &Path, id: u64) -> PathBuf { dir.join(format!(".hatak-{id}")) }

/// Apps opened from Finder don't see the shell PATH, so look in the usual places.
fn js_runtime() -> Option<String> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let mut nodes: Vec<PathBuf> = std::fs::read_dir(home.join(".nvm/versions/node")).into_iter().flatten().flatten().map(|d| d.path()).collect();
    nodes.sort_by_key(|p| p.file_name().and_then(|n| n.to_str()).and_then(|n| n.trim_start_matches('v').split('.').next()?.parse::<u32>().ok()));
    let mut list = vec![("deno", home.join(".deno/bin/deno"))];
    for d in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/opt/node22/bin"] {
        for n in ["deno", "node"] { list.push((n, Path::new(d).join(n))); }
    }
    if let Some(n) = nodes.last() { list.insert(1, ("node", n.join("bin/node"))); }
    list.push(("bun", home.join(".bun/bin/bun")));
    list.into_iter().find(|(_, p)| p.exists()).map(|(n, p)| format!("{n}:{}", p.display()))
}

fn command(t: &Tools) -> Command {
    let mut c = Command::new(&t.ytdlp);
    c.args(["--ignore-config", "--no-playlist", "--no-warnings", "--color", "never", "--encoding", "utf-8"]);
    c.arg("--ffmpeg-location").arg(&t.ffmpeg);
    if let Some(js) = js_runtime() { c.args(["--js-runtimes", &js]); }
    own_group(&mut c);
    c
}
/// Its own process group, so stopping it also stops anything it started.
pub fn own_group(c: &mut Command) {
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0).kill_on_drop(true);
}

fn explain(err: &str) -> Fail {
    let line = err.lines().rev().find(|l| l.contains("ERROR")).or_else(|| err.lines().last()).unwrap_or("").trim();
    let low = line.to_lowercase();
    let has = |list: &[&str]| list.iter().any(|w| low.contains(w));
    if has(&["drm"]) { return Fail::Final("This video is copy-protected, so hatak can't save it.".into()); }
    if has(&["unsupported url"]) { return Fail::Final("No video found on that page.".into()); }
    if has(&["not a bot"]) { return Fail::Final("The site wants to check you're not a bot. Try again later.".into()); }
    if has(&["log in", "login", "sign in", "private"]) { return Fail::Final("This video needs an account, so hatak can't reach it.".into()); }
    if has(&["http error 429"]) { return Fail::Retry("The site says there are too many requests.".into()); }
    if has(&["http error 403"]) { return Fail::Final("The site refused this video. Updating the video tool in Settings may help.".into()); }
    if line.is_empty() { return Fail::Final("The video tool stopped without a reason. Try updating it in Settings.".into()); }
    if has(&["http error 5", "timed out", "connection reset", "connection refused", "connection aborted", "failed to resolve", "temporary failure"]) { return Fail::Retry("The connection dropped.".into()); }
    let s = line.trim_start_matches("ERROR:").trim();
    Fail::Final(s.split("; please report").next().unwrap_or(s).chars().take(240).collect())
}

async fn json(t: &Tools, args: &[&str], url: &str) -> Result<Value, Fail> {
    let child = command(t).args(args).args(["-J", "--", url]).spawn().map_err(|_| missing())?;
    let _g = Group::new(child.id().unwrap_or(0) as i32);
    let out = tokio::time::timeout(Duration::from_secs(120), child.wait_with_output()).await
        .map_err(|_| Fail::Retry("The site took too long to answer.".into()))?.map_err(|e| Fail::Final(e.to_string()))?;
    if !out.status.success() { return Err(explain(&String::from_utf8_lossy(&out.stderr))); }
    serde_json::from_slice(&out.stdout).map_err(|_| Fail::Final("Couldn't read the video details.".into()))
}
fn missing() -> Fail { Fail::Final("The video tool is missing. Run build.command again.".into()) }

/// Details of one video.
pub async fn info(t: &Tools, url: &str) -> Result<VideoInfo, Fail> { Ok(parse(&json(t, &["--playlist-items", "1"], url).await?)) }

/// Finds out whether a page holds one video or a playlist.
pub async fn look(t: &Tools, url: &str) -> Result<Look, Fail> {
    // One extra item shows whether the playlist goes past the limit.
    let v = json(t, &["--flat-playlist", "--playlist-items", &format!("1:{}", MOST + 1)], url).await?;
    if !v["entries"].is_array() { return Ok(Look::One(parse(&v))); }
    let p = playlist(&v);
    if p.items.len() > 1 { Ok(Look::Many(p)) } else { info(t, url).await.map(Look::One) }
}

fn playlist(v: &Value) -> Playlist {
    fn walk(v: &Value, seen: &mut HashSet<String>, out: &mut Vec<Item>) {
        for x in v["entries"].as_array().into_iter().flatten() {
            if x["entries"].is_array() { walk(x, seen, out); continue; }
            let linked = x["_type"].as_str().is_some_and(|t| t.starts_with("url"));
            let Some(url) = x[if linked { "url" } else { "webpage_url" }].as_str().and_then(|u| web_url(u).ok()) else { continue };
            if !seen.insert(url.clone()) { continue; }
            let title = x["title"].as_str().map(String::from).unwrap_or_else(|| name_from_url(&url));
            out.push(Item { url, title, seconds: x["duration"].as_f64() });
        }
    }
    let mut items = vec![];
    walk(v, &mut HashSet::new(), &mut items);
    let more = items.len() > MOST;
    items.truncate(MOST);
    Playlist { title: v["title"].as_str().unwrap_or("Playlist").into(), site: v["extractor_key"].as_str().unwrap_or("").into(), items, more }
}

fn parse(v: &Value) -> VideoInfo {
    // Some sites, such as archive.org, put the licence on the page and not on each video.
    let page = v["license"].as_str();
    let v = v["entries"].as_array().and_then(|a| a.first()).unwrap_or(v);
    let fm = v["formats"].as_array().cloned().unwrap_or_default();
    let mut h: Vec<u64> = fm.iter().filter(|f| f["vcodec"] != "none").filter_map(|f| f["height"].as_u64()).collect::<HashSet<_>>().into_iter().collect();
    h.sort_unstable_by(|a, b| b.cmp(a));
    VideoInfo {
        title: v["title"].as_str().unwrap_or("Video").into(),
        site: v["extractor_key"].as_str().unwrap_or("").into(),
        seconds: v["duration"].as_f64(), heights: h,
        subs: v["subtitles"].as_object().is_some_and(|o| !o.is_empty()),
        has_video: fm.is_empty() || fm.iter().any(|f| f["vcodec"] != "none"),
        licence: v["license"].as_str().or(page).map(String::from),
    }
}

fn quality_args(q: &str) -> Vec<String> {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    match q {
        "mp3" => s(&["-f", "ba/b", "-x", "--audio-format", "mp3", "--audio-quality", "0"]),
        "m4a" => s(&["-f", "ba[ext=m4a]/ba/b", "-x", "--audio-format", "m4a"]),
        // H.264 up to 1080p plays in QuickTime; above that sites only offer newer formats.
        _ => match q.parse::<u32>() {
            Ok(h) => s(&["-f", "bv*+ba/b", "-S", &format!("res:{h},vcodec:h264,acodec:aac"), "--merge-output-format", "mp4"]),
            Err(_) => s(&["-f", "bv*+ba/b", "--merge-output-format", "mp4"]),
        },
    }
}

pub async fn tail(r: impl AsyncRead + Unpin) -> String {
    let (mut out, mut l) = (String::new(), BufReader::new(r).lines());
    while let Ok(Some(s)) = l.next_line().await { out.push_str(&s); out.push('\n'); if out.len() > 60_000 { out = out.split_off(out.char_indices().find(|(i, _)| *i > 30_000).unwrap().0); } }
    out
}

pub async fn download(e: Arc<Engine>, id: u64, tok: CancellationToken) -> Outcome {
    let job = e.job(id).ok_or(Fail::Stopped)?;
    let set = e.settings();
    let work = work_dir(&job.dir, id);
    std::fs::create_dir_all(&work).map_err(|x| Fail::Final(format!("Can't use the save folder: {x}")))?;
    e.edit(id, |j| { j.note = "Finding the video".into(); j.done = 0; j.total = None; j.resumable = true; });

    let mut c = command(&e.tools);
    c.args(quality_args(&job.quality));
    c.args(["--playlist-items", "1", "--continue", "--newline", "--progress", "--no-quiet", "--no-mtime", "--concurrent-fragments", &set.connections.to_string()]);
    c.args(["--progress-template", "download:HTK|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s|%(progress.eta)s"]);
    c.args(["--print", "before_dl:HTKNAME|%(title)s", "--print", "after_move:HTKFILE|%(filepath)s"]);
    c.arg("-P").arg(&work).args(["-o", "%(title).150B.%(ext)s"]);
    if set.limit_kb > 0 { c.args(["--limit-rate", &format!("{}K", set.limit_kb)]); }
    if job.subs { c.args(["--write-subs", "--sub-langs", "en.*,fil,tl", "--embed-subs"]); }
    if let Some(r) = &job.referer { c.args(["--referer", r]); }
    c.arg("--").arg(&job.url);

    let mut child = c.spawn().map_err(|_| missing())?;
    let group = Group::new(child.id().unwrap_or(0) as i32);
    let errs = tokio::spawn(tail(child.stderr.take().unwrap()));
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut file: Option<PathBuf> = None;
    loop {
        let l = tokio::select! { l = lines.next_line() => l, _ = tok.cancelled() => { drop(group); let _ = child.wait().await; return Err(Fail::Stopped) } };
        let Ok(Some(l)) = l else { break };
        if let Some(p) = l.strip_prefix("HTK|") {
            let v: Vec<Option<f64>> = p.split('|').map(|x| x.trim().parse().ok()).collect();
            e.edit(id, |j| if j.status == Status::Running {
                j.note.clear();
                j.done = v.first().copied().flatten().unwrap_or(0.0) as u64;
                j.total = v.get(1).copied().flatten().or(v.get(2).copied().flatten()).map(|t| t as u64);
                j.speed = v.get(3).copied().flatten().unwrap_or(0.0);
                j.eta = v.get(4).copied().flatten().map(|t| t as u64);
            });
        } else if let Some(t) = l.strip_prefix("HTKNAME|") { e.edit(id, |j| j.title = t.into()); }
        else if let Some(t) = l.strip_prefix("HTKFILE|") { file = Some(t.into()); }
        else if l.starts_with("[Merger]") || l.starts_with("[ExtractAudio]") { e.edit(id, |j| { j.note = "Joining video and audio".into(); j.speed = 0.0; j.eta = None; }); }
    }
    let ok = child.wait().await.map(|s| s.success()).unwrap_or(false);
    drop(group);
    let err = errs.await.unwrap_or_default();
    let Some(got) = file.filter(|f| ok && f.exists()) else { return Err(explain(&err)) };
    let name = got.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let out = place(&job, &name, &got)?;
    let _ = std::fs::remove_dir_all(&work);
    Ok(out)
}

pub async fn version(t: &Tools) -> String {
    match Command::new(&t.ytdlp).arg("--version").output().await {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().into(),
        _ => "missing".into(),
    }
}
pub async fn update(t: &Tools) -> Result<String, String> {
    let o = Command::new(&t.ytdlp).args(["--ignore-config", "-U"]).output().await.map_err(|e| e.to_string())?;
    if o.status.success() { Ok(version(t).await) } else { Err(explain(&String::from_utf8_lossy(&o.stderr)).text()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn playlists_flatten_dedupe_and_stop_at_the_limit() {
        let e = |n: usize| json!({"_type": "url", "url": format!("https://a.test/{n}"), "title": format!("t{n}")});
        let p = playlist(&json!({"title": "P", "entries": [e(1), {"_type": "playlist", "entries": [e(2), e(1)]}, {"_type": "url", "url": "file:///etc/passwd"}]}));
        assert_eq!(p.items.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), ["t1", "t2"]);
        assert!(!p.more);
        let p = playlist(&json!({"entries": (0..MOST + 1).map(e).collect::<Vec<_>>()}));
        assert!(p.items.len() == MOST && p.more);
    }

    #[test]
    fn licence_comes_from_the_video_or_else_its_page() {
        let l = |v| parse(&v).licence;
        assert_eq!(l(json!({"license": "page", "entries": [{"title": "a"}]})).as_deref(), Some("page"));
        assert_eq!(l(json!({"license": "page", "entries": [{"license": "own"}]})).as_deref(), Some("own"));
        assert_eq!(l(json!({"title": "a"})), None);
    }

    #[test]
    fn only_passing_problems_are_retried() {
        for t in ["ERROR: HTTP Error 429: Too Many Requests", "ERROR: HTTP Error 503", "ERROR: read timed out"] { assert!(matches!(explain(t), Fail::Retry(_)), "{t}"); }
        for t in ["ERROR: This video is DRM protected", "ERROR: HTTP Error 403: Forbidden", "ERROR: Sign in to confirm you're not a bot", "ERROR: Unsupported URL: x", ""] { assert!(matches!(explain(t), Fail::Final(_)), "{t}"); }
    }
}
