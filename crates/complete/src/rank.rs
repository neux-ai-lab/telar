//! Fuzzy scoring (nucleo-matcher), merging and dedup of provider batches.
use crate::provider::{Batch, Suggestion};
use nucleo_matcher::pattern::{Atom, AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use std::cell::RefCell;
use std::collections::HashMap;

pub const MAX_SUGGESTIONS: usize = 200;
const PREFIX_BONUS: i64 = 2_000;
const PREFIX_NOCASE_BONUS: i64 = 1_000;

thread_local! {
    static MATCHER: RefCell<Matcher> = RefCell::new(Matcher::new(Config::DEFAULT.match_paths()));
}

/// Scores `haystack` against a literal needle (no fzf syntax: shell tokens contain `^!$'`).
/// Returns the score and matched char indices; `None` if it does not match.
pub fn score(needle: &str, haystack: &str) -> Option<(i64, Vec<u32>)> {
    if needle.is_empty() {
        return Some((0, Vec::new()));
    }
    let atom = Atom::new(
        needle,
        CaseMatching::Smart,
        Normalization::Smart,
        AtomKind::Fuzzy,
        false,
    );
    MATCHER.with(|m| {
        let mut m = m.borrow_mut();
        let mut buf = Vec::new();
        let mut indices = Vec::new();
        let score = atom.indices(Utf32Str::new(haystack, &mut buf), &mut m, &mut indices)?;
        indices.sort_unstable();
        indices.dedup();
        let mut total = i64::from(score);
        if haystack.starts_with(needle) {
            total += PREFIX_BONUS;
        } else if haystack.to_lowercase().starts_with(&needle.to_lowercase()) {
            total += PREFIX_NOCASE_BONUS;
        }
        Some((total, indices))
    })
}

/// Multi-word fuzzy query (`new work` matches "New workspace"), for the command palette.
pub fn query_score(query: &str, haystack: &str) -> Option<u32> {
    let pattern = Pattern::new(
        query,
        CaseMatching::Ignore,
        Normalization::Smart,
        AtomKind::Fuzzy,
    );
    MATCHER.with(|m| {
        let mut buf = Vec::new();
        pattern.score(Utf32Str::new(haystack, &mut buf), &mut m.borrow_mut())
    })
}

/// Ranks all batches together. Candidates with the same range and replacement merge:
/// the best score wins and a missing description is filled from the other.
pub fn rank(batches: &[Batch], limit: usize) -> Vec<Suggestion> {
    let mut out: Vec<Suggestion> = Vec::new();
    let mut seen: HashMap<(usize, usize, String), usize> = HashMap::new();
    for batch in batches {
        for item in &batch.items {
            let haystack = item.filter.as_deref().unwrap_or(&item.display);
            let Some((fuzzy, mut indices)) = score(&batch.needle, haystack) else {
                continue;
            };
            if haystack != item.display {
                indices.clear();
            }
            let score = fuzzy + i64::from(batch.weight) + i64::from(item.boost);
            let key = (
                batch.replace.start,
                batch.replace.end,
                item.replacement.clone(),
            );
            if let Some(&i) = seen.get(&key) {
                let existing = &mut out[i];
                if score > existing.score {
                    let description = existing.candidate.description.take();
                    existing.candidate = item.clone();
                    existing.candidate.description =
                        existing.candidate.description.take().or(description);
                    existing.score = score;
                    existing.indices = indices;
                    existing.source = batch.source;
                } else if existing.candidate.description.is_none() {
                    existing.candidate.description = item.description.clone();
                }
                continue;
            }
            seen.insert(key, out.len());
            out.push(Suggestion {
                candidate: item.clone(),
                source: batch.source,
                replace: batch.replace.clone(),
                score,
                indices,
            });
        }
    }
    out.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.candidate.display.len().cmp(&b.candidate.display.len()))
            .then_with(|| a.candidate.display.cmp(&b.candidate.display))
    });
    out.truncate(limit);
    out
}

/// Orders sections by their best item, keeping the rank order inside each one,
/// so the flat list matches what the grouped menu shows.
pub fn group(items: Vec<Suggestion>) -> Vec<Suggestion> {
    let mut order: Vec<String> = Vec::new();
    for s in &items {
        if !order.iter().any(|g| g == s.group()) {
            order.push(s.group().to_string());
        }
    }
    if order.len() < 2 {
        return items;
    }
    let mut out = Vec::with_capacity(items.len());
    let mut rest = items;
    for g in &order {
        let (mut mine, other): (Vec<_>, Vec<_>) = rest.into_iter().partition(|s| s.group() == g);
        out.append(&mut mine);
        rest = other;
    }
    out
}

/// Longest common prefix of all replacements (Tab with several matches).
pub fn common_prefix(items: &[Suggestion]) -> Option<String> {
    let first = items.first()?;
    if items.iter().any(|s| s.replace != first.replace) {
        return None;
    }
    let mut prefix: &str = &first.candidate.replacement;
    for s in &items[1..] {
        let other = &s.candidate.replacement;
        let mut end = prefix
            .char_indices()
            .zip(other.chars())
            .take_while(|((_, a), b)| a == b)
            .last()
            .map(|((i, c), _)| i + c.len_utf8())
            .unwrap_or(0);
        while !prefix.is_char_boundary(end) {
            end -= 1;
        }
        prefix = &prefix[..end];
    }
    Some(prefix.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{Candidate, Kind};

    fn batch(source: &'static str, needle: &str, weight: i32, items: &[&str]) -> Batch {
        Batch {
            source,
            needle: needle.into(),
            replace: 0..needle.len(),
            items: items
                .iter()
                .map(|s| Candidate::new(*s, Kind::Argument))
                .collect(),
            weight,
        }
    }

    #[test]
    fn prefix_beats_fuzzy_and_filters_non_matches() {
        let ranked = rank(
            &[batch(
                "a",
                "ch",
                0,
                &["fetch", "checkout", "cherry-pick", "add"],
            )],
            10,
        );
        let names: Vec<_> = ranked
            .iter()
            .map(|s| s.candidate.display.as_str())
            .collect();
        assert_eq!(names, ["checkout", "cherry-pick", "fetch"]);
        assert_eq!(ranked[0].indices, vec![0, 1]);
    }

    #[test]
    fn dedup_keeps_best_and_merges_descriptions() {
        let mut a = batch("a", "x", 0, &["xy"]);
        a.items[0].description = Some("from a".into());
        let b = batch("b", "x", 50, &["xy"]);
        let ranked = rank(&[a, b], 10);
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].source, "b");
        assert_eq!(ranked[0].candidate.description.as_deref(), Some("from a"));
    }

    #[test]
    fn common_prefix_and_palette_query() {
        let ranked = rank(&[batch("a", "", 0, &["src/main.rs", "src/model.rs"])], 10);
        assert_eq!(common_prefix(&ranked).as_deref(), Some("src/m"));
        assert!(query_score("new work", "New workspace").is_some());
        assert!(query_score("zzz", "New workspace").is_none());
    }
}
