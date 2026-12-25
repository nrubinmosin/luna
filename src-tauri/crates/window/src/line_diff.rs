//! What changed between two texts, line by line: for a script to approve in
//! Library and for an edit in its Review (library/exchange/host.rs in
//! luna_lib).

use std::collections::HashMap;
use std::ops::Range;

/// Steps a comparison may take. Past it what it has not told apart is one
/// change, whole on both sides: that shows more than changed, never less.
pub const STEPS: usize = 4_000_000;

/// Lines that go (`old`) and lines that come in their place (`new`), each by
/// number; one of the two may be empty. All between two changes is the same on
/// both sides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub old: Range<usize>,
    pub new: Range<usize>,
}

/// The changes that make `old` into `new`, in order, as few lines of them as
/// can be (Myers). Takes the steps it needs out of `steps`, which several
/// comparisons may share.
pub fn changes(old: &[&str], new: &[&str], steps: &mut usize) -> Vec<Change> {
    let head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let tail = old[head..].iter().rev().zip(new[head..].iter().rev()).take_while(|(a, b)| a == b).count();
    let (old, new) = (&old[head..old.len() - tail], &new[head..new.len() - tail]);
    if old.is_empty() && new.is_empty() {
        return vec![];
    }
    // A line is a number from here on: long ones would cost a step each time.
    let mut numbers = HashMap::new();
    let mut number = |lines: &[&str]| -> Vec<u32> {
        let mut of = |line: &str| {
            let next = numbers.len() as u32;
            *numbers.entry(line.to_owned()).or_insert(next)
        };
        lines.iter().map(|line| of(line)).collect()
    };
    let (a, b) = (number(old), number(new));
    let same = same_runs(&a, &b, steps).unwrap_or_default();
    let mut out = Vec::new();
    let mut at = (0, 0);
    for (x, y, len) in same.into_iter().chain([(a.len(), b.len(), 0)]) {
        if at != (x, y) {
            out.push(Change { old: head + at.0..head + x, new: head + at.1..head + y });
        }
        at = (x + len, y + len);
    }
    out
}

