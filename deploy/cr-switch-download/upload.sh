#!/usr/bin/env bash
# Transfer only public, signed assets to the forced-command KR account.
set -euo pipefail
kind=$1
source_dir=$2
case "$kind" in app|catalog) ;; *) exit 2 ;; esac
[[ -d "$source_dir" && ! -L "$source_dir" ]]
[[ "$CR_SWITCH_KR_SSH_TARGET" =~ ^[a-zA-Z_][a-zA-Z0-9_-]*@[a-zA-Z0-9][a-zA-Z0-9.-]*$ ]]
port=${CR_SWITCH_KR_SSH_PORT:-22}
[[ "$port" =~ ^[0-9]{1,5}$ ]] && (( 10#$port > 0 && 10#$port <= 65535 )) || exit 2

umask 077
transfer_dir=$(mktemp -d)
trap 'rm -rf -- "$transfer_dir"' EXIT
printf '%s\n' "$CR_SWITCH_KR_SSH_KEY" > "$transfer_dir/identity"
printf '%s\n' "$CR_SWITCH_KR_KNOWN_HOSTS" > "$transfer_dir/known_hosts"
unset CR_SWITCH_KR_SSH_KEY CR_SWITCH_KR_KNOWN_HOSTS

files=()
shopt -s nullglob dotglob
for path in "$source_dir"/*; do
    [[ -f "$path" && ! -L "$path" ]] || exit 2
    files+=("${path##*/}")
done
(( ${#files[@]} )) || exit 2

tar --format=ustar -C "$source_dir" -cf - -- "${files[@]}" |
    ssh -F /dev/null -T -p "$port" -i "$transfer_dir/identity" \
        -o BatchMode=yes -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes \
        -o GlobalKnownHostsFile=/dev/null -o "UserKnownHostsFile=$transfer_dir/known_hosts" \
        -o ConnectTimeout=15 -o ServerAliveInterval=30 -o ServerAliveCountMax=3 \
        "$CR_SWITCH_KR_SSH_TARGET" "receive $kind"
