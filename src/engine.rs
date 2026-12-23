//! Queue, saved state and scheduling. The actual transfers live in file.rs, video.rs and remote.rs.
use crate::rules::{self, Schedule};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind { Auto, File, Video }

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status { Queued, Running, Paused, Done, Error, Hold }

/// Why a video may be saved: the site names an open licence, or the user said they may.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Rights { Open { licence: String }, Own { at: u64 } }

/// A piece of the file: bytes start..end, of which `done` are on disk.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Seg {
    pub start: u64,
    pub end: u64,
    pub done: u64,
    #[serde(skip)]
    pub busy: bool,
}
impl Seg { pub fn left(&self) -> u64 { (self.end - self.start).saturating_sub(self.done) } }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Job {
    pub id: u64,
    pub url: String,
    pub kind: Kind,
    pub title: String,
    pub dir: PathBuf,
    pub path: Option<PathBuf>,
    pub part: Option<PathBuf>,
    pub status: Status,
    pub total: Option<u64>,
    pub done: u64,
    pub speed: f64,
    pub eta: Option<u64>,
    pub note: String,
    pub created: u64,
    pub quality: String,
    pub subs: bool,
    pub referer: Option<String>,
    pub sha256: Option<String>,
    pub resumable: bool,
    pub tag: String,
    pub segs: Vec<Seg>,
    // Fields added after 0.1 need a default, or an older saved list can't be read.
    #[serde(default)]
    pub rights: Option<Rights>,
    /// Sort into a folder by type when finished.
    #[serde(default)]
    pub sort: bool,
    /// Automatic retries used so far, and when the next one is due (Unix seconds).
    #[serde(default)]
    pub tries: usize,
    #[serde(default)]
    pub next_try: Option<u64>,
    /// Started by hand, so the schedule doesn't apply.
    #[serde(default)]
    pub now: bool,
    /// Waiting for a server password.
    #[serde(default)]
    pub locked: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub dir: PathBuf,
    pub max_active: usize,
    pub connections: usize,
    pub limit_kb: u64,
    pub token: String,
    pub sort: bool,
    pub schedule: Schedule,
}
impl Default for Settings {
    fn default() -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| ".".into());
        let mut raw = [0u8; 16];
        getrandom::fill(&mut raw).expect("system random source");
        Settings {
            dir: home.join("Downloads"), max_active: 3, connections: 8, limit_kb: 0,
            token: raw.iter().map(|b| format!("{b:02x}")).collect(),
            sort: true, schedule: Schedule::default(),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct NewJob {
    pub url: String,
    pub kind: Option<Kind>,
    pub title: String,
    pub dir: Option<PathBuf>,
    pub quality: String,
    pub subs: bool,
    pub referer: Option<String>,
    pub sha256: Option<String>,
    /// The user said they own the video or may save it.
    pub own: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved { settings: Settings, jobs: Vec<Job>, next: u64 }

#[derive(Clone, Default)]
pub struct Tools { pub ytdlp: PathBuf, pub ffmpeg: PathBuf, pub ssh_config: Option<PathBuf> }

pub struct Engine {
    pub client: reqwest::Client,
    pub tools: Tools,
    data: PathBuf,
    st: Mutex<Saved>,
    running: Mutex<HashMap<u64, CancellationToken>>,
    bucket: tokio::sync::Mutex<Instant>,
    save_lock: Mutex<()>,
    /// Server passwords. Only ever in memory.
    secrets: Mutex<HashMap<String, String>>,
    /// Open licences found while checking a link, so adding it doesn't ask the site again.
    open: Mutex<HashMap<String, String>>,
    /// When each site last finished a video.
    cool: Mutex<HashMap<String, Instant>>,
}

/// Waits before the automatic retries, in seconds.
const RETRY: [u64; 3] = [60, 300, 900];
/// Pause between videos from one site.
const COOL: Duration = Duration::from_secs(3);

/// Why a download ended without a file.
#[derive(Clone, Debug, PartialEq)]
pub enum Fail {
    /// Paused, removed or outside the schedule.
    Stopped,
    /// Another video from the same site is running.
    Wait,
    /// Needs the user to confirm they may save it.
    Hold,
    /// Needs a server password.
    Password,
    /// Likely to work later.
    Retry(String),
    /// Trying again won't help.
    Final(String),
}
impl Fail {
    pub fn text(self) -> String {
        match self {
            Fail::Retry(m) | Fail::Final(m) => m,
            Fail::Password => "This server needs a password, or didn't accept the last one.".into(),
            Fail::Hold => "No open licence found".into(),
            Fail::Wait => "Waiting for another video from this site".into(),
            Fail::Stopped => "Stopped".into(),
        }
    }
}
pub type Outcome = Result<PathBuf, Fail>;

pub fn unix() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() }

impl Engine {
    pub fn new(data: PathBuf, tools: Tools) -> Arc<Self> {
        let _ = std::fs::create_dir_all(&data);
        let file = data.join("state.json");
        let mut st: Saved = match std::fs::read(&file) {
            Ok(b) => serde_json::from_slice(&b).unwrap_or_else(|_| {
                let _ = std::fs::rename(&file, data.join("state.damaged.json"));
                Saved::default()
            }),
            Err(_) => Saved::default(),
        };
        for j in &mut st.jobs {
            if j.status == Status::Running { j.status = Status::Paused; j.note = "Stopped when the app closed".into(); }
            j.speed = 0.0;
        }
        let client = reqwest::Client::builder()
            .user_agent(concat!("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) hatak/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(45))
            .build().expect("http client");
        let e = Arc::new(Engine {
            client, tools, data, st: Mutex::new(st), running: Default::default(),
            bucket: tokio::sync::Mutex::new(Instant::now()), save_lock: Mutex::new(()),
            secrets: Default::default(), open: Default::default(), cool: Default::default(),
        });
        e.save();
        e
    }

    pub fn settings(&self) -> Settings { self.st.lock().unwrap().settings.clone() }
    pub fn set_settings(&self, mut s: Settings) -> Result<Settings, String> {
        if !s.dir.is_dir() { return Err("That folder doesn't exist.".into()); }
        s.max_active = s.max_active.clamp(1, 10);
        s.connections = s.connections.clamp(1, 16);
        s.schedule.start = s.schedule.start.min(1439);
        s.schedule.end = s.schedule.end.min(1439);
        let mut g = self.st.lock().unwrap();
        s.token = g.settings.token.clone();
        g.settings = s.clone();
        drop(g);
        self.save();
        Ok(s)
    }

    pub fn jobs(&self) -> Vec<Job> { self.st.lock().unwrap().jobs.clone() }
    pub fn job(&self, id: u64) -> Option<Job> { self.st.lock().unwrap().jobs.iter().find(|j| j.id == id).cloned() }
    pub fn edit<R>(&self, id: u64, f: impl FnOnce(&mut Job) -> R) -> Option<R> {
        self.st.lock().unwrap().jobs.iter_mut().find(|j| j.id == id).map(f)
    }

    pub fn save(&self) {
        let _one = self.save_lock.lock().unwrap();
        let bytes = serde_json::to_vec(&*self.st.lock().unwrap()).unwrap();
        let tmp = self.data.join("state.tmp");
        if std::fs::write(&tmp, bytes).is_ok() { let _ = std::fs::rename(tmp, self.data.join("state.json")); }
    }

    pub fn add(&self, n: NewJob) -> Result<u64, String> {
        let id = self.push(n)?;
        self.save();
        Ok(id)
    }
    /// Adds every link it can and returns the ones it couldn't.
    pub fn add_all(&self, list: Vec<NewJob>) -> Vec<String> {
        let bad = list.into_iter().filter_map(|n| { let url = n.url.clone(); self.push(n).err().map(|_| url) }).collect();
        self.save();
        bad
    }
    fn push(&self, n: NewJob) -> Result<u64, String> {
        let url = self.stash(&check_url(&n.url)?)?;
        let sha = match n.sha256.map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()) {
            Some(s) if s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()) => Some(s),
            Some(_) => return Err("A SHA-256 checksum has 64 letters and digits.".into()),
            None => None,
        };
        let rights = if n.own { Some(Rights::Own { at: unix() }) }
            else { self.open.lock().unwrap().get(&url).map(|l| Rights::Open { licence: l.clone() }) };
        let mut g = self.st.lock().unwrap();
        g.next += 1;
        let id = g.next;
        let sort = n.dir.is_none() && g.settings.sort;
        let dir = n.dir.unwrap_or_else(|| g.settings.dir.clone());
        let title = if n.title.trim().is_empty() { name_from_url(&url) } else { n.title };
        g.jobs.push(Job {
            id, url, kind: n.kind.unwrap_or(Kind::Auto), title, dir, path: None, part: None,
            status: Status::Queued, total: None, done: 0, speed: 0.0, eta: None, note: String::new(),
            created: unix(),
            quality: if n.quality.is_empty() { "best".into() } else { n.quality },
            subs: n.subs, referer: n.referer.filter(|r| web_url(r).is_ok()), sha256: sha,
            resumable: false, tag: String::new(), segs: vec![],
            rights, sort, tries: 0, next_try: None, now: false, locked: false,
        });
        Ok(id)
    }

    /// Remembers that the site itself names an open licence for this link.
    pub fn note_open(&self, url: &str, licence: &str) {
        if rules::is_open(licence) { self.open.lock().unwrap().insert(url.into(), licence.into()); }
    }

    /// Takes a server password out of the link and keeps it in memory, so it is never saved.
    pub fn stash(&self, url: &str) -> Result<String, String> {
        if !is_remote(url) { return Ok(url.into()); }
        let mut u = url::Url::parse(url).map_err(|e| e.to_string())?;
        let Some(p) = u.password().map(str::to_string) else { return Ok(url.into()) };
        if u.scheme() == "sftp" { return Err("SFTP links use your SSH key. Take the password out of the link.".into()); }
        let _ = u.set_password(None);
        let pass = percent_encoding::percent_decode_str(&p).decode_utf8_lossy().into_owned();
        self.secrets.lock().unwrap().insert(server(u.as_str()), pass);
        Ok(u.into())
    }
    pub fn secret(&self, url: &str) -> Option<String> { self.secrets.lock().unwrap().get(&server(url)).cloned() }
    /// Saves a password in memory for this download's server and tries again.
    pub fn unlock(&self, id: u64, pass: String) {
        let Some(j) = self.job(id) else { return };
        self.secrets.lock().unwrap().insert(server(&j.url), pass);
        self.resume(id);
    }

    /// The user says they own this video or have permission to save it.
    pub fn confirm(&self, id: u64) {
        self.edit(id, |j| if j.status == Status::Hold { j.rights = Some(Rights::Own { at: unix() }); requeue(j); });
        self.save();
    }
    /// Starts a waiting download without regard to the schedule or the retry wait.
    pub fn start_now(&self, id: u64) {
        self.edit(id, |j| if matches!(j.status, Status::Queued | Status::Paused | Status::Error) { requeue(j); j.now = true; });
        self.save();
    }

    pub fn pause(&self, id: u64) {
        self.edit(id, |j| if matches!(j.status, Status::Running | Status::Queued) {
            j.status = Status::Paused; j.speed = 0.0; j.eta = None; j.note.clear(); j.now = false; j.next_try = None;
        });
        if let Some(t) = self.running.lock().unwrap().get(&id) { t.cancel(); }
        self.save();
    }
    pub fn resume(&self, id: u64) {
        self.edit(id, |j| if matches!(j.status, Status::Paused | Status::Error) { requeue(j); });
        self.save();
    }
    /// Takes it off the list. A finished file stays on disk; an unfinished part file is deleted.
    pub fn remove(self: &Arc<Self>, id: u64) {
        self.pause(id);
        let Some(job) = self.job(id) else { return };
        self.st.lock().unwrap().jobs.retain(|j| j.id != id);
        self.save();
        let me = self.clone();
        tokio::spawn(async move {
            while me.running.lock().unwrap().contains_key(&id) { tokio::time::sleep(Duration::from_millis(50)).await; }
            if job.status != Status::Done {
                if let Some(p) = job.part { let _ = std::fs::remove_file(p); }
                let _ = std::fs::remove_dir_all(video::work_dir(&job.dir, id));
            }
        });
    }

    pub fn stop_all(&self) {
        for t in self.running.lock().unwrap().values() { t.cancel(); }
        video::kill_all();
        self.save();
    }

    /// Shared speed limit across every file download.
    pub async fn throttle(&self, bytes: usize) {
        let kb = self.st.lock().unwrap().settings.limit_kb;
        if kb == 0 { return; }
        let cost = Duration::from_secs_f64(bytes as f64 / (kb as f64 * 1024.0));
        let until = {
            let mut next = self.bucket.lock().await;
            *next = (*next).max(Instant::now()) + cost;
            *next
        };
        tokio::time::sleep_until(until.into()).await;
    }

    /// Runs forever: starts queued jobs, measures speed, saves progress.
    pub async fn run(self: Arc<Self>) {
        let mut last: HashMap<u64, u64> = HashMap::new();
        let mut tick = 0u32;
        let mut at = Instant::now();
        let mut awake: Option<tokio::process::Child> = None;
        loop {
            self.close_window();
            self.start_ready();
            tokio::time::sleep(Duration::from_millis(400)).await;
            let dt = at.elapsed().as_secs_f64();
            at = Instant::now();
            let mut active = false;
            {
                let mut g = self.st.lock().unwrap();
                let ids: HashSet<u64> = g.jobs.iter().map(|j| j.id).collect();
                last.retain(|k, _| ids.contains(k));
                for j in g.jobs.iter_mut().filter(|j| j.status == Status::Running) {
                    active = true;
                    if j.kind == Kind::Video { continue; }
                    let before = last.insert(j.id, j.done).unwrap_or(j.done);
                    let now = j.done.saturating_sub(before) as f64 / dt;
                    j.speed = if j.speed == 0.0 { now } else { j.speed * 0.75 + now * 0.25 };
                    j.eta = j.total.filter(|_| j.speed > 1.0).map(|t| (t.saturating_sub(j.done) as f64 / j.speed) as u64);
                }
            }
            // macOS's own tool stops the Mac from sleeping while something is downloading.
            if !active { awake = None; } else if awake.is_none() {
                awake = tokio::process::Command::new("/usr/bin/caffeinate").args(["-i", "-w", &std::process::id().to_string()]).kill_on_drop(true).spawn().ok();
            }
            tick += 1;
            if active && tick % 5 == 0 { self.save(); }
        }
    }

    /// Puts running downloads back in the queue when the scheduled hours end.
    fn close_window(&self) {
        let (day, minute) = rules::local_now();
        let ids: Vec<u64> = {
            let mut g = self.st.lock().unwrap();
            if g.settings.schedule.open(day, minute) { return; }
            g.jobs.iter_mut().filter(|j| j.status == Status::Running && !j.now).map(|j| {
                j.status = Status::Queued; j.speed = 0.0; j.eta = None; j.note.clear();
                j.id
            }).collect()
        };
        for id in ids { if let Some(t) = self.running.lock().unwrap().get(&id) { t.cancel(); } }
    }

    fn start_ready(self: &Arc<Self>) {
        let (day, minute) = rules::local_now();
        loop {
            let mut run = self.running.lock().unwrap();
            let mut busy: HashSet<String> = {
                let mut c = self.cool.lock().unwrap();
                c.retain(|_, t| t.elapsed() < COOL);
                c.keys().cloned().collect()
            };
            let mut g = self.st.lock().unwrap();
            if run.len() >= g.settings.max_active { return; }
            busy.extend(g.jobs.iter().filter(|j| j.status == Status::Running && j.kind == Kind::Video).map(|j| rules::site(&j.url)));
            let open = g.settings.schedule.open(day, minute);
            let now = unix();
            let Some(j) = g.jobs.iter_mut().find(|j| j.status == Status::Queued && !run.contains_key(&j.id)
                && (open || j.now) && j.next_try.is_none_or(|t| t <= now)
                && !(j.kind == Kind::Video && busy.contains(&rules::site(&j.url)))) else { return };
            j.status = Status::Running;
            j.next_try = None;
            j.note = "Connecting".into();
            let id = j.id;
            let tok = CancellationToken::new();
            run.insert(id, tok.clone());
            drop(g); drop(run);
            let me = self.clone();
            tokio::spawn(async move {
                let out = me.clone().execute(id, tok).await;
                me.edit(id, |j| settle(j, out));
                if let Some(j) = me.job(id).filter(|j| j.kind == Kind::Video) { me.cool.lock().unwrap().insert(rules::site(&j.url), Instant::now()); }
                me.running.lock().unwrap().remove(&id);
                me.save();
            });
        }
    }

    async fn execute(self: Arc<Self>, id: u64, tok: CancellationToken) -> Outcome {
        let job = self.job(id).ok_or(Fail::Stopped)?;
        std::fs::create_dir_all(&job.dir).map_err(|e| Fail::Final(format!("Can't use the save folder: {e}")))?;
        if is_remote(&job.url) {
            self.edit(id, |j| j.kind = Kind::File);
            return remote::download(self, id, tok).await;
        }
        let kind = match job.kind {
            Kind::Auto => {
                let found = tokio::select! {
                    r = file::probe(&self.client, &job.url, job.referer.as_deref()) => r,
                    _ = tok.cancelled() => return Err(Fail::Stopped),
                };
                let k = match found { Ok(p) if !p.is_page => Kind::File, _ => Kind::Video };
                if self.claim_site(id, k) { return Err(Fail::Wait); }
                k
            }
            k => k,
        };
        if kind != Kind::Video { return file::download(self, id, tok).await; }
        self.check_rights(id, &tok).await?;
        video::download(self, id, tok).await
    }

    /// Records what a link turned out to be. True if it is a video and its site is already busy with one.
    fn claim_site(&self, id: u64, k: Kind) -> bool {
        let mut g = self.st.lock().unwrap();
        let Some(j) = g.jobs.iter_mut().find(|j| j.id == id) else { return false };
        j.kind = k;
        let site = rules::site(&j.url);
        k == Kind::Video && g.jobs.iter().any(|o| o.id != id && o.status == Status::Running && o.kind == Kind::Video && rules::site(&o.url) == site)
    }

    /// Every video passes here before any of it is saved, however it was added.
    async fn check_rights(&self, id: u64, tok: &CancellationToken) -> Result<(), Fail> {
        let job = self.job(id).ok_or(Fail::Stopped)?;
        if job.rights.is_some() { return Ok(()); }
        self.edit(id, |j| j.note = "Checking the licence".into());
        let v = tokio::select! {
            r = video::info(&self.tools, &job.url) => r?,
            _ = tok.cancelled() => return Err(Fail::Stopped),
        };
        let open = v.licence.filter(|l| rules::is_open(l));
        self.edit(id, |j| { j.title = v.title; j.rights = open.clone().map(|licence| Rights::Open { licence }); });
        if open.is_some() { Ok(()) } else { Err(Fail::Hold) }
    }
}

fn requeue(j: &mut Job) { j.status = Status::Queued; j.note.clear(); j.tries = 0; j.next_try = None; j.locked = false; }

/// Applies the result of a run to the job.
fn settle(j: &mut Job, out: Outcome) {
    j.speed = 0.0; j.eta = None;
    let f = match out {
        Ok(p) => {
            if let Ok(m) = std::fs::metadata(&p) { j.done = m.len(); j.total = Some(m.len()); }
            if let Some(n) = p.file_name() { j.title = n.to_string_lossy().into_owned(); }
            let folder = if j.sort { rules::folder(&j.title) } else { None };
            j.note = if j.sha256.is_some() && j.kind == Kind::File { "Checksum matches".into() } else { folder.map(|f| format!("Saved in {f}")).unwrap_or_default() };
            j.path = Some(p); j.part = None; j.status = Status::Done; j.segs.clear(); j.now = false; j.tries = 0;
            return;
        }
        // Paused, removed or rescheduled while it was stopping.
        Err(_) if j.status != Status::Running => return,
        Err(f) => f,
    };
    match f {
        Fail::Stopped => {}
        Fail::Wait => { j.status = Status::Queued; j.note = f.text(); }
        Fail::Hold => { j.status = Status::Hold; j.note = f.text(); }
        Fail::Retry(m) if j.tries < RETRY.len() => {
            let wait = RETRY[j.tries];
            j.tries += 1; j.status = Status::Queued; j.next_try = Some(unix() + wait);
            j.note = format!("{m} Trying again in {} min", wait / 60);
        }
        f => { j.locked = f == Fail::Password; j.status = Status::Error; j.note = f.text(); }
    }
}

/// Moves a finished file into place without ever replacing another one.
pub fn place(job: &Job, name: &str, from: &Path) -> Result<PathBuf, Fail> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap();
    let dir = match rules::folder(name) { Some(f) if job.sort => job.dir.join(f), _ => job.dir.clone() };
    std::fs::create_dir_all(&dir).map_err(file::disk_err)?;
    let out = free_path(&dir, name, |p| p.exists());
    std::fs::rename(from, &out).map_err(file::disk_err)?;
    Ok(out)
}
use crate::{file, remote, video};

