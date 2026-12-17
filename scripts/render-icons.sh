#!/usr/bin/env bash
# Render crates/keiko-web/icons-src/seal.html into the PWA icons.
# Needs google-chrome (or $CHROME), ImageMagick, and network for the web font.
set -euo pipefail
cd "$(dirname "$0")/.."
src="$PWD/crates/keiko-web/icons-src/seal.html"
out=crates/keiko-web/public/icons
chrome="${CHROME:-google-chrome}"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

shot() {
  "$chrome" --headless=new --disable-gpu --hide-scrollbars --force-device-scale-factor=2 \
    --window-size=512,512 --virtual-time-budget=8000 --screenshot="$2" "file://$src$1" >/dev/null 2>&1
}
shot "" "$tmp/full.png"
shot "?maskable" "$tmp/maskable.png"

for s in 180:apple-touch-icon 192:icon-192 512:icon-512; do
  magick "$tmp/full.png" -resize "${s%%:*}x${s%%:*}" -strip "$out/${s#*:}.png"
done
magick "$tmp/maskable.png" -resize 512x512 -strip "$out/icon-maskable-512.png"
