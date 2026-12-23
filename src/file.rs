//! Ordinary files: several connections at once, each writing its own piece in place.
use crate::engine::*;
use futures_util::StreamExt;
use reqwest::{header::*, Client, RequestBuilder, StatusCode};
use sha2::{Digest, Sha256};
use std::{fs::File, io::Read, os::unix::fs::FileExt, path::Path, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

const MIN_PIECE: u64 = 1024 * 1024;
const TRIES: u32 = 6;

#[derive(Debug, Clone)]
pub struct Probe { pub name: String, pub total: Option<u64>, pub ranges: bool, pub is_page: bool, pub tag: String }

fn with_ref(r: RequestBuilder, referer: Option<&str>) -> RequestBuilder {
    match referer { Some(v) => r.header(REFERER, v), None => r }
}

pub async fn probe(c: &Client, url: &str, referer: Option<&str>) -> Result<Probe, Fail> {
    let r = with_ref(c.get(url), referer).header(RANGE, "bytes=0-0").send().await.map_err(net_err)?;
    let st = r.status();
    let h = r.headers();
    let text = |k: HeaderName| h.get(k).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let from_range = text(CONTENT_RANGE).rsplit('/').next().and_then(|t| t.parse::<u64>().ok());
    // An empty file answers a range request with 416.
    if !st.is_success() && !(st == StatusCode::RANGE_NOT_SATISFIABLE && from_range == Some(0)) {
        return Err(status_text(st));
    }
    let ranges = st == StatusCode::PARTIAL_CONTENT && from_range.is_some();
    let total = if st == StatusCode::OK { text(CONTENT_LENGTH).parse().ok() } else { from_range };
    let ctype = text(CONTENT_TYPE).to_lowercase();
    let disp = h.get(CONTENT_DISPOSITION).map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned()).unwrap_or_default();
    let stream = ctype.contains("mpegurl") || ctype.contains("dash+xml");
    let is_page = stream || (disp.is_empty() && (ctype.starts_with("text/html") || ctype.starts_with("application/xhtml")));
    let etag = text(ETAG);
    let tag = if etag.is_empty() || etag.starts_with("W/") { text(LAST_MODIFIED) } else { etag };
    let name = disposition_name(&disp).unwrap_or_else(|| name_from_url(r.url().as_str()));
    Ok(Probe { name, total, ranges, is_page, tag })
}

fn disposition_name(d: &str) -> Option<String> {
    let mut plain = None;
    for part in d.split(';').skip(1) {
        let Some((k, v)) = part.split_once('=') else { continue };
        let v = v.trim().trim_matches('"');
        match k.trim().to_lowercase().as_str() {
            "filename*" => if let Some((_, enc)) = v.split_once("''") {
                return Some(clean_name(&percent_encoding::percent_decode_str(enc).decode_utf8_lossy()));
            },
            "filename" if !v.is_empty() => plain = Some(clean_name(v)),
            _ => {}
        }
    }
    plain
}

fn status_text(s: StatusCode) -> Fail {
    let text = match s.as_u16() {
        401 | 403 => "The site refused this link. It may need you to be signed in, or it has expired.".into(),
        404 | 410 => "The file isn't there any more.".into(),
        429 => "The site says there are too many requests. Try again later or use fewer connections.".into(),
        n => format!("The site answered with error {n}."),
    };
    if s.is_server_error() || matches!(s.as_u16(), 408 | 429) { Fail::Retry(text) } else { Fail::Final(text) }
}
fn net_err(e: reqwest::Error) -> Fail {
    Fail::Retry(if e.is_timeout() { "The site took too long to answer." }
    else if e.is_connect() { "Couldn't connect to the site." }
    else { "The connection dropped." }.into())
}
pub fn disk_err(e: std::io::Error) -> Fail {
    Fail::Final(if e.raw_os_error() == Some(libc::ENOSPC) { "The disk is full.".into() } else { format!("Couldn't write the file: {e}") })
}

