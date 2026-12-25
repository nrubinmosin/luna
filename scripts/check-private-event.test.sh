#!/bin/sh
# Tests for scripts/check-private-event.sh: events as GitHub sends them, cut to
# what is read, with names made up for it.
# Run: sh scripts/check-private-event.test.sh
# Needs git, and jq as the script does: without jq it is passed over on a
# person's machine, and fails in CI.

if ! command -v jq >/dev/null; then
    echo 'check-private-event: not tested, as there is no jq here' >&2
    [ -z "$CI" ] || exit 1
    exit 0
fi
here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
fail=0
forked=
CI=true
PRIVATE_NAMES=$(printf quillfern | base64)
GITHUB_EVENT_PATH=$tmp/event.json
export CI PRIVATE_NAMES GITHUB_EVENT_PATH
at=@

cd "$tmp" || exit 2
git init -q -b master repo && cd repo || exit 2
git config user.name test
git config user.email test@example.com
git config core.hooksPath /dev/null
git commit -q --allow-empty -m Base
base=$(git rev-parse HEAD)
git update-ref refs/remotes/origin/master HEAD
git commit -q --allow-empty -m 'Meet a friend'
clean=$(git rev-parse HEAD)
git commit -q --allow-empty -m 'Meet quillfern'
named=$(git rev-parse HEAD)

event() { # $1 = exit code, $2 = what is tried, $3 = text it must say, $4 = the event without its repository
    printf '{"repository":{"owner":{"login":"olive"}%s},"sender":{"login":"olive"},%s}\n' "$forked" "$4" >"$GITHUB_EVENT_PATH"
    out=$(sh "$here/check-private-event.sh" 2>&1)
    got=$?
    [ "$got" = "$1" ] || { printf 'FAIL: %s: expected exit %s, got %s\n%s\n' "$2" "$1" "$got" "$out" >&2; fail=1; }
    case $out in *"$3"*) ;; *) printf 'FAIL: %s: it does not say: %s\n%s\n' "$2" "$3" "$out" >&2; fail=1 ;; esac
    case $out in *uillfern* | *'list line'*) printf 'FAIL: %s: the log gives the name or its line\n%s\n' "$2" "$out" >&2; fail=1 ;; esac
}
owner='"user":{"login":"olive"}'
stranger='"user":{"login":"sam"}'

event 1 "the owner's title" 'title:1: a private name' "\"issue\":{$owner,\"title\":\"For Quillfern\",\"body\":null}"
event 1 "the owner's body" 'body:3: a private name' "\"issue\":{$owner,\"title\":\"x\",\"body\":\"a\\r\\n\\r\\nquillfern\\r\\n\"}"
event 0 'a clean issue' '' "\"issue\":{$owner,\"title\":\"x\",\"body\":\"at /home/agent\\r\\nfine \$(false) \`false\`\\r\\n\"}"
event 0 "a stranger's issue, edited by the owner" 'not checked' "\"issue\":{$stranger,\"title\":\"Crash with quillfern\",\"body\":\"quillfern\"}"
event 0 "the owner's comment under a stranger's guess" '' "\"issue\":{$stranger,\"title\":\"Crash with quillfern\",\"body\":\"quillfern\"},\"comment\":{$owner,\"body\":\"Thanks\"}"
event 1 "the owner's comment" 'body:1: a private name' "\"issue\":{$stranger,\"title\":\"x\",\"body\":\"x\"},\"comment\":{$owner,\"body\":\"quillfern\"}"
event 0 "a stranger's comment on the owner's issue" 'not checked' "\"issue\":{$owner,\"title\":\"x\",\"body\":\"x\"},\"comment\":{$stranger,\"body\":\"quillfern\"}"
event 1 "the owner's review" 'body:1: a private name' "\"pull_request\":{$stranger,\"title\":\"quillfern\"},\"review\":{$owner,\"body\":\"quillfern\"}"
event 0 "a stranger's discussion" 'not checked' "\"discussion\":{$stranger,\"title\":\"quillfern\",\"body\":\"x\"}"
release() { # $1 = its author, $2 = tag, $3 = body
    printf '"release":{"author":{"login":"%s"},"name":"x","tag_name":"%s","body":"%s","url":"https://api.github.com/repos/olive/r/releases/7","html_url":"https://github.com/olive/r/releases/tag/%s"}' "$1" "$2" "$3" "$2"
}
event 1 "the owner's release" 'body:1: a private name' "$(release olive v1 quillfern)"
event 1 'a release drafted by the bot' 'body:1: a private name' "$(release 'github-actions[bot]' v1 quillfern)"
event 1 "a release's tag, and what to run" 'gh api repos/olive/r/releases/7 --jq' "$(release 'github-actions[bot]' quillfern x)"
event 1 "a release's place" "Where it is: the repository's releases" "$(release 'github-actions[bot]' quillfern x)"
event 0 'a clean release' '' "$(release 'github-actions[bot]' v1 x)"
# Where the post is, and how the owner sees the name.
comment="\"issue\":{$owner,\"title\":\"x\"},\"comment\":{$owner,\"body\":\"quillfern\",\"html_url\":\"https://github.com/olive/r/issues/5#issuecomment-9\",\"url\":\"https://api.github.com/repos/olive/r/issues/comments/9\"}"
event 1 "a comment's address" 'Where it is: https://github.com/olive/r/issues/5#issuecomment-9' "$comment"
event 1 "a comment's command" "gh api repos/olive/r/issues/comments/9 --jq '.title, .name, .tag_name, .body' | sh scripts/check-private.sh --text -" "$comment"
event 1 "a review's command" 'gh api repos/olive/r/pulls/5/reviews/9 --jq' "\"pull_request\":{$owner},\"review\":{$owner,\"id\":9,\"body\":\"quillfern\",\"pull_request_url\":\"https://api.github.com/repos/olive/r/pulls/5\"}"
event 1 "a discussion's command" '--text FILE' "\"discussion\":{$owner,\"title\":\"quillfern\",\"body\":\"x\"}"
event 0 'a deleted account' 'not checked' '"issue":{"user":null,"title":"quillfern","body":"x"}'
event 2 'an event of another kind' 'cannot be read' '"x":1'

