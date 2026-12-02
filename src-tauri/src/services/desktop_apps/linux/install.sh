# Run as a fixed /bin/sh -c program via the system graphical polkit agent.
set -eu
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export PATH LC_ALL=C DEBIAN_FRONTEND=noninteractive
unset APT_CONFIG
source_fd=$1
digest=$2
name=$3
arch=$4
version=$5
previous=$6
shift 6

# The caller holds the open inode until pkexec returns. Only root can replace the
# file apt-get receives. _apt may read it during dependency acquisition.
stage=$(mktemp -d /var/tmp/cr-switch-desktop.XXXXXXXXXX)
trap 'rm -rf -- "$stage"' EXIT
chmod 0755 "$stage"
cp -- "$source_fd" "$stage/desktop.deb"
chmod 0644 "$stage/desktop.deb"
actual=$(sha256sum -- "$stage/desktop.deb")
if [ "${actual%% *}" != "$digest" ]; then
    echo 'DEB SHA256 changed while awaiting system authorization' >&2
    exit 1
fi

check_installation() {
    state=$(dpkg-query -W -f='${db:Status-Status} ${Version}' "$name:$arch" 2>/dev/null) || state=''
    case "$state" in
        "installed $version") exit 0 ;;
        "installed $previous") [ -n "$previous" ] && return 0 ;;
        ''|'config-files '*|'not-installed '*) [ -z "$previous" ] && return 0 ;;
    esac
    echo 'The installed package changed while awaiting authorization. Check for updates again.' >&2
    exit 1
}

check_installation
# Use a private archive cache: Jammy's APT can reuse a same-size global file
# instead of the local DEB when the release version did not change.
mkdir -p "$stage/archives/partial" "$stage/methods"
ln -s /usr/lib/apt/methods/file "$stage/methods/file"
ln -s /usr/lib/apt/methods/copy "$stage/methods/copy"
apt_job() {
    apt-get -o Dir::Cache::archives="$stage/archives" -o Acquire::ForceHash=SHA256 \
        -o APT::Get::AllowUnauthenticated=false --assume-yes --no-remove "$@"
}
apt_job --download-only --print-uris install "$stage/desktop.deb" > "$stage/uris"
# Only seed dependencies that the current configured repositories identify by
# SHA256. Package archive names are simple filenames supplied by apt itself.
system_cache=$(apt-config shell Cache Dir::Cache::archives/d | sed -n "s/^Cache='\(.*\)'$/\1/p")
escaped_path=$(printf '%s' "$stage/desktop.deb" | sed 's/%/%25/g; s/ /%20/g')
found_main=0
while read -r uri archive bytes hash rest; do
    case "$uri" in \'*) ;; *) continue ;; esac
    case "$archive" in
        "$name"_*)
            if [ "$uri" != "'file:$escaped_path'" ]; then
                echo 'APT selected the application from a different source.' >&2
                exit 1
            fi
            found_main=1
            continue ;;
        *.deb) ;;
        *) echo 'Unexpected APT dependency filename.' >&2; exit 1 ;;
    esac
    case "$archive" in */*|.*) echo 'Invalid APT archive filename.' >&2; exit 1 ;; esac
    case "$hash" in SHA256:*) expected=${hash#SHA256:} ;; *) echo "Missing APT SHA256 for $archive" >&2; exit 1 ;; esac
    if [ "${#expected}" -ne 64 ]; then echo "Invalid APT SHA256 for $archive" >&2; exit 1; fi
    case "$expected" in *[!0-9a-fA-F]*) echo "Invalid APT SHA256 for $archive" >&2; exit 1 ;; esac
    cached="$system_cache/$archive"
    if [ -n "$system_cache" ] && [ -f "$cached" ]; then
        copy="$stage/archives/$archive"
        # A concurrently cleared system cache simply leaves the dependency for APT to fetch.
        if cp --reflink=auto -- "$cached" "$copy"; then
            actual=$(sha256sum -- "$copy")
            if [ "${actual%% *}" = "$expected" ]; then continue; fi
        fi
        rm -f -- "$copy"
    fi
done < "$stage/uris"
if [ "$found_main" -ne 1 ]; then
    echo 'APT did not select the verified local desktop package.' >&2
    exit 1
fi
apt_job --download-only install "$stage/desktop.deb"
check_installation
if [ "$#" -gt 0 ]; then
    for entry in /proc/[0-9]*/exe; do
        actual=$(readlink -- "$entry") || continue
        for desktop in "$@"; do
            if [ "${actual% (deleted)}" = "$desktop" ]; then
                echo 'The desktop application reopened. Save your work and exit the app.' >&2
                exit 75
            fi
        done
    done
fi
# --no-download on apt 2.4 leaves the volatile DEB as a relative pathname.
# Restrict acquisition to local file/copy methods instead. An uncached remote
# dependency cannot be downloaded while the actual system change is in progress.
apt_job -o Dir::Bin::Methods="$stage/methods" -o Dpkg::Options::=--force-confold install "$stage/desktop.deb"
