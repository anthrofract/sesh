use super::Message;
use ratatui::crossterm::event::KeyCode;
use std::collections::HashMap;

pub struct CommandTree {
    root: Node,
}

#[derive(Default)]
struct Node {
    message: Option<Message>,
    children: HashMap<KeyCode, Node>,
}

impl CommandTree {
    pub fn new() -> Self {
        let mut tree = Self {
            root: Node::default(),
        };
        tree.bind(&[KeyCode::Enter], Message::Open);
        tree
    }

    fn bind(&mut self, keys: &[KeyCode], message: Message) {
        let node = keys.iter().fold(&mut self.root, |node, key| {
            node.children.entry(*key).or_default()
        });
        node.message = Some(message);
    }

    /// The message bound to `keys`, if any.
    pub fn message(&self, keys: &[KeyCode]) -> Option<Message> {
        keys.iter()
            .try_fold(&self.root, |node, key| node.children.get(key))?
            .message
    }
}