pull() { # $1 = who, $2 = title, $3 = branch, $4 = head, $5 = the repository it comes from
    printf '"pull_request":{%s,"title":"%s","body":null,"head":{"ref":"%s","sha":"%s","repo":{"full_name":"%s"}},"base":{"sha":"%s","repo":{"full_name":"olive/r"}}}' "$1" "$2" "$3" "$4" "${5:-olive/r}" "$base"
}
event 0 'a clean pull request' '' "$(pull "$owner" x slice/x "$clean")"
event 1 "a pull request's title" 'title:1: a private name' "$(pull "$owner" quillfern slice/x "$clean")"
event 1 "a pull request's branch" 'branch or tag name 1: a private name' "$(pull "$owner" x slice/quillfern "$clean")"
event 1 "a pull request's commits" 'message line 1: a private name' "$(pull "$owner" x slice/x "$named")"
event 1 "a pull request's range" "--range $base..$named ^origin/master" "$(pull "$owner" x slice/x "$named")"
event 0 "a stranger's pull request" 'only the general patterns' "$(pull "$stranger" quillfern quillfern "$named")"
event 1 "an address in a stranger's pull request" 'an email address' "$(pull "$stranger" "jane${at}corp.io" x "$clean")"
# Without the secret the owner's text fails, and a fork goes by the patterns.
for none in '' missing; do
    PRIVATE_NAMES=
    [ -z "$none" ] || unset PRIVATE_NAMES
    event 2 "the owner's pull request without the secret" 'needs it' "$(pull "$owner" x slice/x "$clean")"
    event 2 "the owner's issue without the secret" 'needs it' "\"issue\":{$owner,\"title\":\"x\",\"body\":\"x\"}"
    event 2 'a release without the secret' 'needs it' "$(release 'github-actions[bot]' v1 x)"
    event 0 "a stranger's issue without the secret" 'not checked' "\"issue\":{$stranger,\"title\":\"x\",\"body\":\"x\"}"
    event 0 "a stranger's pull request without the secret" 'no list of private names' "$(pull "$stranger" x x "$clean" sam/r)"
    event 0 'a pull request from a fork' 'no list of private names' "$(pull "$owner" x x "$clean" sam/r)"
    for kind in review comment; do
        said="\"$kind\":{$owner,\"id\":9,\"body\":\"x\"}"
        event 0 "the owner's $kind on a fork's pull request" 'no list of private names' "$(pull "$stranger" x x "$clean" sam/r),$said"
        event 2 "the owner's $kind without the secret" 'needs it' "$(pull "$owner" x x "$clean"),$said"
    done
    event 2 "the owner's comment in the conversation" 'needs it' "\"issue\":{$stranger,\"title\":\"x\",\"pull_request\":{}},\"comment\":{$owner,\"body\":\"x\"}"
    forked=,\"fork\":true
    event 0 "a fork's own pull request" 'no list of private names' "$(pull "$owner" x x "$clean")"
    forked=
done

[ "$fail" -eq 0 ] && echo 'check-private-event: all cases passed'
exit "$fail"
