#!/usr/bin/env bash
set -euo pipefail
test "${RUNNER_ENVIRONMENT:-}" = github-hosted
version=$(node -p "require('./package.json').version")
prefix="release-assets/CR-Switch-v$version-Linux-$PACKAGE_ARCH"
mkdir -p release-assets
shopt -s nullglob
bundle="src-tauri/target/release/bundle"
debs=("$bundle"/deb/*.deb)
rpms=("$bundle"/rpm/*.rpm)
images=("$bundle"/appimage/*.AppImage)
test "${#debs[@]}" = 1
test "${#rpms[@]}" = 1
test "${#images[@]}" = 1
cp "${debs[0]}" "$prefix.deb"
cp "${rpms[0]}" "$prefix.rpm"
install -m 755 "${images[0]}" "$prefix.AppImage"

python3 scripts/packages/verify.py seed
old_deb=$(python3 scripts/packages/verify.py download "Linux-$PACKAGE_ARCH.deb")
test "$(dpkg-deb -f "$old_deb" Package)" = cc-switch
test "$(dpkg-deb -f "$prefix.deb" Package)" = cc-switch
test "$(dpkg-deb -f "$prefix.deb" Architecture)" = "$(dpkg-deb -f "$old_deb" Architecture)"
dpkg --compare-versions "$(dpkg-deb -f "$prefix.deb" Version)" gt "$(dpkg-deb -f "$old_deb" Version)"
sudo apt-get install -y "$old_deb"
sudo apt-get install -y "$PWD/$prefix.deb"
test "$(dpkg-query -W -f='${Version}' cc-switch)" = "$version"
test -x /usr/bin/cc-switch
desktop=/usr/share/applications/cc-switch.desktop
grep -Fx 'Name=CR-Switch' "$desktop"
grep -Fx 'StartupWMClass=cc-switch' "$desktop"
grep -Fx 'Icon=cc-switch' "$desktop"
grep -F 'x-scheme-handler/ccswitch' "$desktop"
gio mime x-scheme-handler/ccswitch | grep -F 'cc-switch.desktop'
python3 scripts/packages/verify.py verify

# Exercise RPM version ordering and file replacement in a private RPM database.
# Runtime dependencies live in the Debian host, so this packaging check omits RPM scripts.
old_rpm=$(python3 scripts/packages/verify.py download "Linux-$PACKAGE_ARCH.rpm")
test "$(rpm -qp --qf '%{NAME}' "$prefix.rpm")" = cc-switch
test "$(rpm -qp --qf '%{ARCH}' "$prefix.rpm")" = "$(rpm -qp --qf '%{ARCH}' "$old_rpm")"
rpm_root=$(mktemp -d)
sudo rpm --root "$rpm_root" --initdb
sudo rpm --root "$rpm_root" -i --nodeps --noscripts --notriggers "$old_rpm"
sudo rpm --root "$rpm_root" -U --nodeps --noscripts --notriggers "$PWD/$prefix.rpm"
test "$(sudo rpm --root "$rpm_root" -q --qf '%{VERSION}' cc-switch)" = "$version"
grep -Fx 'Name=CR-Switch' "$rpm_root$desktop"

# Portable users replace the AppImage at its existing path.
old_image=$(python3 scripts/packages/verify.py download "Linux-$PACKAGE_ARCH.AppImage")
portable="$RUNNER_TEMP/cc-switch.AppImage"
install -m 755 "$old_image" "$portable"
install -m 755 "$prefix.AppImage" "$portable"
cmp "$portable" "$prefix.AppImage"
mkdir "$RUNNER_TEMP/appimage-check"
(cd "$RUNNER_TEMP/appimage-check" && "$portable" --appimage-extract > /dev/null)
app_root="$RUNNER_TEMP/appimage-check/squashfs-root"
test -x "$app_root/usr/bin/cc-switch"
python3 scripts/packages/verify.py verify
printf 'Linux %s · %s · deb upgrade, RPM payload upgrade, AppImage replacement, and data digest passed.\n' "$PACKAGE_ARCH" "$version" >> "$GITHUB_STEP_SUMMARY"
