use super::{Model, Panel, Screen};
use crate::{command::Runner, sesh::Sesh};
use anyhow::Result;
use ratatui::crossterm::event;
use std::time::Duration;

#[derive(Default)]
pub(super) struct Scroll {
    pub back: u16,
    pub height: u16,
}

impl Scroll {
    pub fn page(&mut self, up: bool) {
        self.back = if up {
            self.back.saturating_add(self.height)
        } else {
            self.back.saturating_sub(self.height)
        };
    }
}

impl Model {
    pub(super) fn act<T: Send>(
        &mut self,
        action: impl FnOnce(&mut Sesh, &Runner) -> Result<T> + Send,
    ) -> Result<T> {
        let screen = Screen::new(self);
        let mut scroll = Scroll::default();
        let (entries, result) = Runner::with_progress(
            |runner| action(&mut self.sesh, runner),
            Duration::from_millis(80),
            |entries| {
                // Don't replay keystrokes typed while a command was running
                while event::poll(Duration::ZERO)? {
                    event::read()?;
                }
                self.terminal.draw(|frame| {
                    screen.draw_commands(frame, &mut self.cursor, entries, &mut scroll);
                })
            },
        );
        self.panel = (!entries.is_empty()).then_some(Panel::Commands { entries, scroll });
        result
    }
}
