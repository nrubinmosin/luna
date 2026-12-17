#!/bin/sh
set -eu
umask 077

# Mount projects separately during initialization. Prepare the mountpoint
# in the data volume without walking into the projects volume as root.
cd /luna-seed
test "$(pwd -P)" = /luna-seed

claim_mount() {
    dir=$1
    test -d "$dir" && test ! -L "$dir" || exit 1
    case "$(/usr/bin/stat -c '%u:%g:%a' -- "$dir")" in
        0:0:755|0:0:"$2")
            /usr/bin/chmod "$2" -- "$dir"
            /usr/bin/chown 1000:1000 -- "$dir"
            ;;
        1000:1000:"$2") ;;
        *) exit 1 ;;
    esac
}

claim_mount /luna-seed 700
claim_mount /luna-work 770

make_private() {
    name=$1
    # Publish a fully prepared directory, without replacing anything. A
    # crash between chmod/chown and rename cannot strand a partial path.
    if ! test -e "$name" && ! test -L "$name"; then
        temp=$(/usr/bin/mktemp -d -- .luna-init.XXXXXXXX)
        trap '/usr/bin/rmdir -- "$temp" 2>/dev/null || :' EXIT
        /usr/bin/chown 1000:1000 "$temp"
        /usr/bin/mv -T --no-clobber -- "$temp" "$name" || /usr/bin/rmdir -- "$temp"
        trap - EXIT
    fi
    test ! -L "$name" && test -d "$name" || exit 1
    test "$(/usr/bin/stat -c '%u:%g:%a' -- "$name")" = 1000:1000:700
}

make_private projects
make_private library
make_private .luna
cd .luna
test "$(pwd -P)" = /luna-seed/.luna
make_private accounts
make_private library
/usr/bin/sync -f /luna-work
/usr/bin/sync -f .
