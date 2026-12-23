# hatak

A download manager for Mac. Paste a link and it saves the video, playlist or file.

## Build it

Double-click `build.command`. It needs Rust and Apple's command line tools. It downloads yt-dlp and FFmpeg into `tools/`, checks them, builds `hatak.app` in this folder, copies it to Applications and opens it. The output is saved in `build.log`.

If macOS won't open the script, run `bash build.command` in Terminal from this folder.

## Add the Chrome button

1. Open `chrome://extensions` and turn on Developer mode.
2. Choose Load unpacked and pick the `extension` folder.
3. In hatak, open Settings and copy the pairing code. Paste it into the extension.

"Send Chrome downloads to hatak" is off until you turn it on.

## What it takes

- Links to videos, playlists and files: `http`, `https`, `ftp`, `ftps`, `sftp`.
- Add several: one link per line. `page[01-50].tif` becomes 50 links. Up to 500 at a time.
- Finished files are sorted into Video, Music, Documents and Apps, unless you pick a folder yourself. Settings turns this off.
- The schedule only starts downloads while hatak is open and the Mac is awake.
- A dropped connection or busy site is tried again after 1, 5 and 15 minutes.

## Rights

hatak is for your own private use. Save only what you own, what is openly licensed or in the public domain, or what you have permission to save.

- A video starts by itself only when the site names a Creative Commons or public domain licence. Any other video waits in Needs OK until you confirm.
- Your confirmation is saved with the download. It doesn't make a forbidden download allowed: sites such as YouTube don't allow downloading without permission, even for private use, and a Creative Commons label doesn't change the site's own terms.
- Direct file links aren't checked, because they carry no licence information.
- Copy-protected video isn't supported. hatak doesn't use your browser logins.

## Limits

- Videos from one site download one at a time.
- Pause and resume need the site to support it. hatak tells you when it doesn't.
- Plain FTP isn't encrypted. Use FTPS or SFTP when the server has it.
- Server passwords are kept in memory only, so hatak asks again after it restarts.
- SFTP uses the SSH keys and known servers this Mac already has. Connect once with `ssh` first.
- When a video site stops working, use Settings, Video tool, Update.

## Where things are

- `src/file.rs`: split downloads. `src/video.rs`: yt-dlp and FFmpeg. `src/remote.rs`: FTP and SFTP. `src/rules.rs`: licence, schedule and sorting rules. `src/engine.rs`: queue and saved state. `src/bridge.rs`: Chrome link.
- `ui/`: the window. `extension/`: the Chrome button.
- The download list and settings are saved in `~/Library/Application Support/dev.denmarkamanodaya.hatak`.

Run the tests with `cargo test`. Set `HATAK_YTDLP` and `HATAK_FFMPEG` to the files in `tools/` to include the video test.
