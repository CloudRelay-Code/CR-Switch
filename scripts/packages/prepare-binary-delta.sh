#!/usr/bin/env bash
# Sparkle 2.9.1 reads the patch format used in the signed OpenAI appcast.
set -euo pipefail
if [[ $(uname -s) != Darwin ]]; then exit 0; fi

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
dest="$root/src-tauri/resources/desktop-apps/BinaryDelta"
cache_dir=${1:-"$root/src-tauri/target/desktop-app-tools"}
raw="$cache_dir/Sparkle-2.9.1-BinaryDelta"
archive_hash=c0dde519fd2a43ddfc6a1eb76aec284d7d888fe281414f9177de3164d98ba4c7
helper_hash=5c31312b5dd6bbfa4d3adf79360f0851b9369a72b5facf7f7b4df0906f4fcf67
url='https://github.com/sparkle-project/Sparkle/releases/download/2.9.1/Sparkle-2.9.1.tar.xz'
digest() { shasum -a 256 "$1" | awk '{ print $1 }'; }
# Some Command Line Tools parse a second architecture as another input file.
verify_universal() {
    /usr/bin/lipo "$1" -verify_arch arm64
    /usr/bin/lipo "$1" -verify_arch x86_64
}

mkdir -p "$cache_dir"
for output in "$raw" "$dest"; do
    if [[ -L "$output" || ( -e "$output" && ! -f "$output" ) ]]; then
        echo 'The BinaryDelta cache and resource must be regular files.' >&2
        exit 1
    fi
done
if [[ -f "$raw" && $(digest "$raw") == "$helper_hash" ]]; then
    verify_universal "$raw"
    install -m 755 "$raw" "$dest"
    exit 0
fi
if [[ -f "$dest" && $(digest "$dest") == "$helper_hash" ]]; then
    verify_universal "$dest"
    install -m 755 "$dest" "$raw"
    chmod 755 "$dest"
    exit 0
fi

temp=$(mktemp -d)
trap 'rm -rf "$temp"' EXIT
fetch=(--disable --fail --show-error --silent --location --proto '=https' --proto-redir '=https' --connect-timeout 8 --max-time 120 --retry 1)
if ! curl "${fetch[@]}" "$url" -o "$temp/Sparkle.tar.xz"; then
    # The GitHub API exposes the identical pinned release asset.
    curl "${fetch[@]}" -H 'Accept: application/octet-stream' \
        'https://api.github.com/repos/sparkle-project/Sparkle/releases/assets/383340503' -o "$temp/Sparkle.tar.xz"
fi
[[ $(digest "$temp/Sparkle.tar.xz") == "$archive_hash" ]]
tar -xJf "$temp/Sparkle.tar.xz" -C "$temp" ./bin/BinaryDelta
[[ -f "$temp/bin/BinaryDelta" && ! -L "$temp/bin/BinaryDelta" && $(digest "$temp/bin/BinaryDelta") == "$helper_hash" ]]
verify_universal "$temp/bin/BinaryDelta"
install -m 755 "$temp/bin/BinaryDelta" "$raw"
install -m 755 "$temp/bin/BinaryDelta" "$dest"
