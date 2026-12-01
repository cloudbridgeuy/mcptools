use std::ops::Range;

const MAX_CELLS: usize = 4_000_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Keep,
    Del,
    Add,
}

pub fn diff(before: &str, after: &str, context: usize) -> String {
    let old: Vec<&str> = before.lines().collect();
    let new: Vec<&str> = after.lines().collect();
    if old.len().saturating_mul(new.len()) > MAX_CELLS {
        return format!("diff too large: {} vs {} lines", old.len(), new.len());
    }
    let ops = edit_script(&old, &new);
    let hunks = hunk_ranges(&ops, context);
    hunks
        .into_iter()
        .map(|range| render(&ops, range))
        .collect::<Vec<_>>()
        .join("\n")
}

fn edit_script<'a>(old: &[&'a str], new: &[&'a str]) -> Vec<(Kind, &'a str)> {
    let (n, m) = (old.len(), new.len());
    let mut lcs = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if old[i] == new[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut ops = Vec::with_capacity(n + m);
    while i < n || j < m {
        if i < n && j < m && old[i] == new[j] {
            ops.push((Kind::Keep, old[i]));
            i += 1;
            j += 1;
        } else if i < n && (j == m || lcs[i + 1][j] >= lcs[i][j + 1]) {
            ops.push((Kind::Del, old[i]));
            i += 1;
        } else {
            ops.push((Kind::Add, new[j]));
            j += 1;
        }
    }
    ops
}

fn hunk_ranges(ops: &[(Kind, &str)], context: usize) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for (index, _) in ops
        .iter()
        .enumerate()
        .filter(|(_, (k, _))| *k != Kind::Keep)
    {
        let start = index.saturating_sub(context);
        let end = (index + context + 1).min(ops.len());
        match ranges.last_mut() {
            Some(last) if start <= last.end => last.end = last.end.max(end),
            _ => ranges.push(start..end),
        }
    }
    ranges
}

fn render(ops: &[(Kind, &str)], range: Range<usize>) -> String {
    let count =
        |slice: &[(Kind, &str)], skip: Kind| slice.iter().filter(|(k, _)| *k != skip).count();
    let before = &ops[..range.start];
    let slice = &ops[range];
    let (old_len, new_len) = (count(slice, Kind::Add), count(slice, Kind::Del));
    let start = |preceding: usize, len: usize| if len == 0 { preceding } else { preceding + 1 };
    let mut lines = vec![format!(
        "@@ -{},{} +{},{} @@",
        start(count(before, Kind::Add), old_len),
        old_len,
        start(count(before, Kind::Del), new_len),
        new_len
    )];
    lines.extend(slice.iter().map(|(kind, text)| match kind {
        Kind::Keep => format!(" {text}"),
        Kind::Del => format!("-{text}"),
        Kind::Add => format!("+{text}"),
    }));
    lines.join("\n")
}
