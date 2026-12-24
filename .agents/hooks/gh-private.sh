#!/bin/sh
# Refuses an agent's gh command that would send something private to GitHub
# (CONTRIBUTING.md, "Nothing private"), before it runs: a PreToolUse hook of
# both CLIs (.claude/settings.json; .codex/config.toml, which passes "codex").
#
# It does two things, and is no shell. It splits the command into words, and
# decides whether one of its gh commands posts; anything else goes through at
# once. A command that posts goes through only if all it sends can be read here
# as it stands: words with nothing for the shell to fill in, and files that are
# there and that nothing else on the line may change. scripts/check-private.sh
# then checks those. The rest is refused with the one way to send it, and so is
# any gh in what another shell on the line is given, unread. A gh run by a script
# or a program is not seen: docs/development.md names what else is not.
#
# LUNA_HOOK_OS substitutes for $OS in the tests.

trap '' PIPE

input=$(cat)
case $input in
    *[!A-Za-z0-9_][Gg][Hh][\ .\"\'\\]* | *\\[nrt][Gg][Hh][\ .\"\'\\]*) ;;
    *) exit 0 ;;
esac

windows=
[ "${LUNA_HOOK_OS-$OS}" != Windows_NT ] || windows=yes

# Prints a line for each thing met: R and why it is refused, F and a file to
# check, T and a line of text to check.
read_command() {
    printf '%s\n' "$input" | LC_ALL=C awk -v cli="$1" -v windows="$windows" '
    # --- the hook input, read as JSON ---
    function peek() {
        sub(/^[ \t\r\n]+/, "", json)
        return substr(json, 1, 1)
    }
    function take(n,    head) {
        head = substr(json, 1, n)
        json = substr(json, n + 1)
        return head
    }
    function string_value(    c, i, n, raw, result) {
        if (!match(json, /^"([^"\\]|\\.)*"/)) exit
        raw = take(RLENGTH)
        raw = substr(raw, 2, length(raw) - 2)
        while (match(raw, /\\/)) {
            result = result substr(raw, 1, RSTART - 1)
            c = substr(raw, RSTART + 1, 1)
            raw = substr(raw, RSTART + 2)
            if (c == "u") {
                n = 0
                for (i = 1; i <= 4; i++) n = n * 16 + index("0123456789abcdef", tolower(substr(raw, i, 1))) - 1
                raw = substr(raw, 5)
                if (n < 128) c = sprintf("%c", n ? n : 1)
                else if (n < 2048) c = sprintf("%c%c", 192 + int(n / 64), 128 + n % 64)
                else c = sprintf("%c%c%c", 224 + int(n / 4096), 128 + int(n / 64) % 64, 128 + n % 64)
            } else if (c in escapes) c = escapes[c]
            result = result c
        }
        return result raw
    }
    function value(scope,    c, text) {
        c = peek()
        if (c == "{") group("}", scope)
        else if (c == "[") group("]", "")
        else if (c == "\"") {
            text = string_value()
            if (scope == "tool_name") tool = text
            if (scope == "cwd") cwd = text
            if (scope == "command") command = text
        } else if (match(json, /^[-+.0-9a-zA-Z]+/)) take(RLENGTH)
        else exit
    }
    function group(end, scope,    child, key) {
        take(1)
        if (peek() != end) {
            do {
                child = ""
                if (end == "}") {
                    peek()
                    key = string_value()
                    if (peek() != ":") exit
                    take(1)
                    if (scope == "root" && key ~ /^(tool_name|tool_input|cwd)$/) child = key
                    if (scope == "tool_input" && key == "command") child = key
                }
                value(child)
                if (peek() != ",") break
                take(1)
            } while (1)
        }
        if (peek() != end) exit
        take(1)
    }

    # --- the command, split into words ---
    #
    # S is the source, p the place in it, PS whether it is PowerShell. Command c
    # has count[c] words W[c, i]. A word the shell fills in has its source in
    # X[c, i], and many[c, i] is set where that can make several words of it.
    # What stands in a substitution is a command of its own. given[c] is what a
    # here-document or a here-string gives command c, piped[c] is set where a pipe
    # does. "lost" is set where the quotes do not close, so that the words are not
    # to be trusted.
    function next_is(text) { return substr(S, p, length(text)) == text }
    function new_command() { nc++; count[nc] = 0; return nc }

    # At a "$", a "`" or a "(" that the shell fills in.
    function filled(inside) {
        open = 1
        if (!PS && next_is("$((")) {
            while (p <= N && !next_is("))")) p++
            p += 2
        } else if (match(substr(S, p, 2), /^[$@]?[(]/)) { p += RLENGTH; words(")") }
        else if (next_is("`")) { p++; words("`") }
        else if (match(substr(S, p, 300), /^[$][{][^}]*[}]/)) { if (substr(S, p, RLENGTH) ~ /[@*]/) several = 1; p += RLENGTH }
        else {
            if (substr(S, p + 1, 1) ~ /[@*]/) several = 1
            p += 2
            while (substr(S, p, 1) ~ /[A-Za-z0-9_:]/) p++
        }
        if (!inside) several = 1
    }
    function double_quoted(    c, text, escape) {
        escape = PS ? "`" : "\\"
        for (p++; p <= N; ) {
            c = substr(S, p, 1)
            if (c == "\"") {
                p++
                if (!PS || !next_is("\"")) return text
                text = text c
                p++
            } else if (c == escape) {
                c = substr(S, p + 1, 1)
                p += 2
                if (PS) text = text (c ~ /[nrt0]/ ? "\n" : c)
                else if (c != "\n") text = text (c ~ /["$`\\]/ ? c : "\\" c)
            } else if (c == "`" || (c == "$" && substr(S, p + 1, 1) ~ /[^ "\n.,;:)]/)) filled(1)
            else if (match(substr(S, p, 4096), /^[^"$`\\]+/)) { text = text curly(substr(S, p, RLENGTH)); p += RLENGTH }
            else { text = text c; p++ }
        }
        lost = 1
        return text
    }
    function single_quoted(    at, text) {
        while (at = index(substr(S, p + 1), "\047")) {
            text = text curly(substr(S, p + 1, at - 1))
            p += at + 1
            if (!PS || !next_is("\047")) return text
            text = text "\047"
        }
        lost = 1
        p = N + 1
        return text
    }
    # PowerShell takes typographic quotes for plain ones. None is followed here.
    function curly(text) {
        if (PS && text ~ /\342\200[\230-\236]/) open = 1
        return text
    }
    function here_string(    quote, rest, at) {
        quote = substr(S, p + 1, 1)
        rest = substr(S, p + 2)
        at = index(rest, "\n" quote "@")
        if (!at) { lost = 1; p = N + 1; return rest }
        p += at + 4
        rest = substr(rest, 2, at - 1)
        if (quote == "\"") substitutions(rest)
        return rest
    }
    # The commands in a text that is otherwise only text.
    function substitutions(text,    saved_S, saved_p, saved_N, c) {
        saved_S = S; saved_p = p; saved_N = N
        S = text; N = length(S); p = 1
        while (match(substr(S, p), /[$`\\]/)) {
            p += RSTART - 1
            c = substr(S, p, 1)
            if (c == (PS ? "`" : "\\")) p += 2
            else if (c == "\\") p++
            else filled(1)
        }
        S = saved_S; p = saved_p; N = saved_N
    }
    function word(stop,    c, start, text) {
        start = p
        open = several = 0
        while (p <= N) {
            c = substr(S, p, 1)
            if (c ~ /[ \t\r\n;|&<>)]/ || c == stop || (PS && c ~ /[{}]/)) break
            if (c == "(" && !PS) break
            if (c == "\"") text = text double_quoted()
            else if (c == "\047") text = text single_quoted()
            else if (PS && (next_is("@\047\n") || next_is("@\"\n"))) text = text here_string()
            else if (!PS && next_is("$\047") && match(substr(S, p), /^[$]\047([^\047\\]|\\.)*\047/)) { open = 1; p += RLENGTH }
            else if (!PS && next_is("$\"")) p++
            else if (c == (PS ? "`" : "\\")) { if (substr(S, p + 1, 1) != "\n") text = text substr(S, p + 1, 1); p += 2 }
            else if (c ~ /[$`(]/ || (PS && match(substr(S, p, 2), /^@[A-Za-z_({]/))) { if (next_is("@{")) { open = 1; p++ } else filled(p > start) }
            else if (!PS && c == "{" && match(substr(S, p, 40), /^[{][a-z_]+[}]/)) { text = text substr(S, p, RLENGTH); p += RLENGTH }
            else {
                # A pattern, a list in braces, a home folder.
                if (c ~ /[*?[{]/ || (c == "~" && p == start)) open = 1
                text = text curly(c)
                if (PS && c == "\342") curly(substr(S, p, 3))
                p++
            }
        }
        return text
    }
    # A word as a shell given it may read it: $\047...\047 is in the source alone.
    function as_given(text, source) { return source ~ /[$]\047/ ? text " " source : text }
    # Reads commands up to the closing character.
    function words(stop,    c, ch, rest, text, start, piping, first_here, saved_open, saved_several) {
        saved_open = open; saved_several = several
        first_here = heres
        c = new_command()
        while (p <= N) {
            ch = substr(S, p, 1)
            rest = substr(S, p, 200)
            if (ch == stop) break
            if (ch ~ /[ \t\r]/) p++
            else if (ch == (PS ? "`" : "\\") && substr(S, p + 1, 1) == "\n") p += 2
            else if (PS && next_is("<#")) { start = index(substr(S, p), "#>"); p = start ? p + start + 1 : N + 1 }
            else if (ch == "#") { while (p <= N && substr(S, p, 1) != "\n") p++ }
            else if (!PS && next_is("((")) { while (p <= N && !next_is("))")) p++; p += 2 }
            else if (match(rest, /^[0-9*&]?>>?[|]?(&[0-9-])?[ \t]*/)) {
                p += RLENGTH
                if (substr(rest, 1, RLENGTH) ~ />&[0-9-]/) continue
                start = p
                text = word(stop)
                if (text != "/dev/null" && tolower(substr(S, start, p - start)) != "$null") writes[c] = 1
                if (p == start) p++
            } else if (!PS && match(rest, /^<<<[ \t]*/)) {
                p += RLENGTH
                start = p
                text = word(stop)
                given[c] = given[c] as_given(text, substr(S, start, p - start)) "\n"
            } else if (!PS && match(rest, /^<<-?[ \t]*/)) {
                heres++
                here_tabs[heres] = rest ~ /^<<-/
                here_owner[heres] = c
                p += RLENGTH
                start = p
                text = word(stop)
                rest = substr(S, start, p - start)
                here_quoted[heres] = rest ~ /["\047\\]/
                # The shell fills nothing in here: "$x" ends at a line $x.
                if (open) { text = rest; gsub(/["\047\\]/, "", text) }
                here_end[heres] = text
            } else if (ch == "<") { if (substr(S, p + 1, 1) == "(") { p += 2; words(")") } else { p++; while (substr(S, p, 1) ~ /[ \t]/) p++; word(stop) } }
            else if (ch ~ /[;\n&|)]/ || (ch == "(" && !PS) || (PS && ch ~ /[{}]/)) {
                p++
                if (ch == "\n" && heres > first_here) here_bodies(first_here)
                # Still the same pipe after a line break or a bracket.
                piping = (piped[c] && !count[c]) || (ch == "|" && !next_is("|") && substr(S, p - 2, 1) != "|")
                if (ch == "|" && next_is("&")) p++
                c = new_command()
                if (piping) piped[c] = 1
            } else {
                start = p
                text = word(stop)
                if (p == start) { p++; continue }
                count[c]++
                W[c, count[c]] = text
                if (substr(S, start, p - start) ~ /[$]\047/) given[c] = given[c] substr(S, start, p - start) "\n"
                if (open) { X[c, count[c]] = substr(S, start, p - start); many[c, count[c]] = several }
            }
        }
        if (stop != "") { if (p > N) lost = 1; p++ }
        if (heres > first_here) here_bodies(first_here)
        open = saved_open; several = saved_several
    }
    # The bodies that begin after this line.
    function here_bodies(from,    i, at, line, body) {
        for (i = from + 1; i <= heres; i++) {
            body = ""
            while (1) {
                if (p > N) { lost = 1; break }
                at = index(substr(S, p), "\n")
                line = at ? substr(S, p, at - 1) : substr(S, p)
                p += at ? at : length(line) + 1
                sub(/\r$/, "", line)
                if (here_tabs[i]) sub(/^\t+/, "", line)
                if (line == here_end[i]) break
                body = body line "\n"
            }
            given[here_owner[i]] = given[here_owner[i]] body
            if (!here_quoted[i]) substitutions(body)
        }
        heres = from
    }

    # --- what the commands are ---

    function base(text) {
        sub(/^.*[\/\\]/, "", text)
        sub(/[.][Ee][Xx][Ee]$/, "", text)
        return tolower(text)
    }
    function is_shell(text) { return base(text) ~ /^((ba|z|da|k|a|fi)?sh|pwsh|powershell|cmd|eval|iex|invoke-expression)$/ }
    # A program that runs the command written after it.
    function runs_another(text) { return base(text) ~ /^(env|command|builtin|exec|nohup|sudo|winpty|timeout|nice|xargs|parallel)$/ }
    # The word that is run, past what may stand before it.
    function first_word(c,    i) {
        for (i = 1; i < count[c]; i++)
            if (W[c, i] !~ /^([A-Za-z_][A-Za-z_0-9]*[+]?=.*|if|then|elif|else|while|until|do|!|time|[{])$/) break
        return i
    }
    # command -v NAME... looks programs up and runs none.
    function looks_up(c, i) { return base(W[c, i]) == "command" && W[c, i + 1] ~ /^-p?[vV]/ }
    # The word of command c that is a shell it runs, or 0.
    function shell_in(c,    i, start) {
        start = first_word(c)
        if (is_shell(W[c, start])) return start
        for (i = start + 1; i <= count[c]; i++)
            if (is_shell(W[c, i]) && (runs_another(W[c, start]) || W[c, i + 1] ~ /^[-\/]/)) return i
        return 0
    }
    # Whether gh stands as a word in what follows word i of command c, or in
    # what it is given.
    function names_gh(c, i) {
        return (joined(c, i + 1) "\n" given[c]) ~ /(^|[^A-Za-z0-9_-])[gG][hH]([.][eE][xX][eE])?[^A-Za-z0-9_.\/-]/
    }
    # Whether a shell that command c runs is given a gh. How shells take their
    # options is not followed: any gh will do, and for a pipe into the shell any
    # that stands earlier on the line as something other than the command.
    function gh_for_shell(c,    i, start) {
        i = shell_in(c)
        if (!i) return 0
        if (names_gh(c, i)) return 1
        if (piped[c]) for (i = 1; i < c; i++) {
            start = first_word(i)
            # In PowerShell a string alone is what goes down the pipe.
            if (names_gh(i, PS && base(W[i, start]) != "gh" ? start - 1 : start)) return 1
        }
        return 0
    }
    # A command that writes no file and leaves the folder as it is.
    function harmless(c,    i, name) {
        if (writes[c]) return 0
        if (c in posting) return 1
        i = first_word(c)
        name = base(W[c, i])
        if (name == "git") return W[c, i + 1] ~ /^(status|rev-parse|push|fetch|add|commit)$/
        if (name == "gh") return W[c, i + 1] ~ /^(issue|pr|release|gist|discussion|label|api)$/ && joined(c, i) !~ / (checkout|co|download|clone) /
        return !count[c] || (i == count[c] && W[c, i] ~ /^[A-Za-z_][A-Za-z_0-9]*=/) ||
            name ~ /^(echo|printf|cat|ls|head|tail|wc|grep|rg|jq|test|\[|\[\[|\]|\]\]|true|false|sleep|date|cut|tr|if|else|fi|for|do|done|[}]|esac|write-host|write-output|get-content|get-childitem|select-object|select-string|out-null|out-string|convertfrom-json|test-path|start-sleep)$/
    }
    function joined(c, from,    i, text) {
        for (i = from; i <= count[c]; i++) text = text W[c, i] " "
        return text
    }

    # --- gh ---

    function refuse(what) { if (what != "") refused[what] = 1 }
    function send(text) { sent = sent text "\n" }
    function send_file(path) {
        if (path == "" || path == "-") { refuse("standard input"); return }
        if (PS && windows != "" && path ~ /^[\/\\]/) { refuse("the file " path " (name its drive)"); return }
        if (path !~ /^([\/\\]|[A-Za-z]:)/) path = cwd "/" path
        files[path] = 1
    }
    # The next word that is no flag; -R takes a value.
    function next_word(c, i) {
        while (i <= count[c] && !((c, i) in X) && W[c, i] ~ /^-/) i += W[c, i] ~ /^(-R|--repo)$/ ? 2 : 1
        return i
    }
    # Whether the gh at word i of command c posts. Its group and verb are left
    # in "family" and "verb", and in "g" and "v" where they stand.
    function posts(c, i,    j, text, method, fields, query, before, endpoint) {
        g = next_word(c, i + 1)
        v = 0
        verb = ""
        family = W[c, g]
        if (g > count[c]) return 0
        if ((c, g) in X) return 1
        if (family ~ /^(auth|browse|cache|codespace|completion|config|copilot|event|gpg-key|help|licenses|org|ruleset|run|search|secret|ssh-key|status|variable|version|attestation|alias|preview|skill|co|accessibility|actions|environment|exit-codes|formatting|mintty|reference|telemetry)$/) return 0
        if (family == "api") {
            for (j = g + 1; j <= count[c]; j++) {
                text = W[c, j]
                if (many[c, j]) fields = 1
                if (before ~ /^(-[HqtfFp]|--(header|jq|template|field|raw-field|input|cache|preview|hostname))$/) before = ""
                else { before = text; if (endpoint == "" && text !~ /^-/) endpoint = text }
                if (text ~ /^(-X|--method)$/) method = (c, j + 1) in X ? "?" : toupper(W[c, ++j])
                else if (text ~ /^--method=/) method = toupper(substr(text, 10))
                else if (text ~ /^-[A-Za-z]*X/) { method = toupper(text); sub(/^-[A-Z]*X=?/, "", method); if (method == "") method = "?" }
                else if (text ~ /^(--(field|raw-field|input)(=|$)|-[A-Za-z]*[fF])/) fields = 1
                if (text ~ /^query=[ \t\n]*(query|[{])/ && !((c, j) in X)) query = 1
            }
            # A GraphQL query that changes nothing.
            if (query && endpoint ~ /^\/?graphql$/ && joined(c, g) !~ /mutation/) return 0
            return method == "" ? fields : method !~ /^(GET|HEAD)$/
        }
        v = next_word(c, g + 1)
        if (v > count[c]) return 0
        if ((c, v) in X) return 1
        verb = W[c, v]
        if (family == "extension") return verb == "exec"
        if (family == "workflow") return verb !~ /^(list|ls|view|enable|disable)$/
        if (family == "agent-task") return verb !~ /^(list|ls|view)$/
        if (verb ~ /^(list|ls|status|view|delete|lock|unlock|pin|unpin|clone)$/) return 0
        return (family " " verb) !~ /^(issue transfer|pr (checks|diff|checkout|co|ready|update-branch)|release (download|delete-asset|verify|verify-asset)|repo (sync|set-default|archive|unarchive|gitignore|license|read-dir|read-file)|project (field-list|item-list|item-archive|item-delete|item-add|link|unlink|close|mark-template))$/
    }
    # Everything a posting command sends, or why that cannot be read.
    function post(c, i,    j, text, flag, at, positional, fields, given) {
        if (base(W[c, first_word(c)]) ~ /^(xargs|parallel)$/) refuse("the words xargs adds")
        if (!((c, g) in X) && family !~ /^(api|issue|pr|release|gist|discussion|label|project|repo|workflow|agent-task)$/) {
            refuse("gh " family ", which is no command of its own that this hook knows")
            return
        }
        for (j = i + 1; j <= count[c]; j++) if ((c, j) in X || W[c, j] == "--%") refuse(W[c, j] == "--%" ? "--%" : X[c, j])
        fields = family ~ /^(api|workflow)$/
        for (j = i + 1; j <= count[c]; j++) {
            if (j == g || j == v) continue
            text = W[c, j]
            flag = text
            at = text ~ /^--/ ? index(text, "=") : 0
            if (at) flag = substr(text, 1, at - 1)
            if (text ~ /^(-R|--repo)$/) { j++; continue }
            if (text ~ /^(-R|--repo=)/) continue
            if (flag ~ /^(-e|--editor)$/ || (family == "workflow" && flag == "--json")) refuse("what " flag " brings")
            # -dF FILE, -FFILE: which letters take a value is gh\047s to know.
            if (text ~ /^-[A-Za-z]*F/ && text != "-F") { refuse(text " (write -F and its value as words of their own)"); continue }
            if (flag ~ /^--(body-file|notes-file|input|recover|attach)$/ || (flag == "-F" && !fields) ||
                (family == "pr" && flag ~ /^(-T|--template)$/) || (family == "gist" && flag ~ /^(-a|--add)$/)) {
                text = at ? substr(text, at + 1) : W[c, ++j]
                if (flag == "--attach") { send(name_of(text)); sub(/#.*$/, "", text) }
                if (family == "gist") { send(name_of(text)); given = 1 }
                send_file(text)
            } else if (fields && flag ~ /^(-F|--field)$/) {
                text = at ? substr(text, at + 1) : W[c, ++j]
                if (text ~ /^[^=]*=@/) { sub(/^[^=]*=@/, "", text); send_file(text) } else send(text)
            } else if (family ~ /^(gist|release)$/ && text ~ /^(-[tndfr]|--(title|notes|target|discussion-category|notes-start-tag|desc|filename|remove))$/ && !(family == "release" && text == "-d")) send(W[c, ++j])
            else if (text !~ /^-./ && ((family == "gist" && verb != "rename") || (family == "release" && verb ~ /^(create|new|upload)$/)) && (++positional > 1 || verb ~ /^(create|new)$/ && family == "gist")) {
                given = 1
                send(name_of(text))
                if (family == "release") sub(/#.*$/, "", text)
                send_file(text)
            } else {
                send(text)
                # -tTITLE, -dtTITLE: the value alone too, for an expression that
                # asks for the start of a word.
                if (sub(/^-[A-Za-z]=?/, "", text)) { send(text); if (sub(/^[dfmprswy]*[A-Za-z]=?/, "", text)) send(text) }
            }
        }
        if (family == "gist" && verb ~ /^(create|new)$/ && !given) refuse("standard input")
    }
    function name_of(path) { sub(/^.*[\/\\]/, "", path); return path }

    { json = json $0 "\n" }
    END {
        escapes["b"] = "\b"; escapes["f"] = "\f"; escapes["n"] = "\n"
        escapes["r"] = "\r"; escapes["t"] = "\t"
        if (peek() != "{") exit
        value("root")
        if (tool !~ /^(Bash|PowerShell)$/) exit
        gsub(/\r\n/, "\n", command)
        if (command !~ /(^|[^A-Za-z0-9_-])[gG][hH]([.][eE][xX][eE])?["\047]?[ \t\\`]/) exit
        PS = tool == "PowerShell" || (cli == "codex" && windows != "")
        S = command; N = length(S); p = 1
        words("")
        for (c = 1; c <= nc; c++) {
            start = first_word(c)
            if (looks_up(c, start)) continue
            if (gh_for_shell(c)) { refuse("the gh given to another shell (run gh itself)"); continue }
            for (i = 1; i <= count[c]; i++) {
                if (base(W[c, i]) != "gh") continue
                if (!posts(c, i)) break
                # As an argument (apt install gh jq) it is a gh only with its words.
                if (i > start && !runs_another(W[c, start]) && family !~ /^(api|issue|pr|release|gist|discussion|label|project|repo|workflow)$/) break
                post(c, i)
                posting[c] = 1
                break
            }
        }
        for (c in posting) any = 1
        if (lost && (any || command ~ /[gG][hH]([.]exe)?["\047]?[ \t]+(issue|pr|release|gist|discussion)[ \t]+(create|comment|edit|close|review|merge|upload)/)) refuse("the command, whose quotes do not close")
        for (path in files) {
            for (c = 1; c <= nc; c++) if (!harmless(c)) {
                refuse("the file " path ", as " (writes[c] ? "a redirection" : "another command") " on the same line may change it or the folder")
                break
            }
            print "F" path
        }
        for (what in refused) { gsub(/\n/, " ", what); print "R" substr(what, 1, 200) }
        n = split(sent, lines, "\n")
        for (i = 1; i <= n; i++) if (lines[i] != "") print "T" lines[i]
    }'
}

refuse() {
    {
        echo 'gh-private: not run, since what is on GitHub is public for good (CONTRIBUTING.md, "Nothing private").'
        printf '%s\n' "$1"
    } >&2
    exit 2
}

met=$(read_command "$1") || refuse 'The hook could not read this command (.agents/hooks/gh-private.sh failed).'
[ -n "$met" ] || exit 0

newline='
'
unread=
set --
while IFS= read -r line; do
    case $line in
        R*) unread="$unread  ${line#R}$newline" ;;
        F*) if [ -f "${line#F}" ]; then set -- "$@" "${line#F}"; else unread="$unread  the file ${line#F}, which is not there yet$newline"; fi ;;
    esac
done <<MET
$met
MET

[ -z "$unread" ] || refuse "It posts something this hook cannot read:
${unread}Write the text to a file in one call. Then post it in the next with --body-file FILE
(--notes-file FILE; gh api: --input FILE or -F body=@FILE), alone on its line, with
the file's full path and everything else written out."

out=$(cd "$(dirname "$0")/../.." && printf '%s\n' "$met" | sed -n 's/^T//p' | sh scripts/check-private.sh --text - "$@" 2>&1) || refuse "$out"
exit 0
