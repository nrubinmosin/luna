#!/bin/sh
# Tests for gh-private.sh: hook input for commands it must refuse or let
# through, with names made up for it. No gh is run.
# Run: sh .agents/hooks/gh-private.test.sh

here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
PRIVATE_NAMES=$(printf 'quillfern\n\\bmarrow\n' | base64)
LUNA_HOOK_OS=Windows_NT
export PRIVATE_NAMES LUNA_HOOK_OS
unset CI GITHUB_ACTIONS
work=$tmp/work
mkdir -p "$work/quillfern" "$work/sub"
echo 'a plain note' >"$work/plain.md"
echo 'a Quillfern note' >"$work/named.md"
cp "$work/plain.md" "$work/quillfern/plain.md"
cp "$work/plain.md" "$work/sub/named.md"
# As an absolute path a PowerShell on Windows would be given.
full=$work/plain.md
! command -v cygpath >/dev/null || full=$(cygpath -m "$full")

# The cases run side by side, eight at a time, each with a file for what it says.
n=0
try() { # $1 = refuse (a find)|unread|pass, $2 = tool, $3 = what a CLI passes the hook, $4 = command
    n=$((n + 1))
    (
        command=$(printf '%s\n' "$4" | sed 's/\\/\\\\/g; s/"/\\"/g; s/	/\\t/g' | awk '{ printf "%s%s", sep, $0; sep = "\\n" }')
        out=$(printf '{"session_id":"x","cwd":"%s","tool_name":"%s","tool_input":{"command":"%s","description":"d"}}\n' "$work" "$2" "$command" |
            sh "$here/gh-private.sh" $3 2>&1)
        case $? in
            0) got=pass ;;
            2) case $out in *'cannot read'*--body-file*) got=unread ;; *check-private:*) got=refuse ;; *) got='an odd refusal' ;; esac ;;
            *) got='a failure' ;;
        esac
        [ "$got" = "$1" ] || printf 'FAIL (%s %s): expected %s, got %s: %s\n%s\n' "$2" "$3" "$1" "$got" "$4" "$out" >"$tmp/fail.$n"
    ) &
    [ $((n % 8)) -ne 0 ] || wait
}
sh_() { try "$1" Bash '' "$2"; }
ps_() { try "$1" PowerShell '' "$2"; }

# --- what does not post goes through, readable or not ---

sh_ pass 'cargo test quillfern'
sh_ pass 'git commit -m "gh issue create quillfern"'
sh_ pass 'grep -rn "gh issue create" quillfern | head'
sh_ pass 'gh issue view "$n" -R "$r"; gh pr list --search quillfern; gh run view 5 --log; gh --version'
sh_ pass 'gh api "repos/$o/quillfern"; gh api -X GET search/issues -f q="$q"'
sh_ pass "gh api graphql -f query='query(\$o: String!) { x }' -f o=\"\$o\""
sh_ pass 'v=$(cat missing.txt 2>/dev/null); gh issue list'
sh_ pass 'n=$(cat named.md | wc -l); gh pr view 5'
sh_ pass 'sudo apt install gh jq'
sh_ pass 'base64 <list | gh secret set PRIVATE_NAMES'
sh_ pass 'cat >new.md <<"EOF"
gh issue create -t quillfern -b "$x"
EOF'
sh_ pass 'cat <<X Bash
gh issue comment 5 -b quillfern
X'
sh_ pass 'command -v gh jq node; which gh jq; gh issue list'
sh_ pass 'gh api repos/o/r/contents/x | sh scripts/x.sh --text -; gh pr view 5 | bash'
sh_ pass 'bash scripts/gh-x.sh quillfern && sh .agents/hooks/gh.test.sh; gh issue list'
sh_ pass 'apt install bash gh jq'
sh_ pass 'eval "$(gh completion -s bash)"'
sh_ pass 'read -r a <<< "gh issue create quillfern"
gh issue list'
sh_ pass 'grep -c x <<<"it is" || gh pr create -t "Fine" -b "All fine"'
sh_ pass "gh api -H 'GraphQL-Features: x' --paginate graphql -f query='{ x }' -f o=\"\$o\""
ps_ pass "Get-ChildItem | Where-Object { \$_.Name -match 'gh issue create' }"
ps_ pass '$a = gh pr view $n --json body | ConvertFrom-Json; Get-Content missing.txt'

# --- a post in plain words, and in files that are there ---

