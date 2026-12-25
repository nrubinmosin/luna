#!/bin/sh
# trim-target.sh on a made-up target directory: what goes, in what order, and
# what never does. Run: sh scripts/trim-target.test.sh
set -eu
cd "$(dirname "$0")/.."
trim=$PWD/scripts/trim-target.sh
mkdir -p test-build
scratch=$(mktemp -d "$PWD/test-build/trim-target-XXXXXX")
trap 'rm -rf -- "${scratch:?}"' EXIT
target=$scratch/target
now=$(date +%s)

# The walk is made up, so that the ages are: Windows gives a new file a fresh
# access time as the virus scanner reads it. What the walk names is on disk.
export ROWS="$scratch/rows"
mkdir "$scratch/bin"
printf '#!/bin/sh\ncat "$ROWS"\n' >"$scratch/bin/find"
chmod +x "$scratch/bin/find"

# One file of 1 MiB at a path, written and last read so many days ago.
made() {
    mkdir -p "$(dirname "$target/$1")"
    : >"$target/$1"
    inode=$((inode + 1))
    printf '%s.5\t%s.5\t1024\t%s\t%s\n' $((now - $3 * 86400)) $((now - $2 * 86400)) "${4:-$inode}" "$1" >>"$ROWS"
}
fill() {
    rm -rf -- "${target:?}"
    : >"$ROWS"
    inode=0
    made debug/build/old/1111/out/lib.rlib 30 30
    made debug/build/older/2222/out/lib.rlib 40 40
    made debug/incremental/crate-3333/s-1/query.bin 20 20
    made x86_64-unknown-linux-gnu/shots/build/cross/4444/out/lib.rlib 10 10
    made debug/build/fresh/5555/out/lib.rlib 0 0
    # Written long ago and read yesterday: in use.
    made debug/build/read/6666/out/lib.rlib 60 1
    made debug/luna 90 90
    # A second name of the first file, so no more bytes.
    made debug/examples/lib.rlib 30 30 1
}
there() { [ -e "$target/$1" ] || { echo "trim-target removed $1" >&2; exit 1; }; }
gone() { [ ! -e "$target/$1" ] || { echo "trim-target kept $1" >&2; exit 1; }; }
run() { PATH="$scratch/bin:$PATH" bash "$trim" "$@"; }

fill
said=$(run "$target" 7 2>&1)
[ -z "$said" ] || { echo "at the size it should say nothing: $said" >&2; exit 1; }
there debug/build/older/2222

# Seven MiB held to five: the two used longest ago go, and no more.
listed=$(run "$target" 5 --list 2>/dev/null | cut -f1,3)
expected=$(printf '1\tdebug/build/older/2222\n1\tdebug/build/old/1111')
[ "$listed" = "$expected" ] || { echo "listed: $listed" >&2; exit 1; }
there debug/build/older/2222
out=$(run "$target" 5 2>"$scratch/said")
[ -z "$out" ] || { echo "stdout is the caller's: $out" >&2; exit 1; }
grep -q 'trimmed 2 units' "$scratch/said" || { cat "$scratch/said" >&2; exit 1; }
gone debug/build/older/2222
gone debug/build/old/1111
there debug/incremental/crate-3333
there x86_64-unknown-linux-gnu/shots/build/cross/4444

# No size takes what was used in the last two days, or what is no unit.
fill
run "$target" 0 2>"$scratch/said"
grep -q ' 3 MiB stay' "$scratch/said" || { cat "$scratch/said" >&2; exit 1; }
gone debug/incremental/crate-3333
gone x86_64-unknown-linux-gnu/shots/build/cross/4444
there debug/build/fresh/5555
there debug/build/read/6666
there debug/luna

# A run cut off after it set a unit aside: a listing leaves it, the next run
# takes it, and what goes now leaves nothing aside.
fill
mkdir -p "$target/.trimmed-1-0/out"
run "$target" 100 --list
there .trimmed-1-0
run "$target" 100
gone .trimmed-1-0
run "$target" 5 2>/dev/null
left=$(ls -A "$target" | grep -c trimmed || true)
[ "$left" = 0 ] || { echo "set aside and not removed: $left" >&2; exit 1; }

# The real walk, on files made now: counted, and none old enough to go.
head -c 65536 /dev/zero >"$target/debug/build/fresh/5555/out/lib.rlib"
said=$(bash "$trim" "$target" 0 2>&1)
case $said in
    *'MiB stay'*) ;;
    *) echo "the real walk: $said" >&2; exit 1 ;;
esac
there debug/build/fresh/5555

if bash "$trim" "$scratch/nowhere" 1 2>/dev/null; then
    echo "a directory that is not there should fail" >&2
    exit 1
fi
echo 'trim-target tests passed'
