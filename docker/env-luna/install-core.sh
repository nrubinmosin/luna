#!/bin/sh
set -eu
umask 077

# Called by the host only before a provisioned container is handed to the
# window. The volume is guest-owned. Never return an archive or a host path.
dir=${HOME%/home}/luna
test -d "$dir" && test ! -L "$dir" && test -O "$dir" || exit 1
cd "$dir"
case "$1" in
    *[!0-9a-f]*) exit 1 ;;
esac
test "${#1}" = 64
case "${2-}" in
    "") dest=luna ;;
    --named) dest=luna-"$1" ;;
    *) exit 1 ;;
esac
test ! -L "$dest"
if test -e "$dest"; then
    # A previous copy may have committed just before the host was interrupted.
    test -f "$dest" && test -x "$dest" || exit 1
    actual=$(/usr/bin/sha256sum)
    test "${actual%% *}" = "$1"
    printf '%s  %s\n' "$1" "$dest" | /usr/bin/sha256sum --status -c
    exit
fi
stage=$(/usr/bin/mktemp -- .core.XXXXXXXX)
trap '/usr/bin/rm -f -- "$stage"' EXIT
trap 'exit 1' HUP INT TERM
/usr/bin/cat > "$stage"
printf '%s  %s\n' "$1" "$stage" | /usr/bin/sha256sum --status -c
/usr/bin/chmod 0700 -- "$stage"
/usr/bin/sync -- "$stage"
# Never replace a different executable, including one created during staging.
/usr/bin/mv -T --no-clobber -- "$stage" "$dest"
test ! -e "$stage"
/usr/bin/sync -- .
