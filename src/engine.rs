//! Queue, saved state and scheduling. The actual transfers live in file.rs and video.rs.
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
pub enum Status { Queued, Running, Paused, Done, Error }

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
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub dir: PathBuf,
    pub max_active: usize,
    pub connections: usize,
    pub limit_kb: u64,
    pub token: String,
}
impl Default for Settings {
    fn default() -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| ".".into());
        let mut raw = [0u8; 16];
        getrandom::fill(&mut raw).expect("system random source");
        Settings {
            dir: home.join("Downloads"), max_active: 3, connections: 8, limit_kb: 0,
            token: raw.iter().map(|b| format!("{b:02x}")).collect(),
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
}

#[derive(Default, Serialize, Deserialize)]
struct Saved { settings: Settings, jobs: Vec<Job>, next: u64 }

#[derive(Clone, Default)]
pub struct Tools { pub ytdlp: PathBuf, pub ffmpeg: PathBuf }

pub struct Engine {
    pub client: reqwest::Client,
    pub tools: Tools,
    data: PathBuf,
    st: Mutex<Saved>,
    running: Mutex<HashMap<u64, CancellationToken>>,
    bucket: tokio::sync::Mutex<Instant>,
    save_lock: Mutex<()>,
}

/// Err(None) means the user stopped it; Err(Some(text)) is a real failure.
pub type Outcome = Result<PathBuf, Option<String>>;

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
            .user_agent("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Hatak/0.1")
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(45))
            .build().expect("http client");
        let e = Arc::new(Engine {
            client, tools, data, st: Mutex::new(st), running: Default::default(),
            bucket: tokio::sync::Mutex::new(Instant::now()), save_lock: Mutex::new(()),
        });
        e.save();
        e
    }

    pub fn settings(&self) -> Settings { self.st.lock().unwrap().settings.clone() }
    pub fn set_settings(&self, mut s: Settings) -> Result<Settings, String> {
        if !s.dir.is_dir() { return Err("That folder doesn't exist.".into()); }
        s.max_active = s.max_active.clamp(1, 10);
        s.connections = s.connections.clamp(1, 16);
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
        let url = check_url(&n.url)?;
        let sha = match n.sha256.map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()) {
            Some(s) if s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()) => Some(s),
            Some(_) => return Err("A SHA-256 checksum has 64 letters and digits.".into()),
            None => None,
        };
        let mut g = self.st.lock().unwrap();
        g.next += 1;
        let id = g.next;
        let dir = n.dir.unwrap_or_else(|| g.settings.dir.clone());
        let title = if n.title.trim().is_empty() { name_from_url(&url) } else { n.title };
        g.jobs.push(Job {
            id, url, kind: n.kind.unwrap_or(Kind::Auto), title, dir, path: None, part: None,
            status: Status::Queued, total: None, done: 0, speed: 0.0, eta: None, note: String::new(),
            created: SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs(),
            quality: if n.quality.is_empty() { "best".into() } else { n.quality },
            subs: n.subs, referer: n.referer.filter(|r| check_url(r).is_ok()), sha256: sha,
            resumable: false, tag: String::new(), segs: vec![],
        });
        drop(g);
        self.save();
        Ok(id)
    }

    pub fn pause(&self, id: u64) {
        self.edit(id, |j| if matches!(j.status, Status::Running | Status::Queued) {
            j.status = Status::Paused; j.speed = 0.0; j.eta = None; j.note.clear();
        });
        if let Some(t) = self.running.lock().unwrap().get(&id) { t.cancel(); }
        self.save();
    }
    pub fn resume(&self, id: u64) {
        self.edit(id, |j| if matches!(j.status, Status::Paused | Status::Error) { j.status = Status::Queued; j.note.clear(); });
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
        loop {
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
            tick += 1;
            if active && tick % 5 == 0 { self.save(); }
        }
    }

    fn start_ready(self: &Arc<Self>) {
        loop {
            let mut run = self.running.lock().unwrap();
            let mut g = self.st.lock().unwrap();
            if run.len() >= g.settings.max_active { return; }
            let Some(j) = g.jobs.iter_mut().find(|j| j.status == Status::Queued && !run.contains_key(&j.id)) else { return };
            j.status = Status::Running;
            j.note = "Connecting".into();
            let id = j.id;
            let tok = CancellationToken::new();
            run.insert(id, tok.clone());
            drop(g); drop(run);
            let me = self.clone();
            tokio::spawn(async move {
                let out = me.clone().execute(id, tok).await;
                me.edit(id, |j| {
                    j.speed = 0.0; j.eta = None;
                    match out {
                        Ok(p) => {
                            if let Ok(m) = std::fs::metadata(&p) { j.done = m.len(); j.total = Some(m.len()); }
                            if let Some(n) = p.file_name() { j.title = n.to_string_lossy().into_owned(); }
                            j.path = Some(p); j.part = None; j.status = Status::Done; j.segs.clear();
                            j.note = if j.sha256.is_some() && j.kind == Kind::File { "Checksum matches".into() } else { String::new() };
                        }
                        Err(Some(m)) if j.status == Status::Running => { j.status = Status::Error; j.note = m; }
                        Err(_) => {}
                    }
                });
                me.running.lock().unwrap().remove(&id);
                me.save();
            });
        }
    }

    async fn execute(self: Arc<Self>, id: u64, tok: CancellationToken) -> Outcome {
        let job = self.job(id).ok_or(None)?;
        std::fs::create_dir_all(&job.dir).map_err(|e| Some(format!("Can't use the save folder: {e}")))?;
        let kind = match job.kind {
            Kind::Auto => {
                let found = tokio::select! {
                    r = file::probe(&self.client, &job.url, job.referer.as_deref()) => r,
                    _ = tok.cancelled() => return Err(None),
                };
                let k = match found { Ok(p) if !p.is_page => Kind::File, _ => Kind::Video };
                self.edit(id, |j| j.kind = k);
                k
            }
            k => k,
        };
        match kind { Kind::Video => video::download(self, id, tok).await, _ => file::download(self, id, tok).await }
    }
}
use crate::{file, video};

pub fn check_url(s: &str) -> Result<String, String> {
    let u = url::Url::parse(s.trim()).map_err(|_| "That doesn't look like a web link.".to_string())?;
    if !matches!(u.scheme(), "http" | "https") || u.host_str().is_none() {
        return Err("Only http and https links work.".into());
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
