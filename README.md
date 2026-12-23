# Hatak

A download manager for Mac. Paste a link and it saves the video or file.

## Build it

Double-click `build.command`. It needs Rust and Apple's command line tools. It downloads yt-dlp and FFmpeg into `tools/`, checks them, builds `Hatak.app` in this folder, copies it to Applications and opens it. The output is saved in `build.log`.

If macOS won't open the script, run `bash build.command` in Terminal from this folder.

## Add the Chrome button

1. Open `chrome://extensions` and turn on Developer mode.
2. Choose Load unpacked and pick the `extension` folder.
3. In Hatak, open Settings and copy the pairing code. Paste it into the extension.

"Send Chrome downloads to Hatak" is off until you turn it on.

## Limits

- Copy-protected video (Netflix and similar) doesn't work.
- Hatak doesn't use your browser logins, so links that need an account fail.
- Pause and resume need the site to support it. Hatak tells you when it doesn't.
- When a video site stops working, use Settings, Video tool, Update.
- Save only what you own or have permission to save.

## Where things are

- `src/file.rs`: split downloads. `src/video.rs`: yt-dlp and FFmpeg. `src/engine.rs`: queue and saved state. `src/bridge.rs`: Chrome link.
- `ui/`: the window. `extension/`: the Chrome button.
- The download list and settings are saved in `~/Library/Application Support/dev.denmarkamanodaya.hatak`.

Run the tests with `cargo test`. Set `HATAK_YTDLP` and `HATAK_FFMPEG` to the files in `tools/` to include the video test.
