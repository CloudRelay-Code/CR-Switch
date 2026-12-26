#!/usr/bin/env bash
set -euo pipefail
test "${RUNNER_ENVIRONMENT:-}" = github-hosted
version=$(node -p "require('./package.json').version")
name="CR-Switch.app"
app="src-tauri/target/universal-apple-darwin/release/bundle/macos/$name"
plist="$app/Contents/Info.plist"
get_plist() { /usr/libexec/PlistBuddy -c "Print $1" "$2"; }
test "$(get_plist :CFBundleIdentifier "$plist")" = com.cloudrelay.crswitch
test "$(get_plist :CFBundleDisplayName "$plist")" = CR-Switch
test "$(get_plist :CFBundleShortVersionString "$plist")" = "$version"
python3 - "$plist" <<'PY'
import plistlib, sys
with open(sys.argv[1], 'rb') as f:
    types = plistlib.load(f)['CFBundleURLTypes']
if not any('crswitch' in entry['CFBundleURLSchemes'] for entry in types):
    raise SystemExit('Missing crswitch URL scheme')
PY
exe=$(get_plist :CFBundleExecutable "$plist")
verify_universal() {
    lipo "$1" -verify_arch x86_64
    lipo "$1" -verify_arch arm64
}
verify_universal "$app/Contents/MacOS/$exe"
helper_hashes="$PWD/src-tauri/resources/.desktop-app-helpers.sha256"
check_desktop_helper() {
    local dir="$1/Contents/Resources/desktop-apps"
    test -x "$dir/BinaryDelta"
    test -x "$dir/BundleCommit"
    test "$(wc -c < "$dir/BundleCommit")" -lt 134217728
    test -s "$dir/Sparkle-LICENSE.txt"
    test -s "$dir/Codex-App-Manager-LICENSE.txt"
    (cd "$dir" && /usr/bin/shasum -a 256 -c "$helper_hashes")
    verify_universal "$dir/BundleCommit"
    codesign --verify --strict "$dir/BundleCommit"
    verify_universal "$dir/BinaryDelta"
    codesign --verify --strict "$dir/BinaryDelta"
}
check_desktop_helper "$app"
check_licenses() {
    local resources="$1/Contents/Resources"
    cmp LICENSE "$resources/LICENSE"
    cmp THIRD_PARTY_NOTICES.md "$resources/THIRD_PARTY_NOTICES.md"
    test ! -e "$resources/gateway"
    test -x "$resources/cr-code/cr-code"
    cmp src-tauri/target/cr-code-bundle/source.json "$resources/cr-code/source.json"
    cmp src-tauri/target/cr-code-bundle/LICENSE "$resources/cr-code/LICENSE"
    cmp src-tauri/target/cr-code-bundle/NOTICE.md "$resources/cr-code/NOTICE.md"
}
check_cursor_helper() {
    python3 scripts/packages/prepare_cursor_byok.py --target universal-apple-darwin \
        --check-installed "$1/Contents/Resources/cursor-byok"
}
check_licenses "$app"
check_cursor_helper "$app"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
codesign -dv --verbose=4 "$app" 2>&1 | grep -F 'Signature=adhoc'

mkdir -p release-assets
prefix="release-assets/CR-Switch-v$version-macOS"
ditto -c -k --sequesterRsrc --keepParent "$app" "$prefix.zip"
COPYFILE_DISABLE=1 tar -czf "$prefix.app.tar.gz" -C "$(dirname "$app")" "$name"
updater_stage=$(mktemp -d)
tar -xzf "$prefix.app.tar.gz" -C "$updater_stage"
codesign --verify --strict "$updater_stage/$name"
stage=$(mktemp -d)
ditto "$app" "$stage/$name"
ln -s /Applications "$stage/Applications"
hdiutil create -fs HFS+ -format UDZO -volname CR-Switch -srcfolder "$stage" "$prefix.dmg"

installed="/Applications/$name"
python3 scripts/packages/verify.py seed
login_path() { osascript -e 'tell application "System Events" to get the path of login item "CC Switch"'; }
volume=$(mktemp -d)
hdiutil attach "$prefix.dmg" -readonly -nobrowse -mountpoint "$volume"
trap 'hdiutil detach "$volume"' EXIT
test -L "$volume/Applications"

