#!/bin/sh
# The two build flavors must differ on every fake selector and entry point.
positive=$1
release=$2
if [ ! -f "$release" ] || [ ! -r "$release" ]; then
    echo "Missing or unreadable release executable: $release" >&2
    exit 1
fi
for marker in fake-cli-check fake-cli-provision luna-test-fake-cli.json luna-test-fake-root LUNA_FAKE_CLI; do
    if ! LC_ALL=C grep -aqF "$marker" "$positive"; then
        echo "Cannot confirm marker $marker in test executable: $positive" >&2
        exit 1
    fi
    status=0
    LC_ALL=C grep -aqF "$marker" "$release" || status=$?
    case "$status" in
        0) echo "Non-test executable contains $marker" >&2; exit 1 ;;
        1) ;; # No match.
        *) echo "Cannot search release executable for $marker (grep exit $status)" >&2; exit 1 ;;
    esac
done
