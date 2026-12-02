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

pub enum Lookup {
    Command(Message),
    Prefix(Vec<HelpGroup>),
    Unbound,
}

impl CommandTree {
    pub fn new() -> Self {
        let mut tree = Self {
            root: Node::default(),
        };
        let c = KeyCode::Char('c');
        let d = KeyCode::Char('d');
        tree.bind("Commands", "Open", &[KeyCode::Enter], Some(Message::Open));
        tree.bind(
            "Commands",
            "Refresh",
            &[KeyCode::Backspace],
            Some(Message::Refresh),
        );
        tree.bind("Commands", "Create", &[c], None);
        tree.bind(
            "Create",
            "Random workspace and session",
            &[c, c],
            Some(Message::Create),
        );
        tree.bind(
            "Create",
            "Named workspace and session",
            &[c, KeyCode::Char('C')],
            Some(Message::CreateNamed),
        );
        tree.bind("Commands", "Delete", &[d], None);
        tree.bind(
            "Delete",
            "Selected workspace and session",
            &[d, d],
            Some(Message::Delete),
        );
        tree
    }

    fn bind(&mut self, group: &str, description: &str, keys: &[KeyCode], message: Option<Message>) {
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
        parent.children.entry(*last).or_default().message = message;
    }

    pub fn lookup(&self, keys: &[KeyCode]) -> Lookup {
        match keys
            .iter()
            .try_fold(&self.root, |node, key| node.children.get(key))
        {
            None => Lookup::Unbound,
            Some(Node {
                message: Some(message),
                ..
            }) => Lookup::Command(*message),
            Some(node) => Lookup::Prefix(node.help.clone()),
        }
    }

    pub fn help(&self) -> &[HelpGroup] {
        &self.root.help
    }
}