# Install both application bundles and verify the original login item still points to CC Switch.
legacy="/Applications/CC Switch.app"
test ! -e "$installed"
test ! -e "$legacy"
sudo ditto "$volume/$name" "$installed"
verify_coexistence() {
    local baseline=$1 old_version=$2 old_zip old_stage
    old_zip=$(python3 scripts/packages/verify.py download macOS.zip "$baseline")
    old_stage=$(mktemp -d)
    ditto -x -k "$old_zip" "$old_stage"
    sudo ditto "$old_stage/CC Switch.app" "$legacy"
    test "$(get_plist :CFBundleIdentifier "$legacy/Contents/Info.plist")" = com.ccswitch.desktop
    test "$(get_plist :CFBundleShortVersionString "$legacy/Contents/Info.plist")" = "$old_version"
    osascript -e 'tell application "System Events" to make login item at end with properties {name:"CC Switch", path:"/Applications/CC Switch.app", hidden:false}'
    test "$(login_path)" = "$legacy"
    test "$(get_plist :CFBundleIdentifier "$installed/Contents/Info.plist")" = com.cloudrelay.crswitch
    check_desktop_helper "$installed"
    codesign --verify --deep --strict "$installed"
    check_licenses "$installed"
    check_cursor_helper "$installed"
    osascript -e 'tell application "System Events" to delete login item "CC Switch"'
    python3 scripts/packages/verify.py verify
    sudo rm -rf "$legacy"
}
verify_coexistence 4.0.45 4.0.45
verify_coexistence r1 4.0.46

# Install the real historical cask via a local tap, then follow the ordinary Homebrew
# uninstall instructions. Its original Ruby definition includes a zap stanza for old
# settings, so this also verifies that a regular uninstall preserves the data.
export HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_INSTALL_CLEANUP=1 HOMEBREW_NO_ANALYTICS=1
tap=cr-switch-ci/previous
brew tap-new "$tap"
tap_dir=$(brew --repository "$tap")
mkdir -p "$tap_dir/Casks"
cask="$tap_dir/Casks/cc-switch.rb"
curl -fsSL --retry 3 -o "$cask" 'https://raw.githubusercontent.com/Homebrew/homebrew-cask/0a3f7cf2b00404a1c8b1daa4fc4d76e6c9c4855c/Casks/c/cc-switch.rb'
echo "5b3d469dd22d98822b7ad8f4cb1b3c93d4640af3fcd4c876cd328633d263efea  $cask" | shasum -a 256 -c -
brew install --cask "$tap/cc-switch"
brew list --cask | grep -Fx cc-switch
test "$(get_plist :CFBundleShortVersionString "$legacy/Contents/Info.plist")" = 4.0.45
brew uninstall --cask cc-switch
test ! -e "$legacy"
listed=$(brew list --cask)
if grep -Fxq cc-switch <<<"$listed"; then exit 1; fi
python3 scripts/packages/verify.py verify
test "$(get_plist :CFBundleShortVersionString "$installed/Contents/Info.plist")" = "$version"
brew untap "$tap"
zip_stage=$(mktemp -d)
ditto -x -k "$prefix.zip" "$zip_stage"
cmp "$installed/Contents/MacOS/$exe" "$zip_stage/$name/Contents/MacOS/$exe"
check_desktop_helper "$installed"
check_desktop_helper "$zip_stage/$name"
check_licenses "$zip_stage/$name"
check_cursor_helper "$zip_stage/$name"
codesign --verify --deep --strict "$installed"
codesign --verify --deep --strict "$zip_stage/$name"

launch_services=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
"$launch_services" -f "$installed"
swift - "$installed" <<'SWIFT'
import AppKit
let url = URL(string: "crswitch://v1/import")!
let expected = URL(fileURLWithPath: CommandLine.arguments[1]).resolvingSymlinksInPath()
let registered = NSWorkspace.shared.urlsForApplications(toOpen: url)
guard registered.map({ $0.resolvingSymlinksInPath().path }).contains(expected.path) else {
    fatalError("The installed app is not registered for crswitch://")
}
SWIFT
python3 scripts/packages/verify.py verify
printf 'macOS · %s · Universal (arm64, x86_64), ad-hoc signature verified, no notarization performed. DMG coexistence with CC Switch 4.0.45 and CR-Switch r1, ZIP, login item, Homebrew cask removal, preserved data and deep-link registration passed.\n' "$version" >> "$GITHUB_STEP_SUMMARY"
