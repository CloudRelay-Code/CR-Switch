#!/usr/bin/env bash
set -euo pipefail
test "${RUNNER_ENVIRONMENT:-}" = github-hosted
version=$(node -p "require('./package.json').version")
name="CC Switch.app"
app="src-tauri/target/universal-apple-darwin/release/bundle/macos/$name"
plist="$app/Contents/Info.plist"
get_plist() { /usr/libexec/PlistBuddy -c "Print $1" "$2"; }
test "$(get_plist :CFBundleIdentifier "$plist")" = com.ccswitch.desktop
test "$(get_plist :CFBundleDisplayName "$plist")" = CR-Switch
test "$(get_plist :CFBundleShortVersionString "$plist")" = "$version"
python3 - "$plist" <<'PY'
import plistlib, sys
with open(sys.argv[1], 'rb') as f:
    types = plistlib.load(f)['CFBundleURLTypes']
if not any('ccswitch' in entry['CFBundleURLSchemes'] for entry in types):
    raise SystemExit('Missing ccswitch URL scheme')
PY
exe=$(get_plist :CFBundleExecutable "$plist")
lipo -verify_arch x86_64 arm64 "$app/Contents/MacOS/$exe"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
codesign -dv --verbose=4 "$app" 2>&1 | grep -F 'Signature=adhoc'

mkdir -p release-assets
prefix="release-assets/CR-Switch-v$version-macOS"
ditto -c -k --sequesterRsrc --keepParent "$app" "$prefix.zip"
stage=$(mktemp -d)
ditto "$app" "$stage/$name"
ln -s /Applications "$stage/Applications"
hdiutil create -fs HFS+ -format UDZO -volname CR-Switch -srcfolder "$stage" "$prefix.dmg"

# Exercise replacing the original on-disk bundle using the actual DMG on a disposable runner.
installed="/Applications/$name"
test ! -e "$installed"
python3 scripts/packages/verify.py seed
old_zip=$(python3 scripts/packages/verify.py download macOS.zip)
old_stage=$(mktemp -d)
ditto -x -k "$old_zip" "$old_stage"
sudo ditto "$old_stage/$name" "$installed"
old_id=$(get_plist :CFBundleIdentifier "$installed/Contents/Info.plist")
test "$old_id" = com.ccswitch.desktop
# Use the same System Events login item API as the desktop application's auto-launch setting.
osascript -e 'tell application "System Events" to make login item at end with properties {name:"CC Switch", path:"/Applications/CC Switch.app", hidden:false}'
login_path() { osascript -e 'tell application "System Events" to get the path of login item "CC Switch"'; }
test "$(login_path)" = "$installed"
volume=$(mktemp -d)
hdiutil attach "$prefix.dmg" -readonly -nobrowse -mountpoint "$volume"
trap 'hdiutil detach "$volume"' EXIT
test -L "$volume/Applications"
# Remove only the old bundle this script installed on the disposable runner.
sudo rm -rf "$installed"
sudo ditto "$volume/$name" "$installed"
test "$(get_plist :CFBundleIdentifier "$installed/Contents/Info.plist")" = "$old_id"
test "$(get_plist :CFBundleDisplayName "$installed/Contents/Info.plist")" = CR-Switch
test ! -e /Applications/CR-Switch.app
codesign --verify --strict "$installed"
lipo -verify_arch x86_64 arm64 "$installed/Contents/MacOS/$exe"
test "$(login_path)" = "$installed"
osascript -e 'tell application "System Events" to delete login item "CC Switch"'
zip_stage=$(mktemp -d)
ditto -x -k "$prefix.zip" "$zip_stage"
cmp "$installed/Contents/MacOS/$exe" "$zip_stage/$name/Contents/MacOS/$exe"
launch_services=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
"$launch_services" -f "$installed"
swift - "$installed" <<'SWIFT'
import AppKit
let url = URL(string: "ccswitch://v1/import")!
let expected = URL(fileURLWithPath: CommandLine.arguments[1]).resolvingSymlinksInPath()
let registered = NSWorkspace.shared.urlsForApplications(toOpen: url)
guard registered.map({ $0.resolvingSymlinksInPath().path }).contains(expected.path) else {
    fatalError("The installed app is not registered for ccswitch://")
}
SWIFT
python3 scripts/packages/verify.py verify
printf 'macOS · %s · Universal (arm64, x86_64), ad-hoc signature verified, no notarization performed. DMG replacement, ZIP, login item and deep-link registration passed.\n' "$version" >> "$GITHUB_STEP_SUMMARY"