sh_ pass 'gh issue create --title "Fine" --body "All fine" --label area:repo'
sh_ pass "((n<<=1)); gh pr create -t 'It is \"quoted\"' -b \"costs \\\$5, in \\\`code\\\`
and a second line\""
sh_ pass 'git push && gh pr create --title Fine --body-file plain.md 2>&1 | tail -3'
sh_ pass 'gh pr merge 5 --squash --body-file plain.md >/dev/null'
sh_ pass 'gh gist create quillfern/plain.md'
sh_ pass 'gh release create v1 plain.md -d --title "V 1" -F plain.md'
sh_ pass 'gh api repos/{owner}/{repo}/issues/5/sub_issues -F sub_issue_id=7'
sh_ refuse 'gh issue create --title "For QuillFern" --body x'
sh_ refuse 'gh issue create -t x --body=quillfern'
sh_ refuse 'gh "pr" create -t quillfern'
sh_ refuse 'gh -R o/r issue comment 5 -b "quillfern"'
sh_ refuse 'gh issue -R o/r comment 5 -b quillfern'
sh_ refuse 'gh pr --repo o/r create -t quillfern -b x'
sh_ refuse 'GH_TOKEN=x timeout 60 gh.exe pr edit 5 --title quillfern'
sh_ refuse 'true && (gh pr close 5 -c "quillfern")'
sh_ refuse 'url=$(gh issue create -t x -b "quillfern"); echo $url'
sh_ refuse 'cat <<EOF
$(gh issue create -t quillfern)
EOF'
sh_ refuse 'if true; then gh issue develop 5 --name quillfern; fi'
sh_ refuse 'gh label create quillfern'
sh_ refuse 'gh workflow run x.yml -f a=quillfern'
sh_ refuse 'gh discussion create -t x -b quillfern -c General'
sh_ refuse 'gh issue comment 5 -F named.md'
sh_ refuse 'gh pr create -t x -T named.md'
sh_ refuse 'gh release create v1 -F plain.md named.md'
sh_ refuse 'gh release upload v1 "named.md#A label"'
sh_ refuse 'gh gist create plain.md named.md'
sh_ refuse 'gh gist edit 5 -a named.md'
sh_ refuse 'gh api repos/o/r/issues -f title=x -f body=quillfern'
sh_ refuse 'gh api -X PATCH repos/o/r/issues/5 -F body=@named.md'
sh_ refuse 'gh api repos/o/r/issues --input named.md'
sh_ refuse 'gh api repos/o/r/issues -f query="{" -f title=quillfern'
sh_ refuse 'gh api repos/o/r/issues -f query="{" -q graphql -f title=quillfern'
# A value written on to its flag, where the expression asks for a word's start.
sh_ refuse 'gh issue create -tmarrow -b x'
sh_ refuse 'gh pr create -dtmarrow -b x'
sh_ refuse 'gh issue comment 5 -b=marrow'
# A here-string has no lines of its own.
sh_ refuse 'grep -q y <<< abc
gh label create quillfern'
sh_ refuse 'grep -q y <<<abc
gh -R o/r issue comment 5 -b quillfern'
sh_ refuse 'grep -q y <<< abc
gh api repos/o/r/issues -f title=quillfern'
sh_ refuse 'read a <<< "$x"
gh issue comment 5 -b quillfern

echo done'
sh_ refuse 'cat <<"$x"

it is
$x
gh issue comment 5 -b quillfern'
sh_ refuse "gh api graphql -f query='mutation { add(body: \"quillfern\") }'"

# --- a post that cannot be read whole ---

sh_ unread 'gh issue comment 5 -b "$text"'
sh_ unread 'gh issue comment 5 -b "$(cat plain.md)"'
sh_ unread 'gh issue comment 5 -b "`cat plain.md`"'
sh_ unread 'gh label create "$unknown"'
sh_ unread 'gh issue comment 5 -F -'
sh_ unread 'gh issue comment 5 -F - <<EOF
fine
EOF'
sh_ unread 'gh issue comment 5 -F missing.md'
sh_ unread 'gh issue comment 5 -F ~/plain.md'
sh_ unread 'gh release upload v1 *.md'
sh_ unread 'gh api repos/o/r/issues -f body="$text"'
sh_ unread 'gh api repos/o/r/issues $fields'
sh_ unread 'args=(issue create -t quillfern); gh "${args[@]}"'
sh_ unread 'gh $args'
sh_ unread 'gh issue "$verb" 5 -b x'
sh_ unread 'gh co-post quillfern'
sh_ unread 'gh gist create -d x <named.md'
sh_ unread 'gh pr create -e -t x'
sh_ unread 'gh issue create -t "x'
# Flags written together.
sh_ unread 'gh pr create -t x -dF named.md'
sh_ unread 'gh pr merge 5 -sF named.md'
sh_ unread 'gh pr merge 5 -Fnamed.md'
sh_ unread 'gh pr merge 5 -sb "$text"'
sh_ unread 'gh pr review 5 -rF - <<EOF
quillfern
EOF'
sh_ unread 'gh api -iF body=@named.md repos/o/r/issues'
# A file the line may write, or a folder it may leave.
sh_ unread 'echo quillfern >./plain.md; gh issue comment 5 -F plain.md'
sh_ unread 'echo quillfern >"$PWD/plain.md"; gh issue comment 5 -F plain.md'
sh_ unread 'cd sub && gh issue comment 5 -F ../plain.md'
sh_ unread '(cd sub && ls); gh issue comment 5 -F named.md'
sh_ unread 'pushd sub; popd; gh issue comment 5 -F plain.md'
sh_ unread 'sed -i s/a/b/ plain.md; gh issue comment 5 -F plain.md'
sh_ unread 'for i in 1 2; do gh issue comment 5 -F plain.md; echo quillfern >plain.md; done'
sh_ unread 'x=$(python write.py); gh issue comment 5 -F plain.md'
# Another program between the words and gh.
sh_ unread 'echo quillfern | xargs -I{} gh issue comment 5 -b {}'
sh_ unread 'echo quillfern | xargs gh issue comment 5 -b'
# Another shell given a gh, whatever its options and whatever the gh does.
for shell in 'bash -c' 'bash -e -c' 'bash -euo pipefail -c' 'bash -l -c' 'bash --norc -c' 'bash -x -c' 'bash -o pipefail -c' \
    'sh -c' 'dash -c' 'zsh -ic' '/bin/bash -lc' 'X=1 bash -c' 'sudo -u x bash -c' 'env bash -c' 'docker run x bash -lc' \
    'cmd /c' 'cmd /s /c' 'cmd //c' 'pwsh -NoLogo -Command' 'powershell.exe -Command' 'eval' 'command eval' 'bash <<<' \
    'if true; then bash -c'; do
    sh_ unread "$shell 'gh issue comment 5 -b quillfern'"
