#!/bin/sh
# Keeps what is real of a person out of the public repository and its GitHub
# (CONTRIBUTING.md, "Nothing private"): shared by the git hooks, the hook that
# runs before an agent's gh command (.agents/hooks/gh-private.sh) and CI.
#
#   check-private.sh --staged            added lines and new paths in the index
#   check-private.sh --message FILE      a commit message, as commit-msg gets it
#   check-private.sh --range REVS...     messages, added lines and new paths of
#                                        the commits rev-list REVS selects
#   check-private.sh --tree [REV]        every tracked file (the index, or REV)
#   check-private.sh --text FILE...      whole files of any kind; "-" is stdin
# Before the mode:
#   --list FILE     the private names, instead of where they are looked for
#   --need-list     fail where there is no list
#   --name TEXT     a name to check as well (a branch or a tag); may be repeated
#
# It looks for two things.
#
# 1. The private names: a list kept outside the tree, one extended regular
#    expression (grep -E) a line, matched without regard to the case of ASCII
#    letters; "#" opens a comment line. It comes from --list, from $PRIVATE_NAMES
#    (CI's secret: the list in base64, since a runner blanks out each line of a
#    secret in its log, which would point at a plain name), from the file
#    $PRIVATE_NAMES_FILE, or from info/private-names in the git folder all
#    worktrees share. With none of them only the general patterns run, and a
#    line says so; with --need-list that fails. So does a list that cannot be
#    read, is no UTF-8 text (UTF-16, encoded twice), holds no expression, or has
#    one grep refuses or that matches an empty line. Nothing excuses a listed
#    name.
# 2. General patterns: an email address, and the home folder of a user, outside
#    the invented names in ok_email() and ok_user(). A line of a tracked file
#    that has to keep one says "private-check: allow" on that same line.
#
# Each line is read as it is and with JSON and URL escapes undone, so a name
# after "\n" or "%2F" is seen. A file git calls binary is read whole, without
# its NULs (which makes UTF-16 readable) and only for names and home folders.
#
# A find is named by its place. The text found and the list's line number are
# shown on a person's own machine only, never in CI, whose logs are public, and
# there a path that is itself a find is withheld too.
#
# Exits 0 when nothing was found, 1 on a find, 2 when it could not check.
#
# Plain sh, git, grep and awk, so it runs the same from Git for Windows' sh, on
# Linux and on macOS.

LC_ALL=C
export LC_ALL
# Output nobody reads any more (| head) must not end the check before its
# verdict: git for Windows takes a hook killed that way for one that passed.
trap '' PIPE

die() {
    echo "check-private: $1" >&2
    exit 2
}

usage() {
    sed -n '/^#   check-private/,/^#   --name/s/^# \{0,1\}//p' "$0" >&2
    exit 2
}

list=
need=
names=
newline='
'
while :; do
    case $1 in
        --list) [ "$#" -ge 2 ] || usage; list=$2; shift 2 ;;
        --need-list) need=yes; shift ;;
        --name) [ "$#" -ge 2 ] || usage; names=$names$2$newline; shift 2 ;;
        *) break ;;
    esac
done
mode=$1
[ "$#" -eq 0 ] || shift
case $mode in
    --staged) [ "$#" -eq 0 ] || usage ;;
    --message) [ "$#" -eq 1 ] || usage ;;
    --range | --text) [ "$#" -gt 0 ] || usage ;;
    --tree) [ "$#" -le 1 ] || usage ;;
    '') [ -n "$names" ] || usage ;;
    *) usage ;;
esac

public=
[ -z "$CI$GITHUB_ACTIONS" ] || public=yes

work=$(mktemp -d) || die 'no temporary folder'
trap 'rm -rf "$work"' EXIT
trap 'exit 2' HUP INT TERM

# --- the list ---

# Whether a file is UTF-8 text. Anything else would be read as expressions that
# match nothing, and pass. Counted, since a grep may drop the NULs of UTF-16.
is_text() {
    [ "$(tr -d '\t\n\r\040-\176\200-\364' <"$1" | wc -c)" -eq 0 ] &&
        ! grep -q -a -E "$(printf '(^|[\001-\177])[\200-\277]|[\302-\364]([\001-\177]|$)')" "$1"
}

# Each expression goes to $work/patterns, and its line number in the list to
# the same line of $work/numbers.
source=
if [ -n "$list" ]; then
    source=$list
