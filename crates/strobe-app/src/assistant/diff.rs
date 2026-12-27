// ============================================================================
// Module:       strobe_app::assistant::diff
// Description:  A proposed file change as lines a person can read: what was
//               removed and added, with a little context around it.
//
// Dependencies: std only
// ============================================================================

//! The line diff the chat panel draws (D1360).
//!
//! Lines are compared whole, without their `\r`. The common start and end are
//! set aside first, so a reply's few edits in a long shader cost little; what
//! is left is matched by the longest common subsequence, or, past
//! [`LARGEST`] cells, shown as removed and added.

/// What a line of a [`hunks`] result is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// In both, shown as context.
    Same,
    /// Only in the new text.
    Added,
    /// Only in the old text.
    Removed,
    /// Unchanged lines left out here.
    Gap,
}

/// One line of the diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// What it is.
    pub kind: Kind,
    /// Its number, from 1: in the new text, or the old one when removed.
    /// Zero for a gap.
    pub number: usize,
    /// Its text.
    pub text: String,
}

/// The unchanged lines kept on each side of a change.
pub const CONTEXT: usize = 2;

/// The most cells of the matching table.
const LARGEST: usize = 4_000_000;

/// The lines of `new` against `old`: the changes, each with [`CONTEXT`] lines
/// around it, and a [`Kind::Gap`] where lines between them are left out.
pub fn hunks(old: &str, new: &str) -> Vec<Line> {
    let old: Vec<&str> = old.lines().collect();
    let new: Vec<&str> = new.lines().collect();
    let all = compare(&old, &new);
    let mut keep = vec![false; all.len()];
    for (index, line) in all.iter().enumerate() {
        if line.kind != Kind::Same {
            let from = index.saturating_sub(CONTEXT);
            for slot in keep.iter_mut().skip(from).take(index + CONTEXT + 1 - from) {
                *slot = true;
            }
        }
    }
    let mut out = Vec::new();
    let mut skipped = false;
    for (line, keep) in all.into_iter().zip(keep) {
        if keep {
            if skipped {
                out.push(Line {
                    kind: Kind::Gap,
                    number: 0,
                    text: String::new(),
                });
                skipped = false;
            }
            out.push(line);
        } else {
            skipped = true;
        }
    }
    out
}

/// Every line of both texts, in order, each marked.
fn compare(old: &[&str], new: &[&str]) -> Vec<Line> {
    let start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let end = old
        .iter()
        .skip(start)
        .rev()
        .zip(new.iter().skip(start).rev())
        .take_while(|(a, b)| a == b)
        .count();
    let a = old.get(start..old.len() - end).unwrap_or_default();
    let b = new.get(start..new.len() - end).unwrap_or_default();

    let mut out = Vec::new();
    let same = |at: usize, text: &str| Line {
        kind: Kind::Same,
        number: at + 1,
        text: text.to_owned(),
    };
    out.extend(new.iter().take(start).enumerate().map(|(i, t)| same(i, t)));
    let mut removed = start;
    let mut added = start;
    for kind in middle(a, b) {
        match kind {
            Kind::Removed => {
                out.push(Line {
                    kind,
                    number: removed + 1,
                    text: old.get(removed).copied().unwrap_or_default().to_owned(),
                });
                removed += 1;
            }
            Kind::Added => {
                out.push(Line {
                    kind,
                    number: added + 1,
                    text: new.get(added).copied().unwrap_or_default().to_owned(),
                });
                added += 1;
            }
            Kind::Same | Kind::Gap => {
                out.push(same(added, new.get(added).copied().unwrap_or_default()));
                removed += 1;
                added += 1;
            }
        }
    }
    let tail = new.len() - end;
    out.extend(new.iter().enumerate().skip(tail).map(|(i, t)| same(i, t)));
    out
}

/// The steps that turn `a` into `b`.
fn middle(a: &[&str], b: &[&str]) -> Vec<Kind> {
    let replaced = || {
        let mut steps = vec![Kind::Removed; a.len()];
        steps.extend(std::iter::repeat_n(Kind::Added, b.len()));
        steps
    };
    let width = b.len() + 1;
    let Some(cells) = (a.len() + 1)
        .checked_mul(width)
        .filter(|cells| *cells <= LARGEST)
    else {
        return replaced();
    };
    // table[i][j]: the longest common subsequence of a[i..] and b[j..].
    let mut table = vec![0_u32; cells];
    let at = |table: &[u32], i: usize, j: usize| table.get(i * width + j).copied().unwrap_or(0);
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            let value = if a.get(i) == b.get(j) {
                at(&table, i + 1, j + 1) + 1
            } else {
                at(&table, i + 1, j).max(at(&table, i, j + 1))
            };
            if let Some(cell) = table.get_mut(i * width + j) {
                *cell = value;
            }
        }
    }
    let mut steps = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a.get(i) == b.get(j) {
            steps.push(Kind::Same);
            i += 1;
            j += 1;
        } else if i < a.len() && (j == b.len() || at(&table, i + 1, j) >= at(&table, i, j + 1)) {
            steps.push(Kind::Removed);
            i += 1;
        } else {
            steps.push(Kind::Added);
            j += 1;
        }
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(old: &str, new: &str) -> Vec<(Kind, usize, String)> {
        hunks(old, new)
            .into_iter()
            .map(|line| (line.kind, line.number, line.text))
            .collect()
    }

    #[test]
    fn a_change_has_two_lines_of_context_and_a_gap_between_far_ones() {
        let old = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n";
        let new = "1\nTWO\n3\n4\n5\n6\n7\n8\n9\n10\nELEVEN\n";
        let got = shown(old, new);
        let marks: Vec<(Kind, usize)> = got.iter().map(|(k, n, _)| (*k, *n)).collect();
        assert_eq!(
            marks,
            [
                (Kind::Same, 1),
                (Kind::Removed, 2),
                (Kind::Added, 2),
                (Kind::Same, 3),
                (Kind::Same, 4),
                (Kind::Gap, 0),
                (Kind::Same, 9),
                (Kind::Same, 10),
                (Kind::Added, 11),
            ],
            "{got:?}"
        );
    }

    #[test]
    fn deleted_and_inserted_lines_are_numbered_in_their_own_text() {
        let got = shown("a\nb\nc\n", "a\nc\n");
        assert!(got.contains(&(Kind::Removed, 2, "b".to_owned())), "{got:?}");
        assert!(shown("a\n", "a\n").is_empty(), "nothing changed");
        assert_eq!(
            shown("", "x\n"),
            [(Kind::Added, 1, "x".to_owned())],
            "into an empty file"
        );
    }
}
