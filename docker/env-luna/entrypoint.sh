#!/bin/sh
set -eu
umask 077

# The driver initializes the volume before starting this container.
# Do not repair ownership here, or follow a replaced directory.
test "$HOME" = /home/agent && test "$PWD" = "$HOME/projects" || exit 1
for dir in "$PWD" "$HOME" "$HOME/library" "$HOME/.luna" "$HOME/.luna/accounts" "$HOME/.luna/library"; do
    test -d "$dir" && test ! -L "$dir" && test -O "$dir" && test -w "$dir" || exit 1
done
exec /usr/bin/sleep infinity
