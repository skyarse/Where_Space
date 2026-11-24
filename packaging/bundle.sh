#!/usr/bin/env bash
set -euo pipefail

project="$(cd "$(dirname "$0")/.." && pwd)"
output="${1:-$project/Where-Space-0.1.0-x86_64.flatpak}"
appid=io.github.skyarse.WhereSpace
arch=x86_64

cd "$project"
binary="${WHERE_SPACE_BINARY:-}"
if [[ -z "$binary" ]]; then
    cargo build --release --locked
    binary="${CARGO_TARGET_DIR:-$project/target}/release/where-space"
fi
build="$(mktemp -d)"
trap 'rm -rf "$build"' EXIT

install -Dm755 "$binary" "$build/app/files/bin/where-space"
install -Dm644 packaging/metadata "$build/app/metadata"
install -Dm644 "packaging/$appid.desktop" "$build/app/files/share/applications/$appid.desktop"
install -Dm644 "packaging/$appid.metainfo.xml" "$build/app/files/share/metainfo/$appid.metainfo.xml"
install -Dm644 "packaging/$appid.svg" "$build/app/files/share/icons/hicolor/scalable/apps/$appid.svg"
app_info="$build/app/files/share/app-info"
mkdir -p "$app_info/xmls"
{
    printf '%s\n' '<?xml version="1.0" encoding="UTF-8"?>' '<components version="0.16">'
    sed '1d' "packaging/$appid.metainfo.xml"
    printf '%s\n' '</components>'
} | gzip -n -c > "$app_info/xmls/$appid.xml.gz"
install -Dm644 "packaging/$appid.png" "$app_info/icons/flatpak/128x128/$appid.png"

flatpak build-finish "$build/app"
flatpak build-export --arch="$arch" "$build/repo" "$build/app" stable
flatpak build-bundle --arch="$arch" --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo "$build/repo" "$output" "$appid" stable