/// The runs of lines that stay, each as where it begins on both sides and how
/// long it is. None: the steps ran out.
fn same_runs(a: &[u32], b: &[u32], steps: &mut usize) -> Option<Vec<(usize, usize, usize)>> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    // How far down `a` a path gets on each diagonal `k` (x - y), after each
    // count of changed lines: `rounds[d]` has those of k = -d, -d + 2 .. d.
    let mut rounds: Vec<Vec<isize>> = Vec::new();
    let at = |round: &[isize], d: isize, k: isize| round[((k + d) / 2) as usize];
    // Whether the path on `k` comes by a line of `b`, and from how far down.
    let before = |round: &[isize], d: isize, k: isize| {
        let down = k == -d || k != d && at(round, d - 1, k - 1) < at(round, d - 1, k + 1);
        (down, at(round, d - 1, if down { k + 1 } else { k - 1 }))
    };
    let changed = 'found: {
        for d in 0..=n + m {
            let mut round = Vec::with_capacity(d as usize + 1);
            for k in (-d..=d).step_by(2) {
                let mut x = match rounds.last() {
                    None => 0,
                    Some(last) => {
                        let (down, x) = before(last, d, k);
                        if down { x } else { x + 1 }
                    }
                };
                let from = x;
                while x < n && x - k < m && a[x as usize] == b[(x - k) as usize] {
                    x += 1;
                }
                *steps = steps.checked_sub((x - from) as usize + 1)?;
                round.push(x);
                if x >= n && x - k >= m {
                    rounds.push(round);
                    break 'found d;
                }
            }
            rounds.push(round);
        }
        unreachable!("every line changed is a path");
    };
    let mut runs = Vec::new();
    let mut x = n;
    let mut k = n - m;
    for d in (0..=changed).rev() {
        let start = if d == 0 {
            0
        } else {
            let (down, from) = before(&rounds[d as usize - 1], d, k);
            if down { from } else { from + 1 }
        };
        if x > start {
            runs.push((start as usize, (start - k) as usize, (x - start) as usize));
        }
        if d > 0 {
            let (down, from) = before(&rounds[d as usize - 1], d, k);
            (x, k) = (from, if down { k + 1 } else { k - 1 });
        }
    }
    runs.reverse();
    Some(runs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(old: &str, new: &str, steps: usize) -> Vec<Change> {
        let (old, new): (Vec<_>, Vec<_>) = (old.chars().map(String::from).collect(), new.chars().map(String::from).collect());
        let line = |lines: &[String]| -> Vec<&'static str> { lines.iter().map(|l| &*Box::leak(l.clone().into_boxed_str())).collect() };
        let (old, new) = (line(&old), line(&new));
        let mut left = steps;
        let changes = changes(&old, &new, &mut left);
        // What it says, done to the old text, gives the new one.
        let (mut made, mut at) = (Vec::<&str>::new(), 0);
        for change in &changes {
            assert!(!change.old.is_empty() || !change.new.is_empty(), "{changes:?}");
            made.extend(&old[at..change.old.start]);
            assert_eq!(made.len(), change.new.start, "{changes:?}");
            made.extend(&new[change.new.clone()]);
            at = change.old.end;
        }
        made.extend(&old[at..]);
        assert_eq!(made, new, "{changes:?}");
        changes
    }

    #[test]
    fn each_change_stands_by_itself() {
        let of = |changes: Vec<Change>| changes.into_iter().map(|c| (c.old, c.new)).collect::<Vec<_>>();
        assert_eq!(of(told("abcdef", "abcdef", STEPS)), []);
        assert_eq!(of(told("", "ab", STEPS)), [(0..0, 0..2)]);
        assert_eq!(of(told("ab", "", STEPS)), [(0..2, 0..0)]);
        assert_eq!(of(told("abcdefgh", "aXcdefYh", STEPS)), [(1..2, 1..2), (6..7, 6..7)]);
        assert_eq!(of(told("abcdef", "bcdefX", STEPS)), [(0..1, 0..0), (6..6, 5..6)], "at both ends");
        assert_eq!(of(told("Mabcdef", "abcdMef", STEPS)), [(0..1, 0..0), (5..5, 4..5)], "a line that moved");
        assert_eq!(of(told("abcdefgh", "aXcdefYh", 3)), [(1..7, 1..7)], "out of steps: more, never less");
    }

    #[test]
    fn what_it_says_makes_the_new_text_of_the_old() {
        // Every text of three letters up to five lines long, onto each other.
        let mut texts = vec![String::new()];
        let mut from = 0;
        for _ in 0..5 {
            let to = texts.len();
            for i in from..to {
                texts.extend(["a", "b", "c"].map(|c| format!("{}{c}", texts[i])));
            }
            from = to;
        }
        for old in &texts {
            for new in texts.iter().step_by(7) {
                told(old, new, STEPS);
            }
        }
    }

    #[test]
    fn a_large_text_costs_no_more_than_its_bound() {
        let old: Vec<_> = (0..20_000).map(|n| format!("old {n}")).collect();
        let mut few = old.clone();
        few[5].push('!');
        few[19_990].push('!');
        let new: Vec<_> = (0..20_000).map(|n| format!("new {n}")).collect();
        let lines = |text: &[String]| -> Vec<&'static str> { text.iter().map(|l| &*Box::leak(l.clone().into_boxed_str())).collect() };
        let (old, few, new) = (lines(&old), lines(&few), lines(&new));
        let mut steps = STEPS;
        assert_eq!(changes(&old, &few, &mut steps).len(), 2, "few changes are found in a long text");
        assert!(steps > STEPS / 2);
        assert_eq!(changes(&old, &new, &mut steps), [Change { old: 0..20_000, new: 0..20_000 }]);
    }
}
