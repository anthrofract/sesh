use fuzzy_matcher::{FuzzyMatcher, skim::SkimMatcherV2};
use std::cmp::Reverse;

/// Candidates filtered by the input's text. Matches are ordered from worst to best, so the best
/// match is drawn closest to the input line.
pub struct Picker {
    candidates: Vec<Candidate>,
    pub matches: Vec<Match>,
    pub selected: usize,
    /// The display width that details are aligned after.
    pub detail_column: usize,
}

pub struct Candidate {
    pub display: String,
    pub value: String,
    /// Character offset of `value` within `display` when matches on it take priority
    pub primary_offset: Option<usize>,
    /// Secondary text shown after the display text, also matched by the query.
    pub detail: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    Text(i64),
    Primary(i64),
    Exact,
}

impl Candidate {
    fn score(&self, matcher: &SkimMatcherV2, query: &str) -> Option<(Rank, Vec<usize>)> {
        if query.is_empty() {
            return Some((Rank::Text(0), Vec::new()));
        }
        if let Some(offset) = self.primary_offset {
            if self.value == query {
                return Some((
                    Rank::Exact,
                    (offset..offset + query.chars().count()).collect(),
                ));
            }
            if let Some((score, mut positions)) = matcher.fuzzy_indices(&self.value, query) {
                for pos in &mut positions {
                    *pos += offset;
                }
                return Some((Rank::Primary(score), positions));
            }
        }
        let (score, positions) = match &self.detail {
            Some(detail) => matcher.fuzzy_indices(&format!("{} {detail}", self.display), query)?,
            None => matcher.fuzzy_indices(&self.display, query)?,
        };
        Some((Rank::Text(score), positions))
    }
}

pub struct Match {
    candidate: usize,
    positions: Vec<usize>,
    detail_offset: usize,
}

impl Match {
    pub fn matches_display(&self, index: usize) -> bool {
        self.positions.contains(&index)
    }

    pub fn matches_detail(&self, index: usize) -> bool {
        self.positions.contains(&(self.detail_offset + index))
    }
}

impl Picker {
    pub fn new(candidates: Vec<Candidate>) -> Self {
        let detail_column = candidates
            .iter()
            .map(|c| c.display.chars().count())
            .max()
            .unwrap_or(0);
        let mut picker = Self {
            candidates,
            matches: Vec::new(),
            selected: 0,
            detail_column,
        };
        picker.filter("");
        picker
    }

    pub fn filter(&mut self, query: &str) {
        let query = query.trim();
        let matcher = SkimMatcherV2::default();
        let mut scored: Vec<_> = self
            .candidates
            .iter()
            .enumerate()
            .filter_map(|(candidate, c)| {
                let (rank, positions) = c.score(&matcher, query)?;
                Some((
                    rank,
                    Match {
                        candidate,
                        positions,
                        detail_offset: c.display.chars().count() + 1,
                    },
                ))
            })
            .collect();
        // Reversing a stable sort keeps ties in list order, going up from the input line
        scored.sort_by_key(|(rank, _)| Reverse(*rank));
        self.matches = scored.into_iter().rev().map(|(_, m)| m).collect();
        self.selected = self.matches.len().saturating_sub(1);
    }

    pub fn select_previous(&mut self) {
        if !self.matches.is_empty() {
            self.selected = self
                .selected
                .checked_sub(1)
                .unwrap_or(self.matches.len() - 1);
        }
    }

    pub fn select_next(&mut self) {
        if !self.matches.is_empty() {
            self.selected = (self.selected + 1) % self.matches.len();
        }
    }

    pub fn candidate(&self, m: &Match) -> &Candidate {
        &self.candidates[m.candidate]
    }

    pub fn selected_value(&self) -> Option<&str> {
        let m = self.matches.get(self.selected)?;
        Some(&self.candidates[m.candidate].value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_names_outrank_checkouts_and_highlight_the_name_in_the_path() {
        let mut picker = Picker::new(vec![
            Candidate {
                display: "migration (configs)".into(),
                value: "migration".into(),
                primary_offset: Some(0),
                detail: None,
            },
            Candidate {
                display: "configs-refactor".into(),
                value: "configs-refactor".into(),
                primary_offset: Some(0),
                detail: None,
            },
            Candidate {
                display: "~/é/configs/configs".into(),
                value: "configs".into(),
                primary_offset: Some(12),
                detail: None,
            },
        ]);
        picker.filter("configs");
        assert_eq!(picker.selected_value(), Some("configs"));
        let selected = &picker.matches[picker.selected];
        assert!(selected.matches_display(12));
        assert!(!selected.matches_display(4));
        picker.select_previous();
        assert_eq!(picker.selected_value(), Some("configs-refactor"));
        picker.select_previous();
        assert_eq!(picker.selected_value(), Some("migration"));
        picker.filter("");
        assert_eq!(picker.selected_value(), Some("migration"));
    }
}
