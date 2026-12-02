#!/usr/bin/env bash
# Run inside a private X11 display and session bus. Only the supplied package is exercised.
set -euo pipefail
binary=${1:-/usr/bin/cr-switch}
profile=$(mktemp -d)
log="$profile/desktop.log"

test_env=(env -u TAURI_WEBVIEW_AUTOMATION HOME="$profile" CC_SWITCH_TEST_HOME="$profile"
    XDG_CONFIG_HOME="$profile/config" XDG_DATA_HOME="$profile/data" XDG_CACHE_HOME="$profile/cache"
    GDK_BACKEND=x11 LIBGL_ALWAYS_SOFTWARE=1 WEBKIT_DISABLE_DMABUF_RENDERER=1)
"${test_env[@]}" "$binary" >"$log" 2>&1 &
primary=$!
cleanup() {
    if (( $? )); then tail -30 "$log" >&2; fi
    kill "$primary" 2>/dev/null || true
    wait "$primary" 2>/dev/null || true
    rm -rf "$profile"
}
trap cleanup EXIT

wait_for_log() {
    local pattern=$1 count=$2 until=$((SECONDS + 25)) seen
    while (( SECONDS < until )); do
        kill -0 "$primary"
        seen=$(grep -Fc "$pattern" "$log" || true)
        if (( seen >= count )); then return 0; fi
        sleep 0.1
    done
    echo "Timed out waiting for $count occurrences of $pattern" >&2
    return 1
}

wait_for_log '(reason: startup, maximized=' 1
uri='crswitch://v1/import?resource=provider&app=claude&name=LinuxPackageProbe&endpoint=https%3A%2F%2Ffixture.invalid&apiKey=ci-placeholder'
for round in {1..16}; do
    timeout 12 "${test_env[@]}" "$binary" "$uri" >"$profile/secondary.log" 2>&1
    wait_for_log 'Successfully parsed deep link: resource=provider' "$round"
    wait_for_log '(reason: single-instance, maximized=' "$round"
done
printf 'The installed application handled 16 consecutive deep links and reactivated its primary window.\n'
