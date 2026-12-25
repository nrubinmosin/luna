#!/bin/sh
# Claude Code PreToolUse guard for path rewriting in Git Bash on Windows.
# LUNA_HOOK_UNAME substitutes for uname -s in the tests. With no answer from
# uname the command is judged as Git Bash's.
case ${LUNA_HOOK_UNAME:-$(uname -s 2>/dev/null)} in
    MINGW* | MSYS* | '') ;;
    *) exit 0 ;;
esac

# Read by the shell itself, so that what the command mentions is still known
# when a tool this leans on is not there.
input=
while IFS= read -r line || [ -n "$line" ]; do
    input="$input$line
"
done

# Read the JSON as data so neither shell code nor JSON escapes can be mistaken
# for another field. Only tool_name and tool_input.command affect the decision.
decision=$(printf '%s' "$input" | LC_ALL=C awk '
    function take(n,    head) {
        head = substr(json, 1, n)
        json = substr(json, n + 1)
        return head
    }
    function peek() {
        sub(/^[ \t\r\n]+/, "", json)
        return substr(json, 1, 1)
    }
    function string_value(    c, digits, i, n, raw, result) {
        if (!match(json, /^"([^"\\[:cntrl:]]|\\(["\\/bfnrt]|u[0-9a-fA-F][0-9a-fA-F][0-9a-fA-F][0-9a-fA-F]))*"/)) exit
        raw = take(RLENGTH)
        raw = substr(raw, 2, length(raw) - 2)
        while (match(raw, /\\/)) {
            result = result substr(raw, 1, RSTART - 1)
            c = substr(raw, RSTART + 1, 1)
            raw = substr(raw, RSTART + 2)
            if (c == "u") {
                digits = tolower(substr(raw, 1, 4))
                raw = substr(raw, 5)
                n = 0
                for (i = 1; i <= 4; i++)
                    n = n * 16 + index("0123456789abcdef", substr(digits, i, 1)) - 1
                # Only ASCII syntax matters to the command scan.
                c = n > 0 && n < 128 ? sprintf("%c", n) : "?"
            } else if (c in escapes) {
                c = escapes[c]
            }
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
            if (scope == "command") command = text
        } else if (match(json, /^(null|true|false|-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?)/)) take(RLENGTH)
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
                    if (scope == "root" && (key == "tool_name" || key == "tool_input"))
                        child = key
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

    function bind_volume(spec,    source, target) {
        if (spec ~ /^\/\//) return 0
        # Remove a Windows drive prefix before splitting source and target.
        sub(/^[a-zA-Z]:[/\\]/, "/", spec)
        if (!match(spec, /:/)) return 0
        source = substr(spec, 1, RSTART - 1)
        target = substr(spec, RSTART + 1)
        return target ~ /^([a-zA-Z]:)?[/\\]/ && (source ~ /[/\\]/ || source ~ /^[.$~\140]/)
    }
    function save_assignment(word, values,    eq, name) {
        eq = index(word, "=")
        name = substr(word, 1, eq - 1)
        if (name == "MSYS_NO_PATHCONV" || name == "MSYS2_ARG_CONV_EXCL")
            values[name] = substr(word, eq + 1)
    }
    function conversion_setting(name) {
        if (name in inline) return inline[name]
        if (exported[name]) return shell_values[name]
        return ""
    }
    function rewrites_mount(kind, spec, arg,    excluded, prefixes, count, i) {
        if (kind == "volume" && !bind_volume(spec)) return 0
        if (kind == "mount" && (tolower(spec) !~ /(^|,)type=bind(,|$)/ ||
                                tolower(spec) ~ /(^|,)(source|src)=\/\//)) return 0
        if (conversion_setting("MSYS_NO_PATHCONV") == "1") return 0
        excluded = conversion_setting("MSYS2_ARG_CONV_EXCL")
        if (excluded == "*") return 0
        count = split(excluded, prefixes, ";")
        for (i = 1; i <= count; i++)
            if (prefixes[i] != "" && index(arg, prefixes[i]) == 1) return 0
        return 1
    }
    # Whether something in the command could run a here-document\047s text: a
    # shell named anywhere (but to check syntax with -n), source, . or eval, or
    # a command that is make, a script\047s path or a variable. Then every body is read
    # as commands, as it is when a pipe leads out of a group.
    function note_runner(word) {
        if (shell_word && word != "-n") runs = 1
        shell_word = 0
        if (word ~ /(^|[\/\\])(r?ba|da|a|k|z)?sh(\.exe)?$/ || word ~ /^\$[{]?(BASH|SHELL|0)[}]?$/) shell_word = 1
        else if (word == "source" || word == "." || word == "eval") runs = 1
        else if (!has_command && word ~ /^(\.\.?|~)\/|\.sh$|^\$|(^|[\/\\])g?make(\.exe)?$/) runs = 1
    }
    function argument(word,    name, kind, spec) {
        note_runner(word)
        if (!has_command) {
            if (word ~ /^([}]|done|fi|esac)$/) closed = 1
            if (word ~ /^[a-zA-Z_][a-zA-Z_0-9]*=/) {
                save_assignment(word, inline)
            } else if (word ~ /^(if|while|until|then|do|else|elif|[{]|[}]|done|fi|esac|!|time)$/) {
                return 0
            } else if (word ~ /^(env|command|winpty|exec|sudo|nohup|--)$/) {
                wrapped = 1
            } else {
                shell_builtin = word
                docker = (tolower(word) ~ /(^|[\/\\])docker(\.exe)?$/)
                has_command = 1
            }
        } else if (!wrapped && shell_builtin == "export" && word ~ /^(MSYS_NO_PATHCONV|MSYS2_ARG_CONV_EXCL)(=|$)/) {
            name = word
            sub(/=.*/, "", name)
            if (index(word, "=")) save_assignment(word, shell_values)
            exported[name] = 1
        } else if (!wrapped && shell_builtin == "unset" && word ~ /^(MSYS_NO_PATHCONV|MSYS2_ARG_CONV_EXCL)$/) {
            delete shell_values[word]
            delete exported[word]
        } else if (docker) {
            kind = mount
            mount = ""
            if (kind != "") return rewrites_mount(kind, word, word)
            if (word == "-v" || word == "--volume") mount = "volume"
            else if (word == "--mount") mount = "mount"
            else if (word ~ /^--volume=/) return rewrites_mount("volume", substr(word, 10), word)
            else if (word ~ /^-v./) {
                spec = substr(word, word ~ /^-v=/ ? 4 : 3)
                return rewrites_mount("volume", spec, word)
            } else if (word ~ /^--mount=/) return rewrites_mount("mount", substr(word, 9), word)
            else if (word == "--") docker = 0
        }
        return 0
    }
    function end_command(    name) {
        # A standalone assignment can be exported later. A prefix on a
        # command lasts only as long as that command.
        for (name in inline) {
            if (!has_command && !wrapped) shell_values[name] = inline[name]
            delete inline[name]
        }
        has_command = docker = wrapped = 0
        mount = shell_builtin = ""
        if (shell_word) runs = 1
        shell_word = 0
    }

    # The word after << or <<-, without its quotes, taken off the text.
    function delimiter(    part, word) {
        sub(/^[ \t]+/, "", rest)
        while (match(rest, /^("([^"\\]|\\.)*"|\047[^\047]*\047|\\.|[^ \t\r\n;&|()<>"\047\\]+)/)) {
            part = substr(rest, 1, RLENGTH)
            rest = substr(rest, RLENGTH + 1)
            if (part ~ /^["\047]/) part = substr(part, 2, length(part) - 2)
            else if (part ~ /^\\/) part = substr(part, 2)
            word = word part
        }
        return word
    }
    # The text after the bodies of the line\047s here-documents. One with no
    # closing line is left to be read as commands: it may be a << of another
    # kind, as in arithmetic.
    function after_bodies(text,    i, left, n, line) {
        for (i = 1; i <= heredocs; i++) {
            left = text
            do {
                if (!length(left)) return text
                n = index(left, "\n")
                line = n ? substr(left, 1, n - 1) : left
                left = n ? substr(left, n + 1) : ""
                if (heredoc_tabs[i]) sub(/^\t+/, "", line)
            } while (line != heredoc_end[i])
            text = left
        }
        return text
    }

    # "$(cat <<\047END\047 ... END)", as a commit message is passed, is one word
    # whatever quotes its text holds. Sets body to that text and after to what
    # follows the word; nothing is set for any other shape.
    function message(text,    end, tabs, n, line, first) {
        if (!match(text, /^"\$\([ \t]*cat[ \t]+<<-?[ \t]*\047[^\047\n]+\047[ \t]*\n/)) return 0
        first = substr(text, 1, RLENGTH)
        text = substr(text, RLENGTH + 1)
        tabs = first ~ /<<-/
        end = first
        sub(/^[^\047]*\047/, "", end)
        sub(/\047.*$/, "", end)
        body = ""
        while (length(text)) {
            n = index(text, "\n")
            line = n ? substr(text, 1, n - 1) : text
            text = n ? substr(text, n + 1) : ""
            if (tabs) sub(/^\t+/, "", line)
            if (line == end) {
                if (!match(text, /^[ \t\n]*\)"/)) return 0
                after = substr(text, RLENGTH + 1)
                return 1
            }
            body = body line "\n"
        }
        return 0
    }

    # Inspect direct commands and their arguments without expanding variables
    # or running shell code. Keep quoted paths and simple substitutions whole.
    function unsafe(shell,    part, word, started, tabs, end) {
        while (length(shell)) {
            if (sub(/^\\\n/, "", shell)) continue
            if (!started && sub(/^#[^\n]*/, "", shell)) continue
            # A here-document is what a command reads, not a command, unless
            # something here could run it. <<< is a word, not one.
            if (shell ~ /^<</ && shell !~ /^<<</) {
                if (started && argument(word)) return 1
                word = ""
                started = 0
                rest = substr(shell, 3)
                tabs = sub(/^-/, "", rest)
                end = delimiter()
                shell = rest
                if (end != "") {
                    heredoc_end[++heredocs] = end
                    heredoc_tabs[heredocs] = tabs
                }
                continue
            }
            if (shell ~ /^[ \t\r\n;&|()]/) {
                if (started && argument(word) && !surveying) return 1
                word = ""
                started = 0
                if (shell ~ /^(\|\||&&)/) {
                    end_command()
                    closed = 0
                    shell = substr(shell, 3)
                    continue
                }
                # A pipe out of a group, or off a here-document\047s line.
                if (shell ~ /^\|/) {
                    if (closed) runs = 1
                    piped = 1
                } else if (shell ~ /^\)/) closed = 1
                else if (shell ~ /^[;\n]/) closed = 0
                if (shell ~ /^[\n;&|()]/) end_command()
                if (shell ~ /^\n/) {
                    shell = substr(shell, 2)
                    if (heredocs && piped) runs = 1
                    if (surveying || !runs) shell = after_bodies(shell)
                    heredocs = piped = 0
                } else shell = substr(shell, 2)
                continue
            }
            if (shell ~ /^"\$\(/ && (surveying || !runs) && message(shell)) {
                word = word body
                started = 1
                shell = after
                continue
            }
            if (!match(shell, /^(\$\([^()]*\)|\140[^\140]*\140|"([^"\\]|\\.)*"|\047[^\047]*\047|\\[^\n]|[^ \t\r\n;&|()<"\047\\$\140]+|<<<|<|[$])/)) return 0
            part = substr(shell, 1, RLENGTH)
            shell = substr(shell, RLENGTH + 1)
            if (part ~ /^["\047]/) part = substr(part, 2, length(part) - 2)
            else if (part ~ /^\\/) part = substr(part, 2)
            word = word part
            started = 1
        }
        return started && argument(word) && !surveying
    }
    # Read the command once for what could run a here-document, then for the
    # mounts.
    function blocked(shell) {
        surveying = 1
        unsafe(shell)
        end_command()
        surveying = 0
        heredocs = piped = closed = 0
        split("", inline)
        split("", shell_values)
        split("", exported)
        return unsafe(shell)
    }

    { json = json $0 "\n" }
    END {
        # Most tool calls never mention Docker. Allow JSON Unicode escapes
        # through this first filter since they can spell part of its name.
        if (tolower(json) !~ /docker|\\u00/) exit
        escapes["b"] = "\b"; escapes["f"] = "\f"; escapes["n"] = "\n"
        escapes["r"] = "\r"; escapes["t"] = "\t"
        if (peek() != "{") exit
        value("root")
        if (peek() == "" && tool == "Bash" && tolower(command) ~ /docker/ && blocked(command)) print "block"
    }
' 2>/dev/null)
status=$?

# awk is missing or failed: refuse whatever may be a Docker command, and only
# that, so that the rest of Bash still works. Only the command's own string
# counts, as the JSON writes it: not the folder it runs in or its description.
# Where there is no such string to find, the whole input does.
if [ "$status" -ne 0 ]; then
    command=$input
    case $input in
        *'"command"'*)
            rest=${input#*'"command"'}
            rest=${rest#*'"'}
            command=
            # It ends at the first quote that no backslash escapes, which is
            # one after an even number of them.
            while :; do
                part=${rest%%'"'*}
                command=$command$part
                [ "$part" != "$rest" ] || break
                rest=${rest#*'"'}
                slashes=${part##*[!\\]}
                [ $((${#slashes} % 2)) -eq 1 ] || break
                command=$command'"'
            done
            ;;
    esac
    case $command in
        *[Dd][Oo][Cc][Kk][Ee][Rr]* | *'\u00'[4-7]*)
            printf '%s\n' \
                "The Docker mount guard could not judge this command: awk is missing or failed (exit $status)." \
                'Run docker from pwsh (the PowerShell tool) instead. Bash still takes commands that do not mention docker.' >&2
            exit 2
            ;;
    esac
    exit 0
fi

if [ "$decision" = block ]; then
    printf '%s\n' \
        'Run Docker bind mounts from pwsh.' \
        "In Git Bash, prefix the command with MSYS_NO_PATHCONV=1 or MSYS2_ARG_CONV_EXCL='*' (or export either first) and give the host path with its drive letter." \
        'A host path beginning with // also skips conversion.' >&2
    exit 2
fi
