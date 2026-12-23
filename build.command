#!/bin/bash
# Double-click to build hatak.app in this folder. Safe to run again after changes.
set -euo pipefail
cd "$(dirname "$0")"
exec > >(tee build.log) 2>&1
trap 'echo; echo "The build stopped. Copy the lines above to Claude and it can fix them."' ERR
[ "$(uname -s)-$(uname -m)" = "Darwin-arm64" ] || { echo "This build is for Apple silicon Macs."; exit 1; }
xcode-select -p >/dev/null 2>&1 || { echo "Apple's command line tools are missing. Run: xcode-select --install"; exit 1; }
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"
command -v rustup >/dev/null || { echo "Rust is missing. Install it from https://rustup.rs and run this again."; exit 1; }

mkdir -p tools
check() { [ "$(shasum -a 256 "$1" | cut -d' ' -f1)" = "$2" ] || { echo "The checksum for $1 is wrong, so it was not used."; rm -f "$1"; exit 1; }; }

if [ ! -x tools/ffmpeg ]; then
  echo "Getting FFmpeg"
  curl -fL --progress-bar -o tools/ffmpeg.zip https://files.pythonhosted.org/packages/24/d3/be06b86c75acc49113aaf869b8c3d1e721ee01e1d1d7fa12cfc7d9708ea3/imageio_ffmpeg-0.7.0-py3-none-macosx_11_0_arm64.whl
  check tools/ffmpeg.zip 5cb5c37d3c19aa8e7cd95b9f4833e6a3d9fd33e4b1d126a42995b14aef9fef02
  unzip -p tools/ffmpeg.zip imageio_ffmpeg/binaries/ffmpeg-macos-aarch64-v7.1 > tools/ffmpeg.tmp
  chmod +x tools/ffmpeg.tmp; mv tools/ffmpeg.tmp tools/ffmpeg; rm tools/ffmpeg.zip
fi
if [ ! -x tools/yt-dlp ]; then
  echo "Getting yt-dlp"
  base=$(curl -fsSLI -o /dev/null -w '%{url_effective}' https://github.com/yt-dlp/yt-dlp/releases/latest | sed 's#/tag/#/download/#')
  curl -fL --progress-bar -o tools/yt-dlp.tmp "$base/yt-dlp_macos"
  want=$(curl -fsSL "$base/SHA2-256SUMS" | awk '$2=="yt-dlp_macos"{print $1}')
  check tools/yt-dlp.tmp "$want"
  chmod +x tools/yt-dlp.tmp; mv tools/yt-dlp.tmp tools/yt-dlp
fi

echo "Building hatak (the first time takes a few minutes)"
rust=$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)
rustup toolchain install "$rust" --profile minimal --no-self-update
export PATH="$(dirname "$(rustup which --toolchain "$rust" cargo)"):$PATH"
cargo build --release --locked --bin hatak

app=target/hatak.app
rm -rf "$app"; mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/hatak "$app/Contents/MacOS/hatak"
cp tools/ffmpeg tools/yt-dlp "$app/Contents/Resources/"
set_dir=target/icon.iconset; rm -rf "$set_dir"; mkdir -p "$set_dir"
for s in 16 32 128 256 512; do
  sips -z $s $s icons/icon.png --out "$set_dir/icon_${s}x${s}.png" >/dev/null
  sips -z $((s*2)) $((s*2)) icons/icon.png --out "$set_dir/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$set_dir" -o "$app/Contents/Resources/icon.icns"
cat > "$app/Contents/Info.plist" <<'P'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>hatak</string>
<key>CFBundleDisplayName</key><string>hatak</string>
<key>CFBundleIdentifier</key><string>dev.denmarkamanodaya.hatak</string>
<key>CFBundleExecutable</key><string>hatak</string>
<key>CFBundleIconFile</key><string>icon</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>0.2.0</string>
<key>CFBundleVersion</key><string>2</string>
<key>LSMinimumSystemVersion</key><string>11.0</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
P
codesign --force -s - "$app/Contents/Resources/ffmpeg"
codesign --force -s - "$app"
codesign --verify "$app"
osascript -e 'quit app "hatak"' >/dev/null 2>&1 || true
rm -rf hatak.app; mv "$app" hatak.app
dest=/Applications; [ -w "$dest" ] || { dest="$HOME/Applications"; mkdir -p "$dest"; }
rm -rf "$dest/hatak.app"; ditto hatak.app "$dest/hatak.app"
echo; echo "Done. hatak is installed in $dest. Opening it now."
open "$dest/hatak.app"
