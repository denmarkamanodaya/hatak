use hatak_core::{bridge, engine::*, file, video};
use sha2::{Digest, Sha256};
use std::{io::{BufRead, BufReader}, path::{Path, PathBuf}, process::{Child, Command, Stdio}, sync::Arc, time::{Duration, Instant}};

struct Web { child: Child, port: String, root: PathBuf }
impl Drop for Web { fn drop(&mut self) { let _ = self.child.kill(); let _ = std::fs::remove_dir_all(&self.root); } }
fn web(name: &str) -> Web {
    let root = std::env::temp_dir().join(format!("hatak-test-{name}-{}", std::process::id()));
    std::fs::create_dir_all(root.join("www")).unwrap();
    std::fs::create_dir_all(root.join("out")).unwrap();
    let mut child = Command::new("python3").arg("tests/server.py").arg(root.join("www")).stdout(Stdio::piped()).spawn().unwrap();
    let mut port = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut port).unwrap();
    Web { child, port: port.trim().into(), root }
}
impl Web {
    fn url(&self, p: &str) -> String { format!("http://127.0.0.1:{}/{p}", self.port) }
    fn blob(&self, name: &str, mb: usize) -> Vec<u8> {
        let mut x = 7u64;
        let v: Vec<u8> = (0..mb * 1_000_003).map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x as u8 }).collect();
        std::fs::write(self.root.join("www").join(name), &v).unwrap();
        v
    }
    fn engine(&self) -> Arc<Engine> {
        let env = |k: &str| std::env::var_os(k).map(PathBuf::from).unwrap_or_default();
        let e = Engine::new(self.root.join("data"), Tools { ytdlp: env("HATAK_YTDLP"), ffmpeg: env("HATAK_FFMPEG") });
        let mut s = e.settings(); s.dir = self.root.join("out"); e.set_settings(s).unwrap();
        tokio::spawn(e.clone().run());
        e
    }
}
fn new(url: String) -> NewJob { NewJob { url, ..Default::default() } }
async fn until(e: &Engine, id: u64, secs: u64, f: impl Fn(&Job) -> bool) -> Job {
    let t = Instant::now();
    loop {
        let j = e.job(id).unwrap();
        if f(&j) { return j; }
        assert!(t.elapsed() < Duration::from_secs(secs), "timed out: {:?} {} {}", j.status, j.note, j.done);
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}
fn ended(j: &Job) -> bool { matches!(j.status, Status::Done | Status::Error) }
fn sha(b: &[u8]) -> String { Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect() }
fn read(p: &Path) -> Vec<u8> { std::fs::read(p).unwrap() }

#[tokio::test(flavor = "multi_thread")]
async fn split_flaky_and_plain_files_arrive_intact() {
    let w = web("files"); let data = w.blob("a.bin", 20); let e = w.engine();
    for mode in ["fast", "flaky", "norange"] {
        let id = e.add(NewJob { sha256: Some(sha(&data)), ..new(w.url(&format!("{mode}/a.bin"))) }).unwrap();
        let j = until(&e, id, 60, ended).await;
        assert_eq!(j.status, Status::Done, "{mode}: {}", j.note);
        assert!(read(&j.path.unwrap()) == data, "{mode}");
    }
    assert!(w.root.join("out/a (2).bin").exists(), "names never overwrite");
}

#[tokio::test(flavor = "multi_thread")]
async fn pauses_and_resumes_after_restart() {
    let w = web("resume"); let data = w.blob("b.bin", 24);
    let e = w.engine();
    let id = e.add(new(w.url("slow/b.bin"))).unwrap();
    until(&e, id, 20, |j| j.done > 5_000_000).await;
    e.pause(id);
    tokio::time::sleep(Duration::from_millis(400)).await;
    let before = e.job(id).unwrap().done;
    let e2 = w.engine();
    assert_eq!(e2.job(id).unwrap().done, before);
    e2.resume(id);
    let j = until(&e2, id, 5, |j| j.status == Status::Running && j.done > before).await;
    assert!(j.done < before + 8_000_000, "carried on instead of starting over");
    let j = until(&e2, id, 60, ended).await;
    assert_eq!(j.status, Status::Done, "{}", j.note);
    assert!(read(&j.path.unwrap()) == data);
}

#[tokio::test(flavor = "multi_thread")]
async fn starts_over_if_the_file_changed() {
    let w = web("changed"); w.blob("c.bin", 24); let e = w.engine();
    let id = e.add(new(w.url("slow/c.bin"))).unwrap();
    until(&e, id, 20, |j| j.done > 3_000_000).await;
    e.pause(id); tokio::time::sleep(Duration::from_millis(300)).await;
    let mut data = w.blob("c.bin", 24); data[10] ^= 1; std::fs::write(w.root.join("www/c.bin"), &data).unwrap();
    e.resume(id);
    let j = until(&e, id, 60, ended).await;
    assert!(read(&j.path.unwrap()) == data);
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_checksum_missing_file_limit_and_remove() {
    let w = web("misc"); w.blob("d.bin", 3); let e = w.engine();
    let bad = e.add(NewJob { sha256: Some("0".repeat(64)), ..new(w.url("fast/d.bin")) }).unwrap();
    assert!(until(&e, bad, 20, ended).await.note.contains("checksum"));
    let gone = e.add(NewJob { kind: Some(Kind::File), ..new(w.url("fast/none.bin")) }).unwrap();
    assert!(until(&e, gone, 20, ended).await.note.contains("isn't there"));
    let mut s = e.settings(); s.limit_kb = 1000; e.set_settings(s).unwrap();
    let t = Instant::now();
    let id = e.add(new(w.url("fast/d.bin"))).unwrap();
    until(&e, id, 20, ended).await;
    assert!(t.elapsed().as_secs_f64() > 2.3, "limit held: {:?}", t.elapsed());
    e.remove(bad); tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!std::fs::read_dir(w.root.join("out")).unwrap().flatten().any(|f| f.path().extension().is_some_and(|x| x == "hatak")));
    assert!(e.add(new("file:///etc/passwd".into())).is_err());
    assert_eq!(clean_name("../../x/y.zip"), "_.._x_y.zip");
}

#[tokio::test(flavor = "multi_thread")]
async fn chrome_bridge_needs_the_code() {
    let w = web("bridge"); w.blob("e.bin", 1); std::fs::write(w.root.join("www/p.html"), "<p>hi").unwrap(); let e = w.engine();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = format!("http://{}/add", l.local_addr().unwrap());
    let seen = Arc::new(std::sync::Mutex::new(vec![])); let s2 = seen.clone();
    tokio::spawn(bridge::serve(e.clone(), l, move |v| s2.lock().unwrap().push(v)));
    let post = |tok: String, body: serde_json::Value| { let (c, at) = (e.client.clone(), at.clone()); async move { c.post(at).header("X-Hatak-Token", tok).body(body.to_string()).send().await.unwrap().status().as_u16() } };
    let tok = e.settings().token;
    let file = serde_json::json!({"url": w.url("fast/e.bin"), "capture": true});
    assert_eq!(post("nope".into(), file.clone()).await, 401);
    assert_eq!(post(tok.clone(), serde_json::json!({"url": "javascript:1"})).await, 400);
    assert_eq!(post(tok.clone(), serde_json::json!({"url": w.url("fast/p.html"), "capture": true})).await, 409);
    assert_eq!(post(tok.clone(), file).await, 200);
    assert_eq!(e.jobs().len(), 1);
    assert_eq!(post(tok, serde_json::json!({"url": w.url("fast/p.html")})).await, 200);
    assert_eq!(seen.lock().unwrap().len(), 1);
}

/// Needs HATAK_YTDLP and HATAK_FFMPEG; skipped without them.
#[tokio::test(flavor = "multi_thread")]
async fn joins_streamed_video_and_makes_audio() {
    let Some(ff) = std::env::var_os("HATAK_FFMPEG") else { return };
    let w = web("video"); let e = w.engine(); let www = w.root.join("www");
    for (h, r) in [(360, "400k"), (720, "3000k")] {
        assert!(Command::new(&ff).current_dir(&www).args(["-v", "error", "-f", "lavfi", "-i", &format!("testsrc2=s={}x{h}:d=12", h * 16 / 9), "-f", "lavfi", "-i", "sine=d=12",
            "-pix_fmt", "yuv420p", "-c:v", "libx264", "-preset", "ultrafast", "-b:v", r, "-c:a", "aac", "-hls_time", "2", "-hls_list_size", "0", &format!("v{h}.m3u8")]).status().unwrap().success());
    }
    std::fs::write(www.join("clip.m3u8"), "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=500000,RESOLUTION=640x360\nv360.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=3200000,RESOLUTION=1280x720\nv720.m3u8\n").unwrap();
    let page = w.url("slow/clip.m3u8");
    assert!(file::probe(&e.client, &page, None).await.unwrap().is_page);
    let v = video::info(&e.tools, &page).await.unwrap();
    assert_eq!(v.heights, [720, 360]);
    let id = e.add(NewJob { quality: "360".into(), ..new(page.clone()) }).unwrap();
    until(&e, id, 60, |j| j.done > 0).await;
    e.pause(id); tokio::time::sleep(Duration::from_millis(500)).await; e.resume(id);
    let j = until(&e, id, 90, ended).await;
    assert_eq!(j.status, Status::Done, "{}", j.note);
    let look = |p: &Path| String::from_utf8_lossy(&Command::new(&ff).arg("-i").arg(p).output().unwrap().stderr).into_owned();
    let s = look(&j.path.unwrap());
    assert!(s.contains("640x360") && s.contains("Audio: aac") && s.contains("00:00:12"), "{s}");
    let id = e.add(NewJob { quality: "mp3".into(), ..new(page) }).unwrap();
    let j = until(&e, id, 90, ended).await;
    assert_eq!(j.status, Status::Done, "{}", j.note);
    assert!(look(&j.path.unwrap()).contains("Audio: mp3"));
    assert!(video::info(&e.tools, &w.url("fast/none.html")).await.is_err());
    assert!(!std::fs::read_dir(w.root.join("out")).unwrap().flatten().any(|f| f.file_name().to_string_lossy().starts_with('.')));
}
