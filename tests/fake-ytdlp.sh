#!/bin/bash
# Stands in for yt-dlp. The host name in the link picks the behaviour.
url="${@: -1}"
if [[ " $* " == *" -J "* ]]; then
  licence=null; [[ $url == *open.test* ]] && licence='"Creative Commons Attribution license (reuse allowed)"'
  echo "{\"title\":\"Clip\",\"extractor_key\":\"Fake\",\"license\":$licence,\"formats\":[{\"vcodec\":\"h264\",\"height\":720}]}"
  exit
fi
while [ $# -gt 0 ]; do [ "$1" = -P ] && dir="$2"; shift; done
echo "HTKNAME|Clip"; echo "HTK|50|100|NA|10|5"
[[ $url == *slow* ]] && sleep 2
echo video > "$dir/Clip.mp4"; echo "HTKFILE|$dir/Clip.mp4"
