use hatak_core::{bridge, engine::*, file, remote, rules, video};
use serde_json::{json, Value};
use std::{path::{Path, PathBuf}, sync::Arc};
use tauri::{Emitter, Manager, RunEvent, State};

type E<'a> = State<'a, Arc<Engine>>;

#[tauri::command]
async fn snapshot(e: E<'_>) -> Result<Value, String> {
    let (day, minute) = rules::local_now();
    let jobs: Vec<Value> = e.jobs().iter().map(|j| {
        let mut v = json!(j);
        v["category"] = rules::category(j.kind, &j.quality, &j.title).into();
        v
    }).collect();
    Ok(json!({"jobs": jobs, "open": e.settings().schedule.open(day, minute)}))
}
#[tauri::command]
async fn settings(e: E<'_>) -> Result<Settings, String> { Ok(e.settings()) }
#[tauri::command]
async fn save_settings(e: E<'_>, value: Settings) -> Result<Settings, String> { e.set_settings(value) }
#[tauri::command]
async fn add(e: E<'_>, job: NewJob) -> Result<u64, String> { e.add(job) }
#[tauri::command]
async fn add_all(e: E<'_>, jobs: Vec<NewJob>) -> Result<Vec<String>, String> {
    if jobs.len() > rules::MOST { return Err(format!("Add up to {} links at a time.", rules::MOST)); }
    Ok(e.add_all(jobs))
}
#[tauri::command]
async fn expand(text: String) -> Result<Vec<String>, String> { rules::expand(&text) }
#[tauri::command]
async fn unlock(e: E<'_>, id: u64, password: String) -> Result<(), String> { e.unlock(id, password); Ok(()) }
#[tauri::command]
async fn act(e: E<'_>, id: u64, what: String) -> Result<(), String> {
    match what.as_str() { "pause" => e.pause(id), "resume" => e.resume(id), "remove" => e.remove(id), "confirm" => e.confirm(id), "now" => e.start_now(id), _ => return Err("Unknown action".into()) }
    Ok(())
}
#[tauri::command]
async fn inspect(e: E<'_>, url: String) -> Result<Value, String> {
    let url = e.stash(&check_url(&url)?)?;
    if is_remote(&url) {
        return match remote::probe(&e.tools, &url, e.secret(&url).as_deref()).await {
            Ok(p) => Ok(json!({"kind": "file", "name": name_from_url(&url), "size": p.total, "resumable": true, "plain": url.starts_with("ftp:")})),
            Err(Fail::Password) => Ok(json!({"kind": "file", "name": name_from_url(&url), "resumable": true, "plain": url.starts_with("ftp:"), "locked": true})),
            Err(f) => Err(f.text()),
        };
    }
    if let Ok(p) = file::probe(&e.client, &url, None).await {
        if !p.is_page { return Ok(json!({"kind": "file", "name": p.name, "size": p.total, "resumable": p.ranges})); }
    }
    Ok(match video::look(&e.tools, &url).await.map_err(Fail::text)? {
        video::Look::Many(p) => json!({"kind": "playlist", "playlist": p}),
        video::Look::One(v) => {
            let licence = v.licence.clone().filter(|l| rules::is_open(l));
            if let Some(l) = &licence { e.note_open(&url, l); }
            json!({"kind": "video", "video": v, "open": licence})
        }
    })
}
#[tauri::command]
async fn show(e: E<'_>, id: u64, open: bool) -> Result<(), String> {
    let p = e.job(id).and_then(|j| j.path).filter(|p| p.exists()).ok_or("That file has been moved or deleted.")?;
    let mut c = std::process::Command::new(if cfg!(target_os = "macos") { "/usr/bin/open" } else { "xdg-open" });
    if cfg!(target_os = "macos") && !open { c.arg("-R"); }
    c.arg(p).spawn().map_err(|x| x.to_string())?;
    Ok(())
}
#[tauri::command]
async fn tool_version(e: E<'_>) -> Result<String, String> { Ok(video::version(&e.tools).await) }
#[tauri::command]
async fn tool_update(e: E<'_>) -> Result<String, String> { video::update(&e.tools).await }

/// yt-dlp updates itself, so it runs from a copy outside the signed app.
fn tools(data: &Path) -> Tools {
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let res = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.parent()?.join("Resources"))).unwrap_or_default();
    let bin = data.join("bin");
    let mine = bin.join("yt-dlp");
    let shipped = res.join("yt-dlp");
    let newer = || Some(std::fs::metadata(&shipped).ok()?.modified().ok()? > std::fs::metadata(&mine).ok()?.modified().ok()?);
    if shipped.exists() && (!mine.exists() || newer() == Some(true)) {
        let _ = std::fs::create_dir_all(&bin);
        let _ = std::fs::remove_file(&mine);
        let _ = std::fs::copy(&shipped, &mine);
    }
    Tools { ytdlp: env("HATAK_YTDLP").unwrap_or(mine), ffmpeg: env("HATAK_FFMPEG").unwrap_or(res.join("ffmpeg")), ssh_config: None }
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let data = std::env::var_os("HATAK_DATA").map(PathBuf::from).map(Ok).unwrap_or_else(|| app.path().app_data_dir())?;
            let e = Engine::new(data.clone(), tools(&data));
            app.manage(e.clone());
            let h = app.handle().clone();
            tauri::async_runtime::spawn(e.clone().run());
            tauri::async_runtime::spawn(async move {
                let l = match tokio::net::TcpListener::bind(("127.0.0.1", bridge::PORT)).await {
                    Ok(l) => l,
                    Err(x) => { eprintln!("Browser button unavailable: {x}"); return }
                };
                bridge::serve(e, l, move |v| {
                    if let Some(w) = h.get_webview_window("main") { let _ = w.unminimize(); let _ = w.show(); let _ = w.set_focus(); }
                    let _ = h.emit("link", v);
                }).await;
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![snapshot, settings, save_settings, add, add_all, expand, unlock, act, inspect, show, tool_version, tool_update])
        .build(tauri::generate_context!())
        .expect("hatak could not start")
        .run(|app, ev| if let RunEvent::Exit = ev { app.state::<Arc<Engine>>().stop_all(); });
}
