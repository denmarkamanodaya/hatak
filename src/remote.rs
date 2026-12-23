//! FTP, FTPS and SFTP through the curl and sftp that come with macOS. One connection, and it can resume.
use crate::{engine::*, file, video::{own_group, tail, Group}};
use std::{path::Path, process::Stdio, sync::Arc, time::Duration};
use tokio::{io::AsyncWriteExt, process::Command};
use tokio_util::sync::CancellationToken;

#[derive(Debug, PartialEq)]
pub struct Found { pub total: Option<u64>, pub tag: String }

/// One run of a tool: what to pass and what to type into it.
struct Call { cmd: Command, input: String, sftp: bool }

pub async fn probe(t: &Tools, url: &str, pass: Option<&str>) -> Result<Found, Fail> {
    let u = parse(url)?;
    if u.scheme() == "sftp" {
        let out = run(sftp(t, &u, 0, |p| format!("ls -ln {p}\n"))?).await?;
        // "-rw-r--r--    1 501      20           1234 Dec 23 19:00 /path"
        let line = out.lines().find(|l| l.starts_with(['-', 'l', 'd'])).unwrap_or("");
        if !line.starts_with('-') { return Err(Fail::Final("That link isn't a single file.".into())); }
        let f: Vec<&str> = line.split_whitespace().collect();
        return Ok(Found { total: f.get(4).and_then(|n| n.parse().ok()), tag: f.get(5..8).map(|d| d.join(" ")).unwrap_or_default() });
    }
    let mut c = curl(&u, pass)?;
    c.cmd.arg("--head");
    let out = run(c).await?;
    let head = |k: &str| out.lines().filter_map(|l| l.split_once(':')).find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.trim().to_string());
    Ok(Found { total: head("content-length").and_then(|n| n.parse().ok()), tag: head("last-modified").unwrap_or_default() })
}

pub async fn download(e: Arc<Engine>, id: u64, tok: CancellationToken) -> Outcome {
    let job = e.job(id).ok_or(Fail::Stopped)?;
    let u = parse(&job.url)?;
    let pass = e.secret(&job.url);
    let found = tokio::select! { r = probe(&e.tools, &job.url, pass.as_deref()) => r?, _ = tok.cancelled() => return Err(Fail::Stopped) };
    let name = name_from_url(&job.url);
    let part = job.part.clone().unwrap_or_else(|| free_path(&job.dir, &format!("{name}.hatak"), |f| f.exists()));
    // Carry on only if it still looks like the same file.
    if job.part.is_none() || job.tag != found.tag || job.total != found.total || size(&part) > found.total.unwrap_or(u64::MAX) {
        std::fs::File::create(&part).map_err(file::disk_err)?;
    }
    e.edit(id, |j| {
        j.title = name; j.total = found.total; j.tag = found.tag.clone(); j.part = Some(part.clone());
        j.done = size(&part); j.resumable = true; j.note.clear(); j.segs.clear();
    });
    e.save();

    if found.total != Some(size(&part)) {
        let limit = e.settings().limit_kb;
        let call = if u.scheme() == "sftp" {
            let local = quote(&part.to_string_lossy())?;
            sftp(&e.tools, &u, limit, |p| format!("reget {p} {local}\n"))?
        } else {
            let mut c = curl(&u, pass.as_deref())?;
            c.cmd.args(["--continue-at", "-", "--speed-limit", "1", "--speed-time", "45", "--output"]).arg(&part);
            if limit > 0 { c.cmd.args(["--limit-rate", &format!("{limit}K")]); }
            c
        };
        let watch = async { loop { tokio::time::sleep(Duration::from_millis(300)).await; e.edit(id, |j| j.done = size(&part)); } };
        tokio::select! {
            r = run(call) => { r?; }
            _ = watch => {}
            _ = tok.cancelled() => return Err(Fail::Stopped),
        }
    }
    if found.total.is_some_and(|t| t != size(&part)) { return Err(Fail::Retry("The connection dropped.".into())); }
    file::finish(&e, id, &part).await
}

fn size(p: &Path) -> u64 { std::fs::metadata(p).map(|m| m.len()).unwrap_or(0) }
fn parse(url: &str) -> Result<url::Url, Fail> { url::Url::parse(url).map_err(|e| Fail::Final(e.to_string())) }
fn decode(s: &str) -> String { percent_encoding::percent_decode_str(s).decode_utf8_lossy().into_owned() }

/// The link and password go in through stdin, so they never show in the list of running programs.
fn curl(u: &url::Url, pass: Option<&str>) -> Result<Call, Fail> {
    let user = decode(u.username());
    let mut bare = u.clone();
    let _ = bare.set_username("");
    let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let mut input = format!("url = \"{}\"\n", esc(bare.as_str()));
    if !user.is_empty() {
        let both = format!("{user}:{}", pass.unwrap_or(""));
        if both.chars().any(char::is_control) { return Err(Fail::Final("That user name or password can't be used.".into())); }
        input += &format!("user = \"{}\"\n", esc(&both));
    }
    let mut cmd = Command::new("/usr/bin/curl");
    // --disable must come first: it ignores the user's own curl settings.
    cmd.args(["--disable", "--config", "-", "--globoff", "--silent", "--show-error", "--proto", "=ftp,ftps", "--connect-timeout", "20"]);
    Ok(Call { cmd, input, sftp: false })
}

