#!/bin/sh
set -eu
scan=$(dirname "$0")/fake-cli-exclusion.sh
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
test_exe=$stage/test
release_exe=$stage/release
printf '%s\n' fake-cli-check fake-cli-provision luna-test-fake-cli.json luna-test-fake-root LUNA_FAKE_CLI > "$test_exe"
printf 'release\n' > "$release_exe"
sh "$scan" "$test_exe" "$release_exe"
printf 'fake-cli-provision\n' > "$stage/leak"
if output=$(sh "$scan" "$test_exe" "$stage/leak" 2>&1); then
    echo 'Exclusion check accepted a leaked provisioning command' >&2
    exit 1
fi
case "$output" in *'Non-test executable contains fake-cli-provision'*) ;; *) exit 1 ;; esac
if output=$(sh "$scan" "$test_exe" "$stage/missing" 2>&1); then
    echo 'Exclusion check accepted a missing release executable' >&2
    exit 1
fi
case "$output" in *'Missing or unreadable release executable'*) ;; *) exit 1 ;; esac
if output=$(
    grep() {
        for last do :; done
        [ "$last" != "$release_exe" ] || return 2
        command grep "$@"
    }
    set -- "$test_exe" "$release_exe"
    . "$scan" 2>&1
); then
    echo 'Exclusion check accepted a grep error on the release artifact' >&2
    exit 1
fi
case "$output" in *'Cannot search release executable'*'grep exit 2'*) ;; *) exit 1 ;; esac
echo 'Fake CLI exclusion checks passed'
