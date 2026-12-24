#!/bin/sh
# Test the hook protocol without starting Claude Code or Docker.
here=$(cd "$(dirname "$0")" && pwd)
fail=0

check() { # $1 = expected exit, $2 = uname -s, $3 = hook JSON
    output=$(printf '%s\n' "$3" | LUNA_HOOK_UNAME="$2" sh "$here/docker-msys.sh" 2>&1)
    status=$?
    if [ "$status" -ne "$1" ]; then
        printf 'FAIL (%s): expected %s, got %s for %s\n%s\n' "$2" "$1" "$status" "$3" "$output" >&2
        fail=1
    elif [ "$status" -eq 2 ]; then
        case $output in
            *pwsh*MSYS_NO_PATHCONV=1*MSYS2_ARG_CONV_EXCL*drive\ letter*//*) ;;
            *) printf 'FAIL: refusal did not list the conversion workarounds: %s\n' "$output" >&2; fail=1 ;;
        esac
    fi
}

bash_command() { # $1 = expected exit, $2 = shell command escaped as JSON string content
    check "$1" MINGW64_NT-10.0 "{\"tool_name\":\"Bash\",\"tool_input\":{\"command\":\"$2\"}}"
}

bind='{"tool_name":"Bash","tool_input":{"command":"docker run -v /e/Projects/x:/app alpine"}}'
check 2 MINGW64_NT-10.0 "$bind"
check 2 MSYS_NT-10.0 "$bind"
check 0 Linux "$bind"
check 0 Darwin "$bind"
bash_command 2 'docker run --volume=\"E:/Project space:/app\" alpine'
bash_command 2 'docker run --mount target=/app,type=bind,src=/e/Projects/x alpine'
bash_command 2 'docker run --mount=\"type=bind,src=/e/Projects/x,dst=/app\" alpine'
bash_command 2 'docker run -v\"$(pwd):/app\" alpine'
bash_command 2 'docker run --volume \"${WORKSPACE}:/app\" alpine'
bash_command 2 'cd /e/Projects && docker.exe run \\\n -v ./x:/app alpine'
bash_command 2 'docker run \u002dv /e/Projects/x:/app alpine'
bash_command 2 '\u0064ocker run -v /e/Projects/x:/app alpine'
bash_command 2 'if true; then docker run -v /x:/y alpine; fi'
bash_command 2 'if false; then :; else docker run -v /x:/y alpine; fi'
bash_command 2 'if false; then :; elif docker run -v /x:/y alpine; then :; fi'
bash_command 2 'for image in alpine; do docker run -v /x:/y \"$image\"; done'
bash_command 2 '{ docker run -v /x:/y alpine; }'
bash_command 2 '! docker run -v /x:/y alpine'
for prefix in winpty exec sudo nohup time; do
    bash_command 2 "$prefix docker run -v /x:/y alpine"