/// Uses the SSH keys and known servers this Mac already has. An unknown server is always refused.
fn sftp(t: &Tools, u: &url::Url, limit_kb: u64, line: impl Fn(&str) -> String) -> Result<Call, Fail> {
    let path = decode(u.path());
    let path = quote(path.strip_prefix("/~/").unwrap_or(&path))?;
    let (user, host) = (decode(u.username()), u.host_str().unwrap_or("").trim_matches(['[', ']']));
    if user.chars().any(|c| c.is_control() || c.is_whitespace() || c == '@') { return Err(Fail::Final("That user name can't be used.".into())); }
    let mut cmd = Command::new("/usr/bin/sftp");
    if let Some(f) = &t.ssh_config { cmd.arg("-F").arg(f); }
    cmd.args(["-b", "-", "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=yes", "-o", "ConnectTimeout=20", "-o", "ServerAliveInterval=15"]);
    if let Some(p) = u.port() { cmd.args(["-P", &p.to_string()]); }
    if limit_kb > 0 { cmd.args(["-l", &(limit_kb * 8).to_string()]); }
    let host = if host.contains(':') { format!("[{host}]") } else { host.to_string() };
    cmd.arg("--").arg(if user.is_empty() { host } else { format!("{user}@{host}") });
    Ok(Call { cmd, input: line(&path), sftp: true })
}

/// sftp reads commands line by line and expands wildcards, so names that could be misread are refused.
fn quote(p: &str) -> Result<String, Fail> {
    if p.is_empty() || p.chars().any(|c| c.is_control() || "\"\\*?[]".contains(c)) { return Err(Fail::Final("That file name can't be used with SFTP.".into())); }
    // Without the ./ a name starting with a dash would be read as an option.
    Ok(if p.starts_with('-') { format!("\"./{p}\"") } else { format!("\"{p}\"") })
}

async fn run(call: Call) -> Result<String, Fail> {
    let Call { mut cmd, input, sftp } = call;
    own_group(&mut cmd);
    let mut child = cmd.stdin(Stdio::piped()).env("LC_ALL", "C").spawn().map_err(|e| Fail::Final(e.to_string()))?;
    let _g = Group::new(child.id().unwrap_or(0) as i32);
    let (out, err) = (tokio::spawn(tail(child.stdout.take().unwrap())), tokio::spawn(tail(child.stderr.take().unwrap())));
    if let Some(mut i) = child.stdin.take() { let _ = i.write_all(input.as_bytes()).await; }
    let st = child.wait().await.map_err(|e| Fail::Final(e.to_string()))?;
    let (out, err) = (out.await.unwrap_or_default(), err.await.unwrap_or_default());
    if st.success() { return Ok(out); }
    Err(if sftp { sftp_err(&err) } else { curl_err(st.code().unwrap_or(-1)) })
}

fn curl_err(code: i32) -> Fail {
    let last = |s: &str| Fail::Final(s.into());
    match code {
        67 => Fail::Password,
        9 => last("The server doesn't allow access to that folder."),
        19 | 78 => last("The file isn't there any more."),
        23 => last("Couldn't write the file. The disk may be full."),
        35 | 51 | 58 | 60 => last("The server's certificate can't be trusted, so hatak stopped."),
        6 | 7 => Fail::Retry("Couldn't connect to the server.".into()),
        12 | 18 | 28 | 52 | 55 | 56 => Fail::Retry("The connection dropped.".into()),
        n => Fail::Final(format!("The server answered with error {n}.")),
    }
}
fn sftp_err(err: &str) -> Fail {
    let low = err.to_lowercase();
    let has = |s: &str| low.contains(s);
    if has("host key verification failed") || has("host key is known") { Fail::Final("hatak doesn't know this server. Connect to it once with ssh in Terminal, check its key, then try again.".into()) }
    else if has("not found") || has("no such file") { Fail::Final("The file isn't there any more.".into()) }
    else if has("permission denied (") || has("too many authentication") { Fail::Final("The server didn't accept your SSH key.".into()) }
    else if has("permission denied") { Fail::Final("The server doesn't allow access to that file.".into()) }
    else if has("no space left") { Fail::Final("The disk is full.".into()) }
    else if has("could not resolve") || has("refused") || has("timed out") || has("reset") || has("closed") || has("lost connection") { Fail::Retry("Couldn't connect to the server.".into()) }
    else { Fail::Final("The server couldn't send that file.".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_cannot_smuggle_commands_or_wildcards() {
        for p in ["a\nrm b", "a\"b", "a*", "a[1]", "a\\b", ""] { assert!(quote(p).is_err(), "{p:?}"); }
        assert_eq!(quote("/a b.txt").unwrap(), "\"/a b.txt\"");
        assert_eq!(quote("-x").unwrap(), "\"./-x\"");
        let u = parse("ftp://me@h/x").unwrap();
        assert!(curl(&u, Some("a\nurl = x")).is_err());
        assert!(!format!("{:?}", curl(&u, Some("ecret")).unwrap().cmd.as_std()).contains("ecret"), "password must go in through stdin");
        assert!(curl(&u, Some("a\"b\\c")).unwrap().input.contains(r#"user = "me:a\"b\\c""#));
    }

    #[test]
    fn unknown_hosts_and_bad_logins_are_not_retried() {
        assert!(matches!(sftp_err("Host key verification failed.\nConnection closed"), Fail::Final(_)));
        assert!(matches!(sftp_err("me@h: Permission denied (publickey).\nConnection closed"), Fail::Final(_)));
        assert!(matches!(sftp_err("Connection closed"), Fail::Retry(_)));
        assert_eq!(curl_err(67), Fail::Password);
        assert!(matches!(curl_err(78), Fail::Final(_)) && matches!(curl_err(7), Fail::Retry(_)));
    }
}
