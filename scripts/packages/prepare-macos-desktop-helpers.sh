#!/usr/bin/env bash
# Called by Tauri's macOS beforeBuildCommand for native and universal bundles.
set -euo pipefail
if [[ $(uname -s) != Darwin ]]; then
    echo 'Preparing a macOS bundle requires the native codesign and lipo tools.' >&2
    exit 1
fi

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
cargo_manifest="$root/src-tauri/Cargo.toml"
target_dir=$(cargo metadata --locked --no-deps --format-version 1 --manifest-path "$cargo_manifest" | node -pe "JSON.parse(require('node:fs').readFileSync(0, 'utf8')).target_directory")
target=${TAURI_ENV_TARGET_TRIPLE:-$(rustc -vV | sed -n 's/^host: //p')}
case "$target" in
    universal-apple-darwin) architectures=(x86_64 aarch64) ;;
    x86_64-apple-darwin) architectures=(x86_64) ;;
    aarch64-apple-darwin) architectures=(aarch64) ;;
    *) echo "Unsupported macOS target: $target" >&2; exit 1 ;;
esac

dir="$root/src-tauri/resources/desktop-apps"
hashes="$root/src-tauri/resources/.desktop-app-helpers.sha256"
bash "$root/scripts/packages/prepare-binary-delta.sh" "$target_dir/desktop-app-tools"
/usr/bin/codesign --force --sign - "$dir/BinaryDelta"
/usr/bin/codesign --verify --strict "$dir/BinaryDelta"

bins=()
for arch in "${architectures[@]}"; do
    triple="$arch-apple-darwin"
    cargo build --locked --release --manifest-path "$cargo_manifest" --target "$triple" --features macos-bundle-helper --bin cr-switch-macos-bundle-commit
    bins+=("$target_dir/$triple/release/cr-switch-macos-bundle-commit")
done

stage=$(mktemp -d "$root/src-tauri/resources/.desktop-helper-build.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
if (( ${#bins[@]} > 1 )); then
    /usr/bin/lipo "${bins[@]}" -create -output "$stage/BundleCommit"
else
    cp "${bins[0]}" "$stage/BundleCommit"
fi
chmod 755 "$stage/BundleCommit"
/usr/bin/codesign --force --sign - "$stage/BundleCommit"
/usr/bin/codesign --verify --strict "$stage/BundleCommit"
mv -f "$stage/BundleCommit" "$dir/BundleCommit"
(cd "$dir" && /usr/bin/shasum -a 256 BinaryDelta BundleCommit) > "$stage/hashes"
mv -f "$stage/hashes" "$hashes"
