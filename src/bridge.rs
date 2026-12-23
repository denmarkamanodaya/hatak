//! Lets the Chrome extension hand links to the app. Listens on this computer only and needs the pairing code.
use crate::{engine::*, file};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::{TcpListener, TcpStream}};

pub const PORT: u16 = 47615;

pub async fn serve(e: Arc<Engine>, l: TcpListener, on_link: impl Fn(Value) + Send + Sync + 'static) {
    let on_link = Arc::new(on_link);
    loop {
        let Ok((s, _)) = l.accept().await else { continue };
        let (e, f) = (e.clone(), on_link.clone());
        tokio::spawn(async move { let _ = tokio::time::timeout(Duration::from_secs(40), handle(e, s, &*f)).await; });
    }
}

async fn handle(e: Arc<Engine>, mut s: TcpStream, on_link: &(dyn Fn(Value) + Send + Sync)) {
    let mut buf = Vec::new();
    let head_end = loop {
        let mut t = [0u8; 4096];
        match s.read(&mut t).await { Ok(n) if n > 0 => buf.extend_from_slice(&t[..n]), _ => return }
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") { break i; }
        if buf.len() > 16_384 { return; }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let first = head.lines().next().unwrap_or("").to_string();
    let get = |k: &str| head.lines().skip(1).filter_map(|l| l.split_once(':')).find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.trim().to_string()).unwrap_or_default();
    let len: usize = get("content-length").parse().unwrap_or(0);
    let (code, body) = if len > 65_536 { (413, json!({"error": "too large"})) }
    else if !same(get("x-hatak-token").as_bytes(), e.settings().token.as_bytes()) { (401, json!({"error": "wrong pairing code"})) }
    else {
        let mut b = buf[head_end + 4..].to_vec();
        while b.len() < len { let mut t = [0u8; 4096]; match s.read(&mut t).await { Ok(n) if n > 0 => b.extend_from_slice(&t[..n]), _ => return } }
        if first.starts_with("GET /ping ") { (200, json!({"ok": true})) }
        else if first.starts_with("POST /add ") { add(&e, serde_json::from_slice(&b).unwrap_or(Value::Null), on_link).await }
        else { (404, json!({"error": "not found"})) }
    };
    let body = body.to_string();
    let _ = s.write_all(format!("HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
    let _ = s.shutdown().await;
}

fn same(a: &[u8], b: &[u8]) -> bool { a.len() == b.len() && a.iter().zip(b).fold(0, |x, (p, q)| x | (p ^ q)) == 0 }

async fn add(e: &Engine, v: Value, on_link: &(dyn Fn(Value) + Send + Sync)) -> (u16, Value) {
    let url = match check_url(v["url"].as_str().unwrap_or("")) { Ok(u) => u, Err(m) => return (400, json!({"error": m})) };
    let referer = v["referer"].as_str().map(String::from);
    if v["capture"] == true {
        // Only take over a browser download if the app can really fetch it by itself.
        match file::probe(&e.client, &url, referer.as_deref()).await {
            Ok(p) if !p.is_page => {}
            _ => return (409, json!({"error": "keep it in the browser"})),
        }
        return match e.add(NewJob { url, kind: Some(Kind::File), referer, ..Default::default() }) {
            Ok(id) => (200, json!({"id": id})), Err(m) => (400, json!({"error": m})),
        };
    }
    on_link(json!({"url": url, "referer": referer}));
    (200, json!({"ok": true}))
}
