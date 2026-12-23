use hatak_core::{bridge, engine::*, file, remote, rules::Schedule, video};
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
        self.engine_with(Tools { ytdlp: env("HATAK_YTDLP"), ffmpeg: env("HATAK_FFMPEG"), ssh_config: None })
    }
    /// An engine whose video tool is tests/fake-ytdlp.sh.
    fn fake(&self) -> Arc<Engine> { self.engine_with(Tools { ytdlp: std::env::current_dir().unwrap().join("tests/fake-ytdlp.sh"), ..Default::default() }) }
    fn engine_with(&self, t: Tools) -> Arc<Engine> {
        let e = Engine::new(self.root.join("data"), t);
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
    let post = |tok: String, body: serde_json::Value| { let (c, at) = (e.client.clone(), at.clone()); async move { c.post(at).header("x-hatak-token", tok).body(body.to_string()).send().await.unwrap().status().as_u16() } };
    let tok = e.settings().token;
    let file = serde_json::json!({"url": w.url("fast/e.bin"), "capture": true});
    assert_eq!(post("nope".into(), file.clone()).await, 401);
    assert_eq!(post(tok.clone(), serde_json::json!({"url": "javascript:1"})).await, 400);
    assert_eq!(post(tok.clone(), serde_json::json!({"url": "ftp://127.0.0.1/a.bin"})).await, 400);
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
    let id = e.add(NewJob { quality: "360".into(), own: true, ..new(page.clone()) }).unwrap();
    until(&e, id, 60, |j| j.done > 0).await;
    e.pause(id); tokio::time::sleep(Duration::from_millis(500)).await; e.resume(id);
    let j = until(&e, id, 90, ended).await;
    assert_eq!(j.status, Status::Done, "{}", j.note);
    let look = |p: &Path| String::from_utf8_lossy(&Command::new(&ff).arg("-i").arg(p).output().unwrap().stderr).into_owned();
    let s = look(&j.path.unwrap());
    assert!(s.contains("640x360") && s.contains("Audio: aac") && s.contains("00:00:12"), "{s}");
    let id = e.add(NewJob { quality: "mp3".into(), own: true, ..new(page) }).unwrap();
    let j = until(&e, id, 90, ended).await;
    assert_eq!(j.status, Status::Done, "{}", j.note);
    assert!(look(&j.path.unwrap()).contains("Audio: mp3"));
    assert!(video::info(&e.tools, &w.url("fast/none.html")).await.is_err());
    assert!(!std::fs::read_dir(w.root.join("out")).unwrap().flatten().any(|f| f.file_name().to_string_lossy().starts_with('.')));
}

#[tokio::test(flavor = "multi_thread")]
async fn videos_wait_for_rights_however_they_are_added() {
    let w = web("rights"); let e = w.fake();
    let own = |own| NewJob { own, ..new("https://closed.test/a".into()) };
    // Pasted as unknown, sent as a video, and added in a batch.
    let a = e.add(own(false)).unwrap();
    let b = e.add(NewJob { kind: Some(Kind::Video), ..new("https://closed2.test/b".into()) }).unwrap();
    assert!(e.add_all(vec![new("https://closed3.test/c".into()), new("nonsense".into())]) == ["nonsense"]);
    let c = e.jobs().last().unwrap().id;
    for id in [a, b, c] {
        let j = until(&e, id, 20, |j| j.status == Status::Hold).await;
        assert!(j.rights.is_none() && j.path.is_none());
        e.resume(id); e.start_now(id);
        assert_eq!(e.job(id).unwrap().status, Status::Hold, "only confirming releases it");
    }
    assert_eq!(std::fs::read_dir(w.root.join("out")).unwrap().count(), 0, "nothing saved before the user confirms");
    e.confirm(a);
    let j = until(&e, a, 20, ended).await;
    assert_eq!(j.status, Status::Done, "{}", j.note);
    assert!(matches!(j.rights, Some(Rights::Own { at }) if at > 0));
    assert!(j.path.unwrap().ends_with("out/Video/Clip.mp4"), "sorted");
    let id = e.add(new("https://open.test/d".into())).unwrap();
    let j = until(&e, id, 20, ended).await;
    assert_eq!(j.status, Status::Done, "{}", j.note);
    assert!(matches!(j.rights, Some(Rights::Open { licence }) if licence.starts_with("Creative Commons")));
    assert!(j.path.unwrap().ends_with("out/Video/Clip (1).mp4"), "never replaces a file");
}