pub async fn download(e: Arc<Engine>, id: u64, tok: CancellationToken) -> Outcome {
    let job = e.job(id).ok_or(Fail::Stopped)?;
    let p = tokio::select! {
        r = probe(&e.client, &job.url, job.referer.as_deref()) => r?,
        _ = tok.cancelled() => return Err(Fail::Stopped),
    };
    if p.is_page { return Err(Fail::Final("This link opens a web page, not a file. Add it as a video instead.".into())); }

    // Carry on only if it is still the same file and the part file is still there.
    let same = p.ranges && !job.segs.is_empty() && job.total == p.total && job.tag == p.tag
        && job.part.as_ref().is_some_and(|f| f.exists());
    let part = match job.part.clone() {
        Some(f) => f,
        None => free_path(&job.dir, &format!("{}.hatak", p.name), |f| f.exists()),
    };
    if !same {
        let segs = match p.total {
            Some(t) if p.ranges && t > 0 => {
                let n = (e.settings().connections as u64).min(t / MIN_PIECE).max(1);
                (0..n).map(|i| Seg { start: t * i / n, end: t * (i + 1) / n, done: 0, busy: false }).collect()
            }
            _ => vec![],
        };
        let f = File::create(&part).map_err(disk_err)?;
        if let Some(t) = p.total { f.set_len(t).map_err(disk_err)?; }
        e.edit(id, |j| {
            j.done = 0; j.total = p.total; j.tag = p.tag.clone(); j.segs = segs; j.resumable = p.ranges;
            j.part = Some(part.clone()); j.title = p.name.clone();
        });
    }
    e.edit(id, |j| { j.note.clear(); j.segs.iter_mut().for_each(|s| s.busy = false); });
    e.save();

    let f = Arc::new(File::options().write(true).open(&part).map_err(disk_err)?);
    if p.ranges && p.total != Some(0) {
        let mut set = tokio::task::JoinSet::new();
        for i in 0..e.settings().connections {
            set.spawn(worker(e.clone(), id, f.clone(), job.url.clone(), job.referer.clone(), tok.clone(), i));
        }
        let mut why = None;
        while let Some(r) = set.join_next().await {
            if let Ok(Err(m)) = r { why = Some(m); }
        }
        if tok.is_cancelled() { return Err(Fail::Stopped); }
        let left: u64 = e.job(id).ok_or(Fail::Stopped)?.segs.iter().map(Seg::left).sum();
        if left > 0 { return Err(why.unwrap_or_else(|| Fail::Retry("The download stopped early.".into()))); }
    } else {
        whole(&e, id, &f, &job, p.total, &tok).await?;
    }
    f.sync_all().map_err(disk_err)?;
    drop(f);

    finish(&e, id, &part).await
}

/// Checks the checksum if there is one, then moves the finished file into place.
pub async fn finish(e: &Engine, id: u64, part: &Path) -> Outcome {
    let job = e.job(id).ok_or(Fail::Stopped)?;
    if let Some(want) = &job.sha256 {
        e.edit(id, |j| j.note = "Checking".into());
        let path = part.to_path_buf();
        let got = tokio::task::spawn_blocking(move || hash(&path)).await.unwrap().map_err(disk_err)?;
        if got != *want {
            e.edit(id, |j| { j.segs.clear(); j.done = 0; });
            let _ = std::fs::remove_file(part);
            return Err(Fail::Final("The checksum doesn't match, so this file may be damaged or altered. Try again downloads it from the start.".into()));
        }
    }
    place(&job, &job.title, part)
}

