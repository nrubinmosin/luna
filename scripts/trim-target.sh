#!/usr/bin/env bash
# Holds a cargo target directory to a size: past it, the units used longest ago
# go first, until it fits. A unit is what cargo rebuilds as one piece, so it
# goes whole: <profile>/build/<package>/<hash> or an incremental folder, the
# profile under a target triple too. Nothing used in the last two days goes,
# however large the directory is: a warm build stays warm.
#
#   trim-target.sh DIR MAX_MIB [--list]
#
# A unit is renamed out of cargo's sight before it is removed, so a run cut off
# in between leaves cargo no half of one; the next run removes what was set aside.
#
# --list removes nothing and prints what would go: MiB, last use (seconds since
# 1970) and path, tab-separated. Everything else is on stderr, so a caller's
# stdout stays its own. Call it under the lock the builds of DIR take.
set -euo pipefail

usage='usage: trim-target.sh DIR MAX_MIB [--list]'
dir=${1:?$usage}
max=${2:?$usage}
mode=${3:-}
dir=${dir%/}
[ -n "$dir" ] && [ -d "$dir" ] || { echo "trim-target: no directory $1" >&2; exit 2; }
[[ $max =~ ^[0-9]+$ ]] && [[ $mode == '' || $mode == --list ]] || { echo "$usage" >&2; exit 2; }

[[ $mode == --list ]] || rm -rf -- "${dir:?}"/.trimmed-*

# The last use is a file's access time, which a volume keeps to the day
# (relatime): cargo reads a unit's fingerprint on every build that needs it.
recent=$(($(date +%s) - 2 * 86400))

# One walk gives both the size and the ages. A hard-linked file is counted once.
plan=$(find "$dir" -type f -printf '%A@\t%T@\t%k\t%i\t%P\n' | awk -F '\t' '
    {
        used = ($1 + 0 > $2 + 0) ? int($1) : int($2)
        size = ($4 in counted) ? 0 : $3
        counted[$4] = 1
        total += size
        n = split($5, part, "/")
        depth = 0
        for (i = 2; i <= 3 && i < n && !depth; i++) {
            if (part[i] == "build" && n > i + 2) depth = i + 2
            else if (part[i] == "incremental" && n > i + 1) depth = i + 1
        }
        if (!depth) next
        unit = part[1]
        for (i = 2; i <= depth; i++) unit = unit "/" part[i]
        kib[unit] += size
        if (used > last[unit]) last[unit] = used
    }
    END {
        printf "total\t%.0f\n", total
        for (unit in kib) printf "%.0f\t%.0f\t%s\n", last[unit], kib[unit], unit
    }')

total=$(awk -F '\t' '$1 == "total" { print $2 }' <<<"$plan")
limit=$((max * 1024))
((total > limit)) || exit 0

left=$total
count=0
freed=0
while IFS=$'\t' read -r used size unit; do
    ((left > limit && used < recent)) || break
    if [[ $mode == --list ]]; then
        printf '%d\t%d\t%s\n' $((size / 1024)) "$used" "$unit"
    else
        [ -d "$dir/$unit" ] && [ ! -L "$dir/$unit" ] || continue
        mv -- "${dir:?}/${unit:?}" "$dir/.trimmed-$$-$count"
        rm -rf -- "${dir:?}/.trimmed-$$-$count"
        # The package's folder, once its last unit is gone.
        rmdir "$(dirname "$dir/$unit")" 2>/dev/null || true
    fi
    left=$((left - size))
    freed=$((freed + size))
    count=$((count + 1))
done < <(grep -v '^total' <<<"$plan" | sort -n)

did=trimmed
[[ $mode == --list ]] && did='would trim'
echo "$dir: $((total / 1024)) MiB, over $max: $did $count units, $((freed / 1024)) MiB" >&2
if ((left > limit)); then
    echo "$dir: $((left / 1024)) MiB stay: the rest was used in the last two days, or is no unit" >&2
fi
