#!/bin/sh
# Packs target/release/Panoptes.app (made by install-app.sh) into the release
# .dmg: a plain volume with the app and an Applications shortcut.
#
#   sh scripts/install-app.sh --no-open && sh scripts/make-dmg.sh
set -eu

cd "$(dirname "$0")/.."

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
volume="Panoptes $version"
app="target/release/Panoptes.app"
dmg="target/release/Panoptes_${version}_aarch64.dmg"
work="target/release/dmg"

if [ ! -d "$app" ]; then
	echo "$app is missing; run sh scripts/install-app.sh --no-open first" >&2
	exit 1
fi

rm -rf "$work"
mkdir -p "$work/stage"
ditto "$app" "$work/stage/Panoptes.app"
ln -s /Applications "$work/stage/Applications"

hdiutil create -volname "$volume" -srcfolder "$work/stage" -fs HFS+ \
	-format UDZO -imagekey zlib-level=9 -ov "$dmg" >/dev/null
hdiutil verify "$dmg" >/dev/null
rm -rf "$work"
echo "Built $dmg"