/// The key a server password is kept under.
fn server(url: &str) -> String {
    url::Url::parse(url).map(|u| format!("{}://{}@{}:{}", u.scheme(), u.username(), u.host_str().unwrap_or(""), u.port().unwrap_or(0))).unwrap_or_default()
}
pub fn is_remote(url: &str) -> bool { url::Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "ftp" | "ftps" | "sftp")) }

/// For links from the browser: web links only.
pub fn web_url(s: &str) -> Result<String, String> {
    let u = check_url(s)?;
    if is_remote(&u) { Err("Only http and https links work here.".into()) } else { Ok(u) }
}

pub fn check_url(s: &str) -> Result<String, String> {
    let u = url::Url::parse(s.trim()).map_err(|_| "That doesn't look like a web link.".to_string())?;
    if !matches!(u.scheme(), "http" | "https" | "ftp" | "ftps" | "sftp") || u.host_str().is_none_or(str::is_empty) {
        return Err("Only http, https, ftp, ftps and sftp links work.".into());
    }
    Ok(u.into())
}

pub fn name_from_url(s: &str) -> String {
    let Ok(u) = url::Url::parse(s) else { return "download".into() };
    let last = u.path_segments().and_then(|mut p| p.next_back()).unwrap_or("");
    let n = percent_encoding::percent_decode_str(last).decode_utf8_lossy().into_owned();
    if n.trim().is_empty() { u.host_str().unwrap_or("download").into() } else { clean_name(&n) }
}

pub fn clean_name(n: &str) -> String {
    let s: String = n.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c }).collect();
    let mut s = s.trim().trim_start_matches('.').to_string();
    while s.len() > 200 {
        let ext = Path::new(&s).extension().map(|e| e.to_string_lossy().into_owned()).filter(|e| e.len() < 12);
        let mut cut = 180;
        while !s.is_char_boundary(cut) { cut -= 1; }
        s.truncate(cut);
        if let Some(e) = ext { s = format!("{s}.{e}"); }
    }
    if s.is_empty() { "download".into() } else { s }
}

/// "movie.mp4" becomes "movie (1).mp4" if the name is taken.
pub fn free_path(dir: &Path, name: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let p = dir.join(name);
    if !taken(&p) { return p; }
    let base = Path::new(name);
    let stem = base.file_stem().unwrap_or_default().to_string_lossy();
    let ext = base.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (1..).map(|i| dir.join(format!("{stem} ({i}){ext}"))).find(|p| !taken(p)).unwrap()
}