done
bash_command 2 'MSYS_NO_PATHCONV=0 docker run -v /e/x:/app alpine'
bash_command 2 'MSYS_NO_PATHCONV=1 docker ps; docker run -v /e/x:/app alpine'
bash_command 2 'docker run -e MSYS_NO_PATHCONV=1 -v /e/x:/app alpine'
bash_command 2 'echo MSYS_NO_PATHCONV=1; docker run -v /e/x:/app alpine'
bash_command 2 'export MSYS_NO_PATHCONV=1; unset MSYS_NO_PATHCONV; docker run -v /x:/y alpine'
bash_command 2 'export MSYS_NO_PATHCONV=1; MSYS_NO_PATHCONV=0 docker run -v /x:/y alpine'
bash_command 2 'MSYS2_ARG_CONV_EXCL=--label= docker run -v /x:/y alpine'
bash_command 2 'MSYS2_ARG_CONV_EXCL= docker run -v /x:/y alpine'
bash_command 2 'docker run -v //host/share:/app -v /x:/y alpine'
bash_command 0 'MSYS_NO_PATHCONV=1 docker run -v E:/Projects/x:/app alpine'
bash_command 0 'env MSYS_NO_PATHCONV=\"1\" docker run -v \"E:/Project space:/app\" alpine'
bash_command 0 'export MSYS_NO_PATHCONV=1; cd /e/Projects && docker run -v E:/x:/app alpine'
bash_command 0 'MSYS_NO_PATHCONV=1; export MSYS_NO_PATHCONV; docker run -v E:/x:/app alpine'
bash_command 0 'MSYS2_ARG_CONV_EXCL=\"*\" docker run -v E:/x:/app alpine'
bash_command 0 'export MSYS2_ARG_CONV_EXCL=\"*\"; docker run -v E:/x:/app alpine'
bash_command 0 'MSYS2_ARG_CONV_EXCL=\"--label=;--volume=\" docker run --volume=/x:/y alpine'
bash_command 0 'MSYS2_ARG_CONV_EXCL=/x: docker run -v /x:/y alpine'
bash_command 0 'docker run -v //host/share:/app alpine'
bash_command 0 'docker run --volume=//host/share:/app alpine'
bash_command 0 'docker run --mount=\"type=bind,source=//host/share,target=/app\" alpine'
bash_command 0 'docker version'
bash_command 0 'docker run -v cache:/app -v /scratch --mount source=logs,target=/logs alpine'
bash_command 0 'docker run --mount=type=volume,source=cache,target=/app alpine'
bash_command 0 'echo \"docker run -v /e/x:/app alpine\" # docker run -v /e/x:/app alpine'
bash_command 0 'echo docker run -v /e/x:/app alpine'
# A here-document is input, not commands: writing a script that mounts is fine.
bash_command 0 'cat > run.ps1 <<\u0027EOF\u0027\ndocker run -v ${PWD}:/app alpine\nEOF'
bash_command 0 'cat <<EOF > notes.txt\ndocker run -v /x:/y alpine\nEOF'
bash_command 0 'cat<<\"END OF IT\">notes\ndocker run -v /x:/y alpine\nEND OF IT\necho done'
bash_command 0 'cat <<-END\n\tdocker run -v /x:/y alpine\n\tEND'
bash_command 0 'cat <<A <<\\B\ndocker run -v /x:/y alpine\nA\ndocker run -v /x:/y alpine\nB'
bash_command 0 'git commit -F - <<EOF\nIt\u0027s the hook\ndocker run -v /x:/y alpine\nEOF'
bash_command 0 'pwsh -NoProfile -Command - <<EOF\ndocker run -v ${PWD}:/app alpine\nEOF'
bash_command 2 'cat <<EOF > notes\ntext\nEOF\ndocker run -v /x:/y alpine'
bash_command 2 'docker run -i -v /x:/y alpine <<EOF\ninput\nEOF'
bash_command 2 'cat <<EOF >f && docker run -v /x:/y alpine\ntext\nEOF'
bash_command 2 'bash <<\u0027EOF\u0027\ndocker run -v /x:/y alpine\nEOF'
bash_command 2 '/usr/bin/sh -s <<EOF\ndocker run -v /x:/y alpine\nEOF'
bash_command 2 'cat <<EOF | bash\ndocker run -v /x:/y alpine\nEOF'
bash_command 2 'echo $((1<<2))\ndocker run -v /x:/y alpine'
bash_command 2 'cat <<EOF\ndocker run -v /x:/y alpine'
bash_command 2 'read x <<< word; docker run -v /x:/y alpine'
bash_command 2 'cat <<<EOF\ndocker run -v /x:/y alpine\nEOF'
# A body is read when anything in the command could run it.
body='\ndocker run -v /x:/y alpine\nEOF'
for reader in 'timeout 600 bash' 'env -u X bash' 'sudo -u x bash' '2>&1 bash' '>log bash' \
    '. /dev/stdin' 'source /dev/stdin' '\"$BASH\"' '${SHELL} -s' 'xargs -0 sh -c x' 'bash -x' \
    'busybox ash' 'rbash' 'make -f -'; do
    bash_command 2 "$reader <<EOF$body"
done
bash_command 2 "{ cat <<EOF$body\n} | bash"
bash_command 2 "(\ncat <<EOF$body\n) | bash"
bash_command 2 "for f in a; do\ncat <<EOF$body\ndone | bash"
bash_command 2 "cat <<EOF |$body\nbash"
bash_command 2 "{ cat <<EOF$body\n} 2>&1 | at now"
bash_command 2 "cat <<EOF | at now$body"
bash_command 2 "cat > run.sh <<EOF$body\n./run.sh"
bash_command 2 "cat > a <<EOF$body\nchmod +x a && /tmp/a.sh"
bash_command 2 "bash -n a.sh && bash <<EOF$body"
bash_command 2 "read -r c <<EOF$body\n\$c"
bash_command 2 'bash -c \"$(cat <<\u0027EOF\u0027\necho \"\ndocker run -v /x:/y alpine\nEOF\n)\"'
# What could not run it leaves a body alone.
bash_command 0 "bash -n a.sh && cat > n.md <<EOF$body"
bash_command 0 "cat > run.sh <<EOF\n#!/bin/bash$body"
bash_command 0 "cat > a.ps1 <<EOF$body\npwsh -File a.ps1 2>&1 | tail -5 || exit 1"
bash_command 0 'git commit -m \"$(cat <<\u0027EOF\u0027\nA 5\" screen\ndocker run -v /x:/y alpine\nEOF\n)\"'
bash_command 0 'gh pr create --body \"$(cat <<\u0027EOF\u0027\nA 5\" screen\ndocker run -v /x:/y alpine\nEOF\n)\" && git status'
bash_command 2 'echo \"$(cat <<\u0027EOF\u0027\na\nEOF\n)\"; docker run -v /x:/y alpine'
check 0 MSYS_NT-10.0 '{"tool_name":"Other","tool_input":{"command":"docker run -v /e/x:/app alpine"}}'
check 0 MSYS_NT-10.0 '{"tool_name":"Bash","tool_input":{"nested":{"command":"docker run -v /e/x:/app alpine"}}}'
check 0 MSYS_NT-10.0 "$bind trailing"
check 0 MSYS_NT-10.0 '{"tool_name":"Bash","tool_input":{"command":"docker run -v /e/x:/app alpine",}}'
check 0 MSYS_NT-10.0 '{"tool_name":"Bash","tool_input":{"command":"docker run -v \q:/app alpine"}}'
check 0 MSYS_NT-10.0 ''
large_command=$(awk 'BEGIN { printf "echo"; for (i = 0; i < 115000; i++) printf " x" }')
bash_command 0 "$large_command"
check 2 MSYS_NT-10.0 '{
    "tool_input": {"command": "docker run -v \"/e/Project space:/app\" alpine"},
    "other": [true, {"tool_name": "Other"}, null, 1e-4],
    "tool_name": "Bash"
}'