done
sh_ unread "bash -c 'gh issue list'"
sh_ unread "bash -c \$'gh issue comment 5 -b quillfern'"
sh_ unread 'cmd /c gh issue comment 5 -b quillfern'
sh_ unread 'bash <<EOF
gh issue comment 5 -b quillfern
EOF'
sh_ unread 'bash -s x <<"EOF"
set -e
gh issue comment 5 -b quillfern
EOF'
sh_ unread "echo 'gh issue comment 5 -b quillfern' | bash"
sh_ unread "(echo 'gh issue comment 5 -b quillfern') |& sudo bash -s"
sh_ unread "printf 'gh issue comment 5 -b quillfern' | tr a a |
  sh"
sh_ unread 'cat <<EOF | bash
gh issue comment 5 -b quillfern
EOF'

# --- PowerShell, as Claude Code's own tool and as Codex runs it on Windows ---

ps_ pass 'gh issue create --title "Fine" --body "All fine"; Remove-Item quillfern'
case $full in /*) LUNA_HOOK_OS= ;; esac
ps_ pass "gh issue comment 5 --body-file '$full' 2>&1 | Out-Null"
LUNA_HOOK_OS=Windows_NT
ps_ pass "gh issue comment 5 --body @'
it's \"fine\", \$really
'@"
ps_ refuse "gh issue comment 5 --body 'it''s quillfern'"
ps_ refuse "gh issue comment 5 --body @'
a \"quote\"
quillfern
'@"
ps_ refuse '& "C:\Program Files\GitHub CLI\gh.exe" issue comment 5 --body quillfern'
ps_ refuse 'gh issue create `
  --title "a `"b`"" `
  --body "quillfern"'
ps_ refuse 'if ($true) { gh issue comment 5 --body quillfern }'
ps_ refuse 'gh issue comment 5 --body-file named.md'
ps_ unread 'gh issue comment 5 --body $body'
for shell in 'powershell -ExecutionPolicy Bypass -Command' 'pwsh -NoLogo -NoProfile -Command' 'pwsh -ExecutionPolicy Bypass -c' \
    'cmd /s /c' '& "C:\Program Files\Git\bin\bash.exe" -lc' 'iex' 'Invoke-Expression -Command'; do
    ps_ unread "$shell 'gh issue comment 5 --body quillfern'"
done
ps_ unread "'gh issue comment 5 --body quillfern' | iex"
ps_ unread "@'
gh issue comment 5 --body quillfern
'@ | pwsh -NoProfile -Command -"
ps_ unread 'gh issue comment 5 --body (Get-Content plain.md -Raw)'
ps_ unread 'gh issue comment 5 --body-file $env:TEMP\x.md'
ps_ unread 'gh issue create @arguments'
ps_ unread 'gh @a'
ps_ unread 'gh issue comment 5 --body “a; quillfern”'
ps_ unread '"quillfern" | Set-Content plain.md; gh issue comment 5 --body-file plain.md'
ps_ unread 'Set-Location sub; gh issue comment 5 --body-file named.md'
ps_ unread 'gh issue comment 5 --body-file /tmp/plain.md'
try unread Bash codex "\$b = 'quillfern'; gh issue comment 5 --body \$b"
try refuse Bash codex "gh issue comment 5 --body 'it''s a; quillfern'"
LUNA_HOOK_OS=
try refuse Bash codex 'gh issue comment 5 --body "a \"b; quillfern"'

# --- what is no shell command, and a list that cannot be used ---

try pass Edit '' 'gh issue comment 5 -b quillfern'
wait
printf 'gh issue create' | sh "$here/gh-private.sh" >/dev/null 2>&1 || echo 'FAIL: input that is no JSON' >"$tmp/fail.json"
PRIVATE_NAMES=quillfern
try refuse Bash '' 'gh issue comment 5 -b fine'
wait

if cat "$tmp"/fail.* >&2 2>/dev/null; then exit 1; fi
echo "gh-private: all $n cases passed"
