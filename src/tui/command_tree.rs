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
    help: Vec<HelpGroup>,
}

#[derive(Clone)]
pub struct HelpGroup {
    pub title: String,
    pub entries: Vec<(String, String)>,
}

impl CommandTree {
    pub fn new() -> Self {
        let mut tree = Self {
            root: Node::default(),
        };
        tree.bind("Commands", "Open", &[KeyCode::Enter], Message::Open);
        tree.bind(
            "Commands",
            "Refresh",
            &[KeyCode::Backspace],
            Message::Refresh,
        );
        tree
    }

    fn bind(&mut self, group: &str, description: &str, keys: &[KeyCode], message: Message) {
        let (last, prefix) = keys.split_last().expect("bindings have at least one key");
        let parent = prefix.iter().fold(&mut self.root, |node, key| {
            node.children.entry(*key).or_default()
        });
        let entry = (last.to_string(), description.to_owned());
        match parent.help.iter_mut().find(|help| help.title == group) {
            Some(help) => help.entries.push(entry),
            None => parent.help.push(HelpGroup {
                title: group.to_owned(),
                entries: vec![entry],
            }),
        }
        parent.children.entry(*last).or_default().message = Some(message);
    }

    pub fn message(&self, keys: &[KeyCode]) -> Option<Message> {
        keys.iter()
            .try_fold(&self.root, |node, key| node.children.get(key))?
            .message
    }

    pub fn help(&self) -> &[HelpGroup] {
        &self.root.help
    }
}
