#!/bin/sh
set -eu
umask 077

# Only the previously inspected destination volumes are writable here. The top directory
# is created by the local driver as root; fix it before adding any paths.
cd /luna-seed
test "$(pwd -P)" = /luna-seed
case "$(/usr/bin/stat -c '%u:%g:%a' .)" in
    0:0:755|0:0:700)
        /usr/bin/chmod 0700 .
        /usr/bin/chown 1000:1000 .
        ;;
    1000:1000:700) ;;
    *) exit 1 ;;
esac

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
    # Recreate temporarily takes ownership to set the tree root mtime.
    if test "${LUNA_RECREATE_SOURCE:-}" = 1 && { test "$name" = home || test "$name" = accounts; } &&
        test "$(/usr/bin/stat -c '%u:%g:%a' -- "$name")" = 0:0:700; then
        /usr/bin/chown 1000:1000 "$name"
    fi
    test "$(/usr/bin/stat -c '%u:%g:%a' -- "$name")" = 1000:1000:700
}

make_private work
make_private home
make_private luna
cd luna
test "$(pwd -P)" = /luna-seed/luna
make_private accounts
make_private library
if test "${LUNA_RECREATE_SOURCE:-}" = 1; then
    test -d /luna-work && test -d /luna-old || exit 1
fi
if test -d /luna-work; then
    # Until the seed receipt is complete, these two volumes are private
    # to this initializer. Restart interrupted copies from empty trees.
    if test "${LUNA_RECREATE_SOURCE:-}" = 1; then
        /usr/bin/python3 -I -B /usr/local/bin/recreate.py copy
    fi
    chown 0:0 /luna-work
    chmod 0770 /luna-work
    chown 1000:1000 /luna-work
    sync -f /luna-work
fi
/usr/bin/sync -f .
