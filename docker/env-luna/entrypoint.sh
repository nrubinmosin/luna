#!/bin/sh
set -eu
umask 077

# The driver initializes the volume before starting this container.
# Do not repair ownership here, or follow a replaced directory.
for dir in "$PWD" "$HOME" "${HOME%/home}/luna" "${HOME%/home}/luna/accounts" "${HOME%/home}/luna/library"; do
    test -d "$dir" && test ! -L "$dir" && test -O "$dir" && test -w "$dir" || exit 1
done
exec /usr/bin/sleep infinity
