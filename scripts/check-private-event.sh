#!/bin/sh
# Looks for something private in the text a GitHub event brings, for posts.yml
# and pr.yml: a title, a body, and for a pull request the name of its branch and
# its commits. Run in the clone, on a runner; reads $GITHUB_EVENT_PATH.
#
# The list of private names is applied only to what the repository's owner wrote.
# A run anyone can watch would else answer a stranger's guess at the list: they
# would put it in a title, and see the run turn red. So a post by someone else is
# passed over, whoever set the event off, and a pull request by someone else gets
# the general patterns alone. A release is the owner's whoever its author is:
# release.yml drafts it as GitHub's bot, and nobody else can make one.
#
# What the owner wrote needs the list: without the secret the check fails. Only
# a fork, which GitHub gives no secrets, goes by the general patterns.
#
# Nothing of the text is printed, and it is in no variable of a step, which a
# log shows.
#
# After a find it says where the post is and what to run to see the name.
#
# Exits as check-private.sh does. Needs jq, which GitHub's runners have.

LC_ALL=C
export LC_ALL
trap '' PIPE

die() {
    echo "check-private-event: $1" >&2
    exit 2
}

command -v jq >/dev/null || die 'jq is needed'
[ -r "$GITHUB_EVENT_PATH" ] || die 'no event to read'
check=$(cd "$(dirname "$0")" && pwd)/check-private.sh
work=$(mktemp -d) || die 'no temporary folder'
trap 'rm -rf "$work"' EXIT

# The innermost thing is the one written: a comment comes with its issue.
# "api" is where gh reads it again.
written='
    def rest: .url // "" | sub("^https?://[^/]+/"; "");
    if .comment then .comment | {by: .user.login, body, url: .html_url, api: rest}
    elif .review then .review | {by: .user.login, body, url: .html_url, api: ((.pull_request_url // "" | sub("^https?://[^/]+/"; "")) + "/reviews/\(.id)")}
    elif .pull_request then .pull_request | {by: .user.login, title, body, branch: .head.ref, base: .base.sha, head: .head.sha, url: .html_url, api: rest}
    elif .issue then .issue | {by: .user.login, title, body, url: .html_url, api: rest}
    elif .discussion then .discussion | {by: .user.login, title, body, url: .html_url}
    elif .release then .release | {by: "", release: true, title: .name, body, tag: .tag_name, api: rest}
    else error("unknown event") end'
# A review and its comments come with their pull request: one from a fork gives
# their runs no secrets either.
jq "($written) + {owner: .repository.owner.login, forked: .repository.fork,
    fork: (.pull_request.head.repo.full_name != .pull_request.base.repo.full_name)}" "$GITHUB_EVENT_PATH" >"$work/written" 2>/dev/null || die 'the event cannot be read'
field() { jq -r --arg name "$1" '.[$name] // empty' "$work/written" || die 'the event cannot be read'; }

head=$(field head) || exit 2
need=--need-list
if jq -e '.fork or .forked' "$work/written" >/dev/null; then need=; fi
if ! jq -e '.release or (.by != null and .by == .owner)' "$work/written" >/dev/null; then
    if [ -z "$head" ]; then
        echo "Written by someone else than the repository's owner, so not checked."
        exit 0
    fi
    echo "Opened by someone else than the repository's owner, so only the general patterns are looked for."
    unset PRIVATE_NAMES PRIVATE_NAMES_FILE
    need=
fi

# Runs the check, and keeps the worst it said.
failed=0
run() {
    sh "$check" $need "$@"
    code=$?
    [ "$code" -le "$failed" ] || failed=$code
}
for name in title body tag; do field "$name" >"$work/$name" || exit 2; done
cd "$work" || exit 2
run --text title body tag
cd "$OLDPWD" || exit 2
posted=$failed
if [ -n "$head" ]; then
    branch=$(field branch) || exit 2
    base=$(field base) || exit 2
    run --name "$branch" --range "$base..$head" ^origin/master
fi

# The log shows no name, so this is how the owner sees it. A release's address
# has its tag in it, which can be the find.
if [ "$failed" -eq 1 ]; then
    url=$(field url) || exit 2
    api=$(field api) || exit 2
    {
        echo
        echo "Where it is: ${url:-the repository's releases}"
        echo 'To see the name, in a clone with your list:'
        if [ "$posted" -ne 1 ]; then :
        elif [ -n "$api" ]; then
            echo "  gh api $api --jq '.title, .name, .tag_name, .body' | sh scripts/check-private.sh --text -"
        else
            echo "  open it, copy its text to a file, and run: sh scripts/check-private.sh --text FILE"
        fi
        [ -z "$head" ] || echo "  git fetch origin $head && sh scripts/check-private.sh --range $base..$head ^origin/master"
    } >&2
fi
exit "$failed"
