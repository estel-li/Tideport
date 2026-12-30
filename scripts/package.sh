#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
export DEVELOPER_DIR="${DEVELOPER_DIR:-/Applications/Xcode.app/Contents/Developer}"
profile="${1:-release}"
case "$profile" in
  release) app="dist/Tideport.app"; suffix="" ;;
  debug) app="target/TideportDev.app"; suffix=".dev" ;;
  *) echo "usage: $0 [release|debug]" >&2; exit 2 ;;
esac
if [[ "${SKIP_BUILD:-0}" != 1 ]]; then
    if [[ "$profile" == "debug" ]]; then cargo build --locked; else cargo build --release --locked; fi
fi
mkdir -p "$app/Contents/"{MacOS,Resources} target/Tideport.iconset
cp "target/$profile/tideport" "$app/Contents/MacOS/tideport"
sed 's/width="256" height="256"/width="1024" height="1024"/' assets/mark.svg >target/icon.svg
sips -s format png target/icon.svg --out target/icon.png >/dev/null
for dim in 16 32 128 256 512; do
  sips -z "$dim" "$dim" target/icon.png --out "target/Tideport.iconset/icon_${dim}x${dim}.png" >/dev/null
  sips -z "$((dim * 2))" "$((dim * 2))" target/icon.png --out "target/Tideport.iconset/icon_${dim}x${dim}@2x.png" >/dev/null
done
iconutil -c icns target/Tideport.iconset -o "$app/Contents/Resources/Tideport.icns"
sed "s/APP_SUFFIX/$suffix/g" assets/Info.plist > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
echo "$PWD/$app"