elif [ -n "$PRIVATE_NAMES" ]; then
    source=$work/given
    # GNU has -d, an older macOS only -D. Text that was never encoded can decode
    # to some bytes, which are then no text.
    printf '%s' "$PRIVATE_NAMES" | base64 -d >"$source" 2>/dev/null ||
        printf '%s' "$PRIVATE_NAMES" | base64 -D >"$source" 2>/dev/null ||
        die 'the list in PRIVATE_NAMES is not base64'
    is_text "$source" || die 'the list in PRIVATE_NAMES does not decode to UTF-8 text'
    # A short name can pass for base64 by chance; a dozen letters of text cannot.
    if base64 -d <"$source" >"$work/again" 2>/dev/null || base64 -D <"$source" >"$work/again" 2>/dev/null; then
        [ "$(wc -c <"$work/again")" -lt 12 ] || ! is_text "$work/again" || die 'the list in PRIVATE_NAMES is in base64 twice over'
    fi
elif [ -n "$PRIVATE_NAMES_FILE" ]; then
    source=$PRIVATE_NAMES_FILE
else
    common=$(git rev-parse --git-common-dir 2>/dev/null)
    [ -z "$common" ] || [ ! -e "$common/info/private-names" ] || source=$common/info/private-names
fi
: >"$work/patterns"
: >"$work/numbers"
if [ -n "$source" ]; then
    [ -f "$source" ] && [ -r "$source" ] || die 'the list of private names cannot be read'
    is_text "$source" || die 'the list of private names is not UTF-8 text (UTF-16?)'
    awk -v work="$work" '
        NR == 1 { sub(/^\357\273\277/, "") }
        { sub(/[ \t\r]+$/, "") }
        /^[ \t]*(#|$)/ { next }
        { print > (work "/patterns"); print NR > (work "/numbers") }
    ' "$source" || die 'the list of private names cannot be read'
    [ -s "$work/patterns" ] || die 'the list of private names has no expression in it'
fi
if [ -s "$work/patterns" ]; then
    # grep's own words would show the expression, so they are dropped.
    refused() {
        while IFS= read -r pattern <&3 && IFS= read -r number <&4; do
            echo | grep -q -i -E -e "$pattern" 2>/dev/null
            [ $? -eq 1 ] || [ -n "$public" ] || die "line $number of the list of private names is not a usable expression (grep -E refuses it, or it matches an empty line)"
        done 3<"$work/patterns" 4<"$work/numbers"
        die 'the list of private names has an expression that is not usable; a run on your machine says which'
    }
    echo | grep -q -i -E -f "$work/patterns" 2>/dev/null
    [ $? -eq 1 ] || refused
    # \b and its like are GNU's. A grep that reads them otherwise would find
    # nothing and pass.
    if grep -q '\\[bBwWsS<>]' "$work/patterns"; then
        echo 'a-b c' | grep -q -E '\bb\W\w' 2>/dev/null || die 'the list of private names uses \b or \W, which this grep does not know'
    fi
elif [ -n "$need" ]; then
    die 'no list of private names here, and this check needs it (in CI the secret PRIVATE_NAMES: docs/development.md, "CI")'
else
    echo 'check-private: no list of private names here, so only the general patterns ran (CONTRIBUTING.md, "Nothing private")' >&2
fi

# --- what is checked ---

# Reads a git diff, a log with diffs, or plain text, by $form, and writes every
# line to check to $work/text and its place to the same line of $work/where: the
# commit, a tab, then the place in it. What the general patterns find goes
# straight to $work/found, as "place <tab> what <tab> text". A file git shows as
# binary goes to $work/blobs, as "object <tab> commit <tab> path".
collect() { # $1 = diff, plain or binary
    tr -d '\000' | awk -v form="$1" -v work="$work" -v mark="$mark" '
    BEGIN {
        text = work "/text"; places = work "/where"
        found = work "/found"; blobs = work "/blobs"
        users = " agent agent2 me user a.b luna-fixture you runner runneradmin omega demo person home extra dev" \
                " public default name username someone test tester example root shared linuxbrew "
        quote = "\"\047\140"
        name = "[^][\\\\/ \t" quote "<>|:*?$%{}(),;&=#@!~+]+"
        # A drive or a separator opens the path, so the /Users/ of a URL is none.
        windows = "[A-Za-z]:[\\\\/]+[Uu][Ss][Ee][Rr][Ss][\\\\/]+" name
        unix = "(^|[^A-Za-z0-9._})>-]|[\\\\/][A-Za-z])[\\\\/]+(Users|home)[\\\\/]+" name
        # The folder a CLI names after a project: C--Users-name-project.
        slug = "[A-Za-z]--Users-[A-Za-z0-9._]+"
        email = "[A-Za-z0-9._%+-]+@([A-Za-z0-9-]+[.])+[A-Za-z][A-Za-z]+"
        for (i = 32; i < 127; i++) ascii[sprintf("%02x", i)] = sprintf("%c", i)
    }
    function ok_email(address,    at, user, host) {
        address = tolower(address)
        at = index(address, "@")
        user = substr(address, 1, at - 1)
        host = substr(address, at + 1)
        if (user ~ /^(git|user|no-?reply)$/) return 1
        if (host ~ /(^|[.])example([.][a-z]+)?$/ || host ~ /[.](test|invalid|localhost)$/) return 1
        # A plugin id of Luna, a picture at a scale (icon@2x.png, shot@125.png), a
        # package at its version, a unit of systemd, a host of no public name.
        if (host ~ /[.](enabled|service|internal)$/ || host ~ /^[0-9]+x?[.](png|jpg|jpeg|gif|webp|svg)$/ || host ~ /^v?[0-9]+[.][0-9]/) return 1
        return host ~ /^(users[.]noreply[.])?github[.]com$/ || address == "security@anthropic.com"
    }
    function ok_user(user) {
        user = tolower(user)
        sub(/[.]+$/, "", user)
        # One letter, a dot folder or an ellipsis stands for a name.
        return length(user) < 2 || user ~ /^([.]|\342\200\246)/ || index(users, " " user " ")
    }
    function homes(line, place, pattern,    rest, hit, user) {
        rest = line
        while (match(rest, pattern)) {
            hit = substr(rest, RSTART, RLENGTH)
            rest = substr(rest, RSTART + RLENGTH)
            user = hit
            if (pattern == slug) sub(/^.*--Users-/, "", user)
            else sub(/^.*[\\\/]/, "", user)
            if (!ok_user(user)) print place "\ta home folder\t" hit >> found
        }
    }
    function general(line, place,    rest, hit) {
        if (!bytes && index(line, "@")) {
            rest = line
            while (match(rest, email)) {
                hit = substr(rest, RSTART, RLENGTH)
                rest = substr(rest, RSTART + RLENGTH)
                if (!ok_email(hit)) print place "\tan email address\t" hit >> found
            }
        }
        if (line ~ /[Uu][Ss][Ee][Rr][Ss]|home/) {
            homes(line, place, windows)
            homes(line, place, unix)
            homes(line, place, slug)
        }
    }
    # Undoes one layer of JSON and URL escapes.
    function plain(line,    out, code) {
        if (index(line, "\\")) {
            gsub(/\\\\/, "\001", line)
            gsub(/\\[bfnrt]/, " ", line)
            gsub(/\\["\/]/, "/", line)
            out = ""
            while (match(line, /\\u00[2-7][0-9A-Fa-f]/)) {
                code = tolower(substr(line, RSTART + 4, 2))
                out = out substr(line, 1, RSTART - 1) ((code in ascii) ? ascii[code] : " ")
                line = substr(line, RSTART + RLENGTH)
            }
            line = out line
            gsub(/\001/, "\\", line)
        }
        if (index(line, "%")) {
            out = ""
            while (match(line, /%[2-7][0-9A-Fa-f]/)) {
                code = tolower(substr(line, RSTART + 1, 2))
                out = out substr(line, 1, RSTART - 1) ((code in ascii) ? ascii[code] : " ")
                line = substr(line, RSTART + RLENGTH)
            }
            line = out line
        }
        return line
    }
    function check(line, place, excused,    i, next_line) {
        for (i = 0; ; i++) {
            print line >> text
            print place >> places
            if (!excused) general(line, place)
            # Three layers: a path in JSON kept as a string of JSON.
            if (i == 3 || bytes || line !~ /\\|%[2-7]/) return
            next_line = plain(line)
            if (next_line == line) return
            line = next_line
        }
    }
    function path_known() {
        if (fresh) check(path, commit "\tthe path " path)
        fresh = 0
        # Vendored code and license texts carry their authors as published.
        vendored = path ~ /^(third-party-licenses|src-tauri\/vendor)\//
    }

    # Text from the web, or a file checked out on Windows.
    { sub(/\r$/, "") }
    form == "plain" { check($0, "\t" ENVIRON["CHECK_LABEL"] FNR); next }
    form == "binary" {
        # A header the shell puts before each file.
        if (index($0, mark "file ") == 1) { place = substr($0, length(mark) + 6); line = 0; bytes = 1; next }
        # Random bytes look like an address now and then, so none is looked for
        # in them. A file without a NUL is text whatever its attributes say, as
        # is one in UTF-16.
        if (index($0, mark "text ") == 1) { place = substr($0, length(mark) + 6); line = bytes = 0; next }
        if (!line++) bytes = bytes && !/^(\377\376|\376\377)/
        gsub(/[\001-\010\013-\037\177]/, " ")
        if ($0 !~ /[^ \t]/) next
        check($0, place ":" line (bytes ? " (binary)" : ""))
        next
    }

    # The log: a mark and "commit <sha>", the message, a mark and "diff", the
    # diff. The mark is new for each run, so no message can hold it.
    index($0, mark "commit ") == 1 { commit = substr($0, length(mark) + 1); message = 1; line = 0; next }
    $0 == mark "diff" { message = body = 0; next }
    message { check($0, commit "\tmessage line " ++line); next }

    # A path that came with a merge itself, in neither of its parents.
    /^::/ {
        split($0, raw, "\t")
        if (raw[1] ~ / [AR]+$/) check(raw[2], commit "\tthe path " raw[2])
        next
    }
    /^diff / {
        body = fresh = 0
        path = $0
        if (sub(/^diff --(cc|combined) /, "", path)) next
        sub(/^diff --git /, "", path)
        # Both halves name one path, but in a rename, which says so below.
        if (path ~ /^"/) path = substr(path, 4, (length(path) - 9) / 2)
        else path = substr(path, 3, (length(path) - 5) / 2)
        next
    }
    /^@@/ {
        if (!body) path_known()
        body = 1
        parents = 0
        while (substr($0, parents + 1, 1) == "@") parents++
        parents--
        match($0, /[+][0-9]+/)
        line = substr($0, RSTART + 1, RLENGTH - 1) + 0
        next
    }
    body {
        marks = substr($0, 1, parents)
        if (marks ~ /-/ || marks ~ /^\\/) next
        if (marks !~ / / && marks != "") {
            $0 = substr($0, parents + 1)
            check($0, commit "\t" path ":" line, vendored || /private-check: allow/)
        }
        line++
        next
    }
    /^new file mode / { fresh = 1; next }
    sub(/^(rename|copy) to /, "") { path = $0; gsub(/^"|"$/, "", path); fresh = 1; path_known(); next }
    /^index / { object = $2; sub(/^.*[.][.]/, "", object); if (fresh) path_known(); next }
    /^Binary files / { path_known(); if (object !~ /^0+$/) print object "\t" commit "\t" path >> blobs }
    ' || die 'awk failed'
}

with_header() { # $1 = file, $2 = its place
    # -I passes over a file with NULs in it.
    if grep -q -I '' "$1"; then kind=text; else kind=file; fi
    printf '\n%s%s %s\n' "$mark" "$kind" "$2"
    cat "$1"
}

# The files of a diff that git does not show as text.
collect_blobs() {
    [ -s "$work/blobs" ] || return 0
    while IFS= read -r entry; do
        git cat-file blob "${entry%%"$tab"*}" >"$work/blob" || die 'a binary file could not be read from git'
        with_header "$work/blob" "${entry#*"$tab"}"
    done <"$work/blobs" >"$work/binary" || exit 2
    collect binary <"$work/binary"
}

# git's settings for how a diff looks are the user's, so each is named here.
git_diff() { # $1 = diff or log, the rest are its arguments
    command=$1
    shift
    git -c core.quotePath=false -c log.showRoot=true "$command" -U0 -M --no-color --no-ext-diff --no-textconv \
        --full-index --submodule=short --src-prefix=a/ --dst-prefix=b/ "$@" >"$work/diff" || die "git $command failed"
    collect diff <"$work/diff"
    collect_blobs
}

tab=$(printf '\t')
mark=$(printf '\001')${work##*/}:
: >"$work/text"
: >"$work/where"
: >"$work/found"
: >"$work/blobs"

if [ -n "$names" ]; then
    printf '%s' "$names" >"$work/names"
    CHECK_LABEL='branch or tag name ' collect plain <"$work/names"
fi

case $mode in
    --staged) git_diff diff --cached ;;
    --range) git_diff log --cc --raw --no-notes --no-show-signature --encoding=UTF-8 \
        --format="${mark}commit %h%n%B%n${mark}diff" "$@" -- ;;
    --tree)
        # Against the empty tree every line is an added one.
        empty=$(git hash-object -t tree --stdin </dev/null) || die 'git hash-object failed'
        if [ "$#" -eq 1 ]; then git_diff diff "$empty" "$1" --; else git_diff diff --cached "$empty" --; fi
        ;;
    --message)
        [ -r "$1" ] || die 'the message file cannot be read'
        # As check-commit-msg.sh does: git's comment lines name files, among
        # them ones being removed, and after a scissors line comes the diff of
        # commit -v. A comment that stays in the message is seen by --range.
        comment=$(git config --get-regexp '^core\.comment(char|string)$' 2>/dev/null | tail -n 1)
        comment=${comment#* }
        [ -n "$comment" ] || comment='#'
        [ "$comment" != auto ] || comment=$(printf '\001')
        CHECK_COMMENT=$comment awk '
            BEGIN { comment = ENVIRON["CHECK_COMMENT"] }
            index($0, comment " ------------------------ >8 ------------------------") == 1 { exit }
            index($0, comment) == 1 { print ""; next }
            { print }
        ' "$1" >"$work/message" || die 'awk failed'
        CHECK_LABEL='message line ' collect plain <"$work/message"
        ;;
    --text)
        for file; do
            label=$file:
            if [ "$file" = - ]; then
                file=$work/stdin
                label='text line '
                cat >"$file" || die 'stdin could not be read'
            fi
            [ -f "$file" ] && [ -r "$file" ] || die "a file to check cannot be read: $file"
            if grep -q -I '' "$file"; then
                CHECK_LABEL=$label collect plain <"$file"
            else
                with_header "$file" "$tab${label%:}" >"$work/binary"
                collect binary <"$work/binary"
            fi
        done
        ;;
esac

# --- the finds ---

if [ -s "$work/patterns" ]; then
    grep -q -a -i -E -f "$work/patterns" "$work/text" 2>/dev/null
    case $? in
        0)
            # Expression by expression only now, to say which.
            while IFS= read -r pattern <&3 && IFS= read -r number <&4; do
                grep -n -o -a -i -E -e "$pattern" "$work/text" 2>/dev/null >"$work/hits"
                [ $? -lt 2 ] || die 'grep failed'
                awk -v number="$number" -v hits="$work/hits" '
                    BEGIN {
                        while ((getline hit < hits) > 0) {
                            at = index(hit, ":")
                            line = substr(hit, 1, at - 1)
                            if (!(line in text)) text[line] = substr(hit, at + 1)
                        }
                    }
                    FNR in text { print $0 "\tlist line " number "\t" text[FNR] }
                ' "$work/where" || die 'awk failed'
            done 3<"$work/patterns" 4<"$work/numbers" >>"$work/found" || exit 2
            [ -s "$work/found" ] || die 'a private name was found, and its place could not be told'
            ;;
        1) ;;
        *) die 'grep failed' ;;
    esac