fn hash(p: &Path) -> std::io::Result<String> {
    let (mut f, mut h, mut buf) = (File::open(p)?, Sha256::new(), vec![0u8; 1 << 20]);
    loop { let n = f.read(&mut buf)?; if n == 0 { break } h.update(&buf[..n]); }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Next piece to fetch: an idle one, or half of whatever the slowest busy connection has left.
fn claim(e: &Engine, id: u64) -> Option<usize> {
    e.edit(id, |j| {
        if let Some(i) = j.segs.iter().position(|s| !s.busy && s.left() > 0) { j.segs[i].busy = true; return Some(i); }
        let i = (0..j.segs.len()).max_by_key(|&i| j.segs[i].left())?;
        let left = j.segs[i].left();
        if left < 2 * MIN_PIECE || j.segs.len() >= 256 { return None; }
        let end = j.segs[i].end;
        let mid = end - left / 2;
        j.segs[i].end = mid;
        j.segs.push(Seg { start: mid, end, done: 0, busy: true });
        Some(j.segs.len() - 1)
    }).flatten()
}

async fn worker(e: Arc<Engine>, id: u64, f: Arc<File>, url: String, referer: Option<String>, tok: CancellationToken, n: usize) -> Result<(), Fail> {
    tokio::time::sleep(Duration::from_millis(40 * n as u64)).await;
    while let Some(i) = claim(&e, id) {
        let mut tries = 0;
        loop {
            let before = e.edit(id, |j| j.segs[i].done).unwrap_or(0);
            let r = tokio::select! {
                r = piece(&e, id, &f, &url, referer.as_deref(), i) => r,
                _ = tok.cancelled() => return Ok(()),
            };
            let (left, now) = e.edit(id, |j| (j.segs[i].left(), j.segs[i].done)).unwrap_or((0, 0));
            if left == 0 { break; }
            if now > before { tries = 0; }
            tries += 1;
            let err = r.err().unwrap_or_else(|| Fail::Retry("The connection dropped.".into()));
            if tries >= TRIES || !matches!(err, Fail::Retry(_)) {
                e.edit(id, |j| j.segs[i].busy = false);
                return Err(err);
            }
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(400 << tries.min(5))) => {}
                _ = tok.cancelled() => return Ok(()),
            }
        }
        e.edit(id, |j| j.segs[i].busy = false);
    }
    Ok(())
}

async fn piece(e: &Engine, id: u64, f: &File, url: &str, referer: Option<&str>, i: usize) -> Result<(), Fail> {
    let (from, to, tag) = e.edit(id, |j| (j.segs[i].start + j.segs[i].done, j.segs[i].end, j.tag.clone())).ok_or(Fail::Stopped)?;
    let mut req = with_ref(e.client.get(url), referer).header(RANGE, format!("bytes={from}-{}", to - 1));
    if !tag.is_empty() { req = req.header(IF_RANGE, tag); }
    let r = req.send().await.map_err(net_err)?;
    if r.status() == StatusCode::OK { return Err(Fail::Final("The file changed on the site. Remove it and add it again.".into())); }
    if r.status() != StatusCode::PARTIAL_CONTENT { return Err(status_text(r.status())); }
    let start = r.headers().get(CONTENT_RANGE).and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("bytes ")).and_then(|v| v.split('-').next()).and_then(|v| v.parse::<u64>().ok());
    if start != Some(from) { return Err(Fail::Final("The site sent the wrong part of the file.".into())); }
    let mut body = r.bytes_stream();
    let mut at = from;
    while let Some(chunk) = body.next().await {
        let chunk = chunk.map_err(net_err)?;
        e.throttle(chunk.len()).await;
        // The end can move closer if another connection took over the second half.
        let end = e.edit(id, |j| j.segs[i].end).ok_or(Fail::Stopped)?;
        let n = (chunk.len() as u64).min(end.saturating_sub(at)) as usize;
        f.write_all_at(&chunk[..n], at).map_err(disk_err)?;
        at += n as u64;
        let full = e.edit(id, |j| {
            let s = &mut j.segs[i];
            let n = (n as u64).min(s.left());
            s.done += n; j.done += n;
            j.segs[i].left() == 0
        }).ok_or(Fail::Stopped)?;
        if full { break; }
    }
    Ok(())
}

/// For servers that can't send parts: one connection, and it starts over after a pause.
async fn whole(e: &Engine, id: u64, f: &File, job: &Job, total: Option<u64>, tok: &CancellationToken) -> Result<(), Fail> {
    if total == Some(0) { return Ok(()); }
    e.edit(id, |j| { j.done = 0; j.note = "This site doesn't support resume".into(); });
    let go = async {
        let r = with_ref(e.client.get(&job.url), job.referer.as_deref()).send().await.map_err(net_err)?;
        if !r.status().is_success() { return Err(status_text(r.status())); }
        let mut body = r.bytes_stream();
        let mut at = 0u64;
        while let Some(c) = body.next().await {
            let c = c.map_err(net_err)?;
            e.throttle(c.len()).await;
            f.write_all_at(&c, at).map_err(disk_err)?;
            at += c.len() as u64;
            e.edit(id, |j| j.done = at);
        }
        if total.is_some_and(|t| t != at) { return Err(Fail::Retry("The connection dropped.".into())); }
        f.set_len(at).map_err(disk_err)
    };
    tokio::select! { r = go => r, _ = tok.cancelled() => Err(Fail::Stopped) }
}

