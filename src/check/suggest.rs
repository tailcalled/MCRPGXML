//! "Did you mean" suggestions: the nearest candidate by edit distance (with transpositions, so
//! `heigth` is one edit from `height`).
//!
//! The same threshold also decides, for unknown attributes, tags and API members, whether a
//! name is a typo of something defined (an error) or an unfinished feature (a placeholder
//! warning).

/// Optimal string alignment distance: insertions, deletions, substitutions and adjacent
/// transpositions each cost one.
pub fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let (n, m) = (a.len(), b.len());
    let mut d = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=n {
        for j in 1..=m {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut v = (d[i - 1][j] + 1)
                .min(d[i][j - 1] + 1)
                .min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = v;
        }
    }
    d[n][m]
}

/// How many edits still count as a typo of a name this long.
fn threshold(len: usize) -> usize {
    match len {
        0..=2 => 0,
        3..=7 => 1,
        _ => 2,
    }
}

/// The nearest candidate within the typo threshold (ties: the first in candidate order, so
/// pass candidates in a deterministic order).
pub fn nearest<'c>(name: &str, candidates: impl IntoIterator<Item = &'c str>) -> Option<&'c str> {
    let limit = threshold(name.chars().count());
    let mut best: Option<(usize, &str)> = None;
    for c in candidates {
        if c == name {
            continue;
        }
        let d = distance(name, c);
        if d <= limit && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, c));
        }
    }
    best.map(|(_, c)| c)
}

/// `did you mean `x`?` if there is a near candidate.
pub fn did_you_mean<'c>(
    name: &str,
    candidates: impl IntoIterator<Item = &'c str>,
) -> Option<String> {
    nearest(name, candidates).map(|c| format!("did you mean `{c}`?"))
}

/// A short list for "allowed here" notes: the first `max` names, then "and N more".
pub fn list(names: &[String], max: usize) -> String {
    if names.is_empty() {
        return "(none)".into();
    }
    let shown: Vec<String> = names.iter().take(max).map(|n| format!("`{n}`")).collect();
    if names.len() > max {
        format!("{}, and {} more", shown.join(", "), names.len() - max)
    } else {
        shown.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distance_counts_transpositions_once() {
        assert_eq!(distance("heigth", "height"), 1);
        assert_eq!(distance("kitten", "sitting"), 3);
        assert_eq!(distance("", "abc"), 3);
        assert_eq!(distance("same", "same"), 0);
    }

    #[test]
    fn nearest_respects_the_threshold() {
        // Two edits only count for long names: `spacing` is not a typo of `facing`.
        assert_eq!(nearest("spacing", ["facing"]), None);
        assert_eq!(
            nearest("knockback_resistanse", ["knockback_resistance"]),
            Some("knockback_resistance")
        );
        let c = ["height", "lit", "weight"];
        assert_eq!(nearest("heigth", c), Some("height"));
        assert_eq!(nearest("lot", c), Some("lit"));
        assert_eq!(nearest("at", ["it"]), None); // two letters must match exactly
        assert_eq!(nearest("relief", c), None);
    }
}