#[tokio::test(flavor = "multi_thread")]
async fn one_video_at_a_time_per_site() {
    let w = web("site"); let e = w.fake();
    let ids: Vec<u64> = (0..3).map(|i| e.add(NewJob { own: true, ..new(format!("https://slow.test/{i}")) }).unwrap()).collect();
    let other = e.add(NewJob { own: true, ..new("https://slow-other.test/x".into()) }).unwrap();
    let (mut most, mut both, t) = (0, false, Instant::now());
    while !ids.iter().all(|i| ended(&e.job(*i).unwrap())) {
        assert!(t.elapsed() < Duration::from_secs(50));
        let got = |i: &u64| e.job(*i).unwrap().done > 0 && e.job(*i).unwrap().status == Status::Running;
        let n = ids.iter().filter(|i| got(i)).count();
        most = most.max(n); both |= n == 1 && got(&other);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(most == 1 && both, "most {most}, another site alongside {both}");
}

#[tokio::test(flavor = "multi_thread")]
async fn list_from_the_first_version_still_loads() {
    let w = web("old"); let data = w.root.join("data"); std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("state.json"), r#"{"settings":{"dir":"/tmp","max_active":2,"connections":4,"limit_kb":9,"token":"keepme"},"next":7,"jobs":[{"id":7,"url":"https://a.test/x.bin","kind":"file","title":"x.bin","dir":"/tmp","path":null,"part":null,"status":"done","total":5,"done":5,"speed":0.0,"eta":null,"note":"","created":1,"quality":"best","subs":false,"referer":null,"sha256":null,"resumable":true,"tag":"","segs":[]}]}"#).unwrap();
    let e = Engine::new(data.clone(), Tools::default());
    assert_eq!((e.settings().token.as_str(), e.settings().max_active, e.jobs().len()), ("keepme", 2, 1));
    assert!(e.settings().sort && !e.settings().schedule.on && !e.jobs()[0].sort);
    assert!(!data.join("state.damaged.json").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn schedule_stops_and_restarts_downloads() {
    let w = web("schedule"); let data = w.blob("s.bin", 12); let e = w.engine();
    let id = e.add(new(w.url("slow/s.bin"))).unwrap();
    until(&e, id, 20, |j| j.done > 1_000_000).await;
    // No days picked means the window is always closed.
    let mut s = e.settings(); s.schedule = Schedule { on: true, days: [false; 7], ..Default::default() }; e.set_settings(s).unwrap();
    until(&e, id, 5, |j| j.status == Status::Queued).await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let j = e.job(id).unwrap();
    assert!(j.status == Status::Queued && j.done > 1_000_000, "waits and keeps what it has");
    e.start_now(id);
    let j = until(&e, id, 60, ended).await;
    assert_eq!(j.status, Status::Done, "{}", j.note);
    assert!(read(&j.path.unwrap()) == data);
}

#[tokio::test(flavor = "multi_thread")]
async fn retries_only_passing_problems() {
    let w = web("retry"); w.blob("r.bin", 1); let e = w.engine();
    let busy = e.add(NewJob { kind: Some(Kind::File), ..new(w.url("busy/r.bin")) }).unwrap();
    let j = until(&e, busy, 20, |j| j.next_try.is_some()).await;
    assert!(j.status == Status::Queued && j.tries == 1 && j.note.contains("Trying again in 1 min"), "{}", j.note);
    let gone = e.add(NewJob { kind: Some(Kind::File), ..new(w.url("fast/none.bin")) }).unwrap();
    let j = until(&e, gone, 20, ended).await;
    assert!(j.status == Status::Error && j.next_try.is_none());
    // After the last automatic try it stops.
    e.edit(busy, |j| { j.tries = 3; j.next_try = None; });
    assert_eq!(until(&e, busy, 20, ended).await.status, Status::Error);
}

#[tokio::test(flavor = "multi_thread")]
async fn sorts_only_when_no_folder_was_picked() {
    let w = web("sort"); w.blob("n.pdf", 1); let e = w.engine();
    let mine = w.root.join("out/mine");
    let a = e.add(new(w.url("fast/n.pdf"))).unwrap();
    let b = e.add(NewJob { dir: Some(mine.clone()), ..new(w.url("fast/n.pdf")) }).unwrap();
    assert!(until(&e, a, 20, ended).await.path.unwrap().ends_with("out/Documents/n.pdf"));
    assert_eq!(until(&e, b, 20, ended).await.path.unwrap(), mine.join("n.pdf"));
}

#[tokio::test(flavor = "multi_thread")]
async fn ftp_resumes_and_never_saves_the_password() {
    let w = web("ftp"); let data = w.blob("f [1].bin", 6); let e = w.engine();
    let mut child = Command::new("python3").arg("tests/ftp.py").arg(w.root.join("www")).stdout(Stdio::piped()).spawn().unwrap();
    let mut port = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut port).unwrap();
    let _ftp = Web { child, port: port.trim().into(), root: w.root.join("unused") };
    let link = |who: &str| format!("ftp://{who}127.0.0.1:{}/f%20[1].bin", _ftp.port);
    let state = || std::fs::read_to_string(w.root.join("data/state.json")).unwrap();

    let id = e.add(new(link("me:s%22ecret@"))).unwrap();
    until(&e, id, 20, |j| j.done > 1_000_000).await;
    let ps = String::from_utf8_lossy(&Command::new("ps").args(["-axo", "args"]).output().unwrap().stdout).into_owned();
    let curl: Vec<&str> = ps.lines().filter(|l| l.starts_with("/usr/bin/curl")).collect();
    assert!(!curl.is_empty() && !curl.iter().any(|l| l.contains("ecret")), "password must not show in the program list");
    e.pause(id); tokio::time::sleep(Duration::from_millis(500)).await;
    let before = e.job(id).unwrap().done;
    assert!(before < data.len() as u64);
    e.resume(id);
    let j = until(&e, id, 5, |j| j.status == Status::Running && j.done > 0 && j.note.is_empty()).await;
    assert!(j.done >= before, "carried on instead of starting over");
    let j = until(&e, id, 60, ended).await;
    assert_eq!(j.status, Status::Done, "{}", j.note);
    assert!(read(&j.path.unwrap()) == data);
    assert!(!state().contains("ecret") && !j.url.contains("ecret"));

    // After a restart the password is gone, so it asks.
    let e2 = w.engine();
    let id = e2.add(new(link("me@"))).unwrap();
    let j = until(&e2, id, 20, ended).await;
    assert!(j.status == Status::Error && j.locked, "{}", j.note);
    e2.unlock(id, "s\"ecret".into());
    assert_eq!(until(&e2, id, 60, ended).await.status, Status::Done);
    assert!(!state().contains("ecret"));
    assert!(e2.add(new("sftp://me:pw@h/x".into())).is_err());
}

/// Runs a private SSH server on this computer for the length of the test.
#[tokio::test(flavor = "multi_thread")]
async fn sftp_resumes_and_refuses_unknown_servers() {
    let w = web("sftp"); let data = w.blob("s p.bin", 9);
    let r = std::fs::canonicalize(&w.root).unwrap();
    for k in ["host", "user"] { assert!(Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-f"]).arg(r.join(k)).status().unwrap().success()); }
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    std::fs::copy(r.join("user.pub"), r.join("allowed")).unwrap();
    std::fs::write(r.join("sshd"), format!("Port {port}\nListenAddress 127.0.0.1\nHostKey {0}/host\nAuthorizedKeysFile {0}/allowed\nPidFile none\nUsePAM no\nStrictModes no\nPasswordAuthentication no\nSubsystem sftp internal-sftp\n", r.display())).unwrap();
    let child = Command::new("/usr/sbin/sshd").args(["-D", "-e", "-f"]).arg(r.join("sshd")).stderr(Stdio::null()).spawn().unwrap();
    let _ssh = Web { child, port: String::new(), root: w.root.join("unused") };
    std::fs::write(r.join("known"), "").unwrap();
    std::fs::write(r.join("config"), format!("Host *\n IdentityFile {0}/user\n IdentitiesOnly yes\n UserKnownHostsFile {0}/known\n GlobalKnownHostsFile /dev/null\n", r.display())).unwrap();
    tokio::time::sleep(Duration::from_millis(700)).await;
    let t = Tools { ssh_config: Some(r.join("config")), ..Default::default() };
    let url = format!("sftp://{}@127.0.0.1:{port}{}", std::env::var("USER").unwrap(), r.join("www/s p.bin").display().to_string().replace(' ', "%20"));

    let f = remote::probe(&t, &url, None).await.unwrap_err();
    assert!(f.clone().text().contains("doesn't know this server"), "{f:?}");
    let host = std::fs::read_to_string(r.join("host.pub")).unwrap();
    std::fs::write(r.join("known"), format!("[127.0.0.1]:{port} {host}")).unwrap();

    let e = w.engine_with(t);
    let mut s = e.settings(); s.limit_kb = 2500; e.set_settings(s).unwrap();
    let id = e.add(new(url)).unwrap();
    until(&e, id, 20, |j| j.done > 1_500_000 || ended(j)).await;
    e.pause(id); tokio::time::sleep(Duration::from_millis(500)).await;
    let before = e.job(id).unwrap().done;
    assert!(before > 0 && before < data.len() as u64, "{:?}", e.job(id));
    e.resume(id);
    let j = until(&e, id, 60, ended).await;
    assert_eq!(j.status, Status::Done, "{}", j.note);
    assert!(read(&j.path.unwrap()) == data);
}