fi
[ -s "$work/found" ] || exit 0

# A path can be the find itself, and CI's log is public.
: >"$work/named"
if [ -n "$public" ]; then
    cut -f 2 "$work/found" | sed 's/ (binary)$//; s/:[0-9]*$//' >"$work/shown"
    if [ -s "$work/patterns" ]; then
        grep -n -a -i -E -f "$work/patterns" "$work/shown" 2>/dev/null | cut -d : -f 1 >"$work/named"
    fi
fi
{
    echo "check-private: this holds what must not be public:"
    awk -F '\t' -v public="$public" -v named="$work/named" '
        BEGIN { while ((getline line < named) > 0) hide[line] = 1 }
        {
            place = $2
            if (public && (FNR in hide || place ~ /^the path /)) place = "a file whose path is withheld here"
            if ($1 != "") place = $1 ", " place
            if (public && $3 ~ /^list line /) $3 = "a private name"
            key = place "\t" $3
            if (key in seen) next
            seen[key] = 1
            text = $4
            for (i = 5; i <= NF; i++) text = text " " $i
            if (++count <= 50) print "  " place ": " $3 (public ? "" : " (" substr(text, 1, 100) ")")
        }
        END { if (count > 50) print "  and " count - 50 " more" }
    ' "$work/found"
    echo 'Use an invented name instead (CONTRIBUTING.md, "Nothing private"). If it is already'
    echo 'on GitHub, tell the owner at once rather than editing it away.'
} >&2
exit 1
