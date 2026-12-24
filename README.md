<h1 align="center">hatak</h1>

<p align="center">A download manager for Mac. Paste a link and it saves the file, video or playlist.<br><em>Hatak</em> is Filipino for "pull".</p>

<p align="center">
  <a href="LICENSE"><img alt="MIT licence" src="https://img.shields.io/badge/licence-MIT-0a64d8?style=flat-square"></a>
  <img alt="macOS on Apple silicon" src="https://img.shields.io/badge/macOS-Apple%20silicon-0a64d8?style=flat-square&logo=apple&logoColor=white">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-0a64d8?style=flat-square&logo=rust&logoColor=white">
  <img alt="Tauri 2" src="https://img.shields.io/badge/Tauri-2-0a64d8?style=flat-square&logo=tauri&logoColor=white">
  <img alt="Last commit" src="https://img.shields.io/github/last-commit/denmarkamanodaya/hatak?style=flat-square&color=0a64d8">
</p>

![The hatak window with downloads running, paused, finished and waiting for confirmation](docs/screenshots/downloads.png)

[Features](#features) · [Install](#install) · [Using it responsibly](#using-it-responsibly) · [Screenshots](#screenshots) · [More](#more)

## Features

| | |
|---|---|
| **One clear list** | Sort, search and select many at once. Right-click for every action, double-click for the details of each part |
| **Fast files** | Splits a file over up to 16 connections, resumes after a pause or restart, and can check a SHA-256 checksum |
| **Videos and playlists** | Pick the quality, subtitles or audio only. Tick the playlist items you want |
| **Rights check** | A video starts by itself only when the site names an open licence. Any other waits for you to confirm |
| **Batches** | One link per line. `page[01-50].tif` becomes 50 links |
| **Schedule** | Downloads only in the hours and on the days you choose |
| **Automatic retry** | Tries dropped connections and busy sites again after 1, 5 and 15 minutes |
| **Sorting** | Puts finished files into Video, Music, Documents and Apps |
| **FTP, FTPS and SFTP** | Resumes too. Server passwords are never written to disk |
| **Chrome button** | Sends links, and downloads if you want, from Chrome to hatak |

## Install

There is no ready-made app to download, so you build it on your own Mac. You need an Apple silicon Mac, [Rust](https://rustup.rs) and Apple's command line tools (`xcode-select --install`).

```bash
git clone https://github.com/denmarkamanodaya/hatak.git
cd hatak
bash build.command
```

The script downloads yt-dlp and FFmpeg, checks them against their checksums, builds `hatak.app`, copies it to Applications and opens it.

**For some video sites**, yt-dlp also needs [Deno](https://deno.com) or Node 20 or later. hatak finds either one by itself.

<details>
<summary><strong>Add the Chrome button</strong></summary>

1. Open `chrome://extensions` and turn on Developer mode.
2. Choose **Load unpacked** and pick the `extension` folder.
3. In hatak, open **Settings** and copy the pairing code. Paste it into the extension.

"Send Chrome downloads to hatak" is off until you turn it on. The extension talks only to hatak on the same computer.

</details>

## Using it responsibly

Save only what you own, what is openly licensed or in the public domain, or what you have permission to save.

- **Your confirmation is a record, not a permission.** Sites such as YouTube don't allow downloading without permission, even for private use.
- **A Creative Commons label covers copyright only.** The site's own terms still apply.
- **Direct file links aren't checked**, because they carry no licence information.
- **Copy-protected video isn't supported**, and hatak doesn't use your browser logins.

You are responsible for what you download. The rules differ between countries, and nothing here is legal advice.

## Screenshots

These show the app's own interface with sample data.

| Rights check | Playlist |
|---|---|
| ![A video without an open licence, with the download button off until rights are confirmed](docs/screenshots/rights.png) | ![Choosing videos from a playlist](docs/screenshots/playlist.png) |

| Details | Settings |
|---|---|
| ![One download with its parts and progress](docs/screenshots/details.png) | ![Settings with the schedule turned on](docs/screenshots/settings.png) |

## More

<details>
<summary><strong>Limits</strong></summary>

- Videos from one site download one at a time.
- A batch or playlist adds up to 500 links.
- The schedule needs hatak open and the Mac awake at the start time. hatak keeps the Mac awake while it downloads, unless you close the lid.
- Pause and resume need the site to support it. hatak tells you when it doesn't.
- Plain FTP isn't encrypted. Use FTPS or SFTP when the server has it.
- hatak asks for server passwords again after it restarts.
- SFTP uses the SSH keys and known servers your Mac already has. Connect once with `ssh` first.

</details>

<details>
<summary><strong>When something doesn't work</strong></summary>

| Problem | Try this |
|---|---|
| A video site stops working | Settings, Video tool, **Update** |
| A server is slow or refuses you | Lower **Connections per file** in Settings |
| macOS won't open `build.command` | Run `bash build.command` in Terminal |
| The Chrome button says hatak isn't open | Open hatak, then check the pairing code |

</details>

<details>
<summary><strong>How it is built</strong></summary>

| Where | What |
|---|---|
| `src/engine.rs` | Queue, saved list, schedule, retries and the rights check |
| `src/file.rs` | Split downloads |
| `src/video.rs` | yt-dlp and FFmpeg |
| `src/remote.rs` | FTP and SFTP, through the tools that come with macOS |
| `src/rules.rs` | Licence, schedule, sorting and numbered link rules |
| `src/bridge.rs` | The link to Chrome, on this computer only |
| `ui/` | The window, in plain HTML, CSS and JavaScript |
| `extension/` | The Chrome button |

The download list and settings are saved in `~/Library/Application Support/dev.denmarkamanodaya.hatak`.

</details>

<details>
<summary><strong>Run the tests</strong></summary>

```bash
HATAK_YTDLP="$PWD/tools/yt-dlp" HATAK_FFMPEG="$PWD/tools/ffmpeg" cargo test
```

Run `build.command` once first to get the tools. Without the two variables, the real video test is skipped. The tests need Python 3 and start small web, FTP and SSH servers that only this computer can reach.

</details>

## Licence

The code is [MIT](LICENSE). [yt-dlp](https://github.com/yt-dlp/yt-dlp) and [FFmpeg](https://ffmpeg.org) aren't part of this repository and have their own licences. If you pass on a built app, it contains FFmpeg, so its licence terms apply to you.
