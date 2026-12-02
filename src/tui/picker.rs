use fuzzy_matcher::{FuzzyMatcher, skim::SkimMatcherV2};
use std::cmp::Reverse;

/// Candidates filtered by the input's text. Matches are ordered from worst to best, so the best
/// match is drawn closest to the input line, and the best is selected.
pub struct Picker {
    candidates: Vec<Candidate>,
    pub matches: Vec<Match>,
    pub selected: usize,
}

pub struct Candidate {
    pub display: String,
    pub value: String,
}

pub struct Match {
    candidate: usize,
    /// Character positions in the candidate's display text that match the query.
    pub positions: Vec<usize>,
}

impl Picker {
    pub fn new(candidates: Vec<Candidate>) -> Self {
        let mut picker = Self {
            candidates,
            matches: Vec::new(),
            selected: 0,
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
                } else {
                    matcher.fuzzy_indices(&c.display, query)?
                };
                Some((
                    score,
                    Match {
                        candidate,
                        positions,
                    },
                ))
            })
            .collect();
        // Reversing a stable best-first sort keeps tied candidates in their original order upwards
        // from the input line.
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

    pub fn display(&self, m: &Match) -> &str {
        &self.candidates[m.candidate].display
    }

    pub fn selected_value(&self) -> Option<&str> {
        let m = self.matches.get(self.selected)?;
        Some(&self.candidates[m.candidate].value)
    }
}