# With awk missing or failing the hook cannot judge a mount: it refuses what
# mentions Docker and lets the rest through.
tools=$(mktemp -d) || exit 1
trap 'rm -rf "$tools"' EXIT
mkdir "$tools/failing" "$tools/missing" "$tools/no-uname"
printf '#!/bin/sh\nexit 3\n' >"$tools/failing/awk"
printf '#!/bin/sh\nexit 1\n' >"$tools/no-uname/uname"
chmod +x "$tools/failing/awk" "$tools/no-uname/uname"
shell=$(command -v sh)

unjudged() { # $1 = expected exit, $2 = PATH for the hook, $3 = uname -s, $4 = hook JSON
    output=$(printf '%s\n' "$4" | PATH="$2" LUNA_HOOK_UNAME="$3" "$shell" "$here/docker-msys.sh" 2>&1)
    status=$?
    if [ "$status" -ne "$1" ]; then
        printf 'FAIL (PATH=%s): expected %s, got %s for %s\n%s\n' "$2" "$1" "$status" "$4" "$output" >&2
        fail=1
    elif [ "$status" -eq 2 ]; then
        case $output in
            *'could not judge'*awk*pwsh*) ;;
            *) printf 'FAIL: refusal did not say what failed and how to go on: %s\n' "$output" >&2; fail=1 ;;
        esac
    fi
}

tool_call() { # $1 = command escaped as JSON string content
    printf '{"cwd":"/e/docker","tool_name":"Bash","tool_input":{"command":"%s"}}' "$1"
}

for path in "$tools/failing:$PATH" "$tools/missing"; do
    unjudged 2 "$path" MINGW64_NT-10.0 "$bind"
    unjudged 2 "$path" MINGW64_NT-10.0 "$(tool_call 'docker ps')"
    unjudged 2 "$path" MSYS_NT-10.0 "$(tool_call 'cd x && Docker.exe build .')"
    unjudged 2 "$path" MINGW64_NT-10.0 "$(tool_call '\u0064ocker ps')"
    unjudged 2 "$path" MINGW64_NT-10.0 '{
    "tool_name": "Bash",
    "tool_input": {"command": "docker ps"}
}'
    unjudged 0 "$path" MINGW64_NT-10.0 "$(tool_call 'git status')"
    unjudged 0 "$path" MINGW64_NT-10.0 '{"tool_name":"Bash","tool_input":{"command":"ls","description":"List docker files"}}'
    unjudged 0 "$path" MINGW64_NT-10.0 '{"tool_name":"Bash","tool_input":{"command":"echo a\\","description":"docker"}}'
    unjudged 2 "$path" MINGW64_NT-10.0 "$(tool_call 'echo \"a\" && docker ps')"
    unjudged 2 "$path" MINGW64_NT-10.0 "$(tool_call 'echo a\\\" docker ps')"
    unjudged 0 "$path" MINGW64_NT-10.0 "$(tool_call 'printf \u001b[0m')"
    unjudged 0 "$path" Linux "$bind"
done

# With no uname the mounts are still judged, as Git Bash's.
output=$(printf '%s\n' "$bind" | PATH="$tools/no-uname:$PATH" LUNA_HOOK_UNAME= sh "$here/docker-msys.sh" 2>&1)
status=$?
[ "$status" -eq 2 ] || { printf 'FAIL (no uname): expected 2, got %s\n%s\n' "$status" "$output" >&2; fail=1; }

[ "$fail" -eq 0 ] && echo 'docker-msys: all cases passed'
exit "$fail"
