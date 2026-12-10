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
    /// Secondary text shown after the display text, also matched by the query.
    pub detail: Option<String>,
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
        let mut scored: Vec<(i64, Match)> = self
            .candidates
            .iter()
            .enumerate()
            .filter_map(|(candidate, c)| {
                let (score, positions) = if query.is_empty() {
                    (0, Vec::new())
                } else if let Some(detail) = &c.detail {
                    matcher.fuzzy_indices(&format!("{} {detail}", c.display), query)?
                } else {
                    matcher.fuzzy_indices(&c.display, query)?
                };
                Some((
                    score,
                    Match {
                        candidate,
                        positions,
                        detail_offset: c.display.chars().count() + 1,
                    },
                ))
            })
            .collect();
        // Reversing a stable sort keeps ties in list order, going up from the input line
        scored.sort_by_key(|(score, _)| Reverse(*score));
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
