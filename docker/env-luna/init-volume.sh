#!/bin/sh
set -eu
umask 077

# Only the previously inspected volume is writable here. The top directory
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
    test ! -L "$name" && test -d "$name" && test "$(/usr/bin/stat -c '%u:%g:%a' -- "$name")" = 1000:1000:700
}

make_private work
make_private home
make_private luna
cd luna
test "$(pwd -P)" = /luna-seed/luna
make_private accounts
make_private library
/usr/bin/sync -f .
