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

desktop=/usr/share/applications/cr-switch.desktop
test_uri='crswitch://v1/import?source=package-test'
launcher=$(mktemp -d)
cat > "$launcher/cr-switch" <<'SH'
#!/bin/sh
printf '%s\n' "$@" > "$CR_URI_CAPTURE"
SH
chmod +x "$launcher/cr-switch"
verify_desktop() {
    local desktop_file=$1 capture
    grep -Fx 'Name=CR-Switch' "$desktop_file"
    grep -Fx 'StartupWMClass=cr-switch' "$desktop_file"
    grep -Fx 'Icon=cr-switch' "$desktop_file"
    grep -F 'x-scheme-handler/crswitch' "$desktop_file"
    capture=$(mktemp)
    PATH="$launcher:$PATH" CR_URI_CAPTURE="$capture" gio launch "$desktop_file" "$test_uri"
    for _ in {1..50}; do
        [[ ! -s "$capture" ]] || break
        sleep 0.1
    done
    test "$(cat "$capture")" = "$test_uri"
}
verify_resources() {
    local resources=$1
    cmp LICENSE "$resources/LICENSE"
    cmp THIRD_PARTY_NOTICES.md "$resources/THIRD_PARTY_NOTICES.md"
    test ! -e "$resources/gateway"
    test -x "$resources/cr-code/cr-code"
    cmp src-tauri/target/cr-code-bundle/source.json "$resources/cr-code/source.json"
    cmp src-tauri/target/cr-code-bundle/LICENSE "$resources/cr-code/LICENSE"
    cmp src-tauri/target/cr-code-bundle/NOTICE.md "$resources/cr-code/NOTICE.md"
    python3 scripts/packages/prepare_cursor_byok.py --check-installed "$resources/cursor-byok"
}
python3 scripts/packages/verify.py seed
test "$(dpkg-deb -f "$prefix.deb" Package)" = cr-switch
test "$(rpm -qp --qf '%{NAME}' "$prefix.rpm")" = cr-switch
for baseline in 4.0.45 r1; do
    printf 'Checking Linux upgrade from %s\n' "$baseline"
    old_deb=$(python3 scripts/packages/verify.py download "Linux-$PACKAGE_ARCH.deb" "$baseline")
    old_version=$(dpkg-deb -f "$old_deb" Version)
    test "$(dpkg-deb -f "$old_deb" Package)" = cc-switch
    test "$(dpkg-deb -f "$prefix.deb" Architecture)" = "$(dpkg-deb -f "$old_deb" Architecture)"
    dpkg --compare-versions "$(dpkg-deb -f "$prefix.deb" Version)" gt "$old_version"
    sudo apt-get install -y "$old_deb"
    test "$(dpkg-query -W -f='${Version}' cc-switch)" = "$old_version"
    sudo apt-get install -y "$PWD/$prefix.deb"
    test "$(dpkg-query -W -f='${Version}' cr-switch)" = "$version"
    test -x /usr/bin/cr-switch
    verify_resources /usr/lib/cr-switch
    verify_desktop "$desktop"
    gio mime x-scheme-handler/crswitch | grep -F 'cr-switch.desktop'
    python3 scripts/packages/verify.py verify
    xvfb-run -a dbus-run-session -- bash scripts/packages/check-linux-deeplink.sh /usr/bin/cr-switch
    test -x /usr/bin/cc-switch
    if [[ "$baseline" == r1 ]]; then
        xvfb-run -a dbus-run-session -- node scripts/packages/check-database-startup.mjs /usr/bin/cr-switch /usr/bin/cc-switch
    fi
    sudo apt-get remove -y cr-switch
    test -x /usr/bin/cc-switch
    sudo apt-get remove -y cc-switch

    # Verify upgrade and file replacement in a private RPM database on the Debian host.
    old_rpm=$(python3 scripts/packages/verify.py download "Linux-$PACKAGE_ARCH.rpm" "$baseline")
    test "$(rpm -qp --qf '%{ARCH}' "$prefix.rpm")" = "$(rpm -qp --qf '%{ARCH}' "$old_rpm")"
    rpm_root=$(mktemp -d)
    sudo rpm --root "$rpm_root" --initdb
    sudo rpm --root "$rpm_root" -i --nodeps --noscripts --notriggers "$old_rpm"
    sudo rpm --root "$rpm_root" -i --nodeps --noscripts --notriggers "$PWD/$prefix.rpm"
    test "$(sudo rpm --root "$rpm_root" -q --qf '%{VERSION}' cr-switch)" = "$version"
    test -x "$rpm_root/usr/bin/cc-switch"
    verify_desktop "$rpm_root$desktop"
    verify_resources "$rpm_root/usr/lib/cr-switch"

    old_image=$(python3 scripts/packages/verify.py download "Linux-$PACKAGE_ARCH.AppImage" "$baseline")
    appimage_dir=$(mktemp -d)
    portable="$appimage_dir/cr-switch.AppImage"
    install -m 755 "$old_image" "$appimage_dir/cc-switch.AppImage"
    install -m 755 "$prefix.AppImage" "$portable"
    cmp "$old_image" "$appimage_dir/cc-switch.AppImage"
    cmp "$portable" "$prefix.AppImage"
    (cd "$appimage_dir" && "$portable" --appimage-extract > /dev/null)
    app_root="$appimage_dir/squashfs-root"
    test -x "$app_root/usr/bin/cr-switch"
    verify_resources "$app_root/usr/lib/cr-switch"
    verify_desktop "$app_root/cr-switch.desktop"
    python3 scripts/packages/verify.py verify
done
printf 'Linux %s · %s · deb, RPM and AppImage coexistence with CC Switch 4.0.45 and CR-Switch r1, deep links and data digests passed.\n' "$PACKAGE_ARCH" "$version" >> "$GITHUB_STEP_SUMMARY"
