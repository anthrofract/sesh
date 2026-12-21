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
        let clone = KeyCode::Char('C');
        let c = KeyCode::Char('c');
        let d = KeyCode::Char('d');
        let f = KeyCode::Char('f');
        let n = KeyCode::Char('n');
        let s = KeyCode::Char('s');
        tree.bind("Commands", "Open", &[KeyCode::Enter], Some(Message::Open));
        tree.bind("Commands", "Clone", &[clone], None);
        tree.bind(
            "Clone",
            "Repo with default name",
            &[clone, clone],
            Some(Message::Clone { named: false }),
        );
        tree.bind(
            "Clone",
            "Repo with custom name",
            &[clone, c],
            Some(Message::Clone { named: true }),
        );
        tree.bind("Commands", "Checkout", &[c], None);
        tree.bind(
            "Checkout",
            "Repo on trunk",
            &[c, c],
            Some(Message::Checkout { on_target: false }),
        );
        tree.bind(
            "Checkout",
            "Repo on target",
            &[c, clone],
            Some(Message::Checkout { on_target: true }),
        );
        tree.bind("Commands", "Delete", &[d], None);
        tree.bind("Delete", "Session", &[d, d], Some(Message::DeleteSession));
        tree.bind(
            "Delete",
            "Drop repo from task",
            &[d, KeyCode::Char('r')],
            Some(Message::DropRepo),
        );
        tree.bind(
            "Delete",
            "Task or repo",
            &[d, KeyCode::Char('D')],
            Some(Message::Delete),
        );
        tree.bind("Commands", "Fetch", &[f], None);
        tree.bind("Fetch", "Default", &[f, f], Some(Message::Fetch));
        tree.bind("Commands", "New", &[n], None);
        tree.bind(
            "New",
            "Random named task",
            &[n, n],
            Some(Message::New {
                named: false,
                on_target: false,
            }),
        );
        tree.bind(
            "New",
            "Random named task on target",
            &[n, KeyCode::Char('N')],
            Some(Message::New {
                named: false,
                on_target: true,
            }),
        );
        tree.bind(
            "New",
            "Custom named task",
            &[n, c],
            Some(Message::New {
                named: true,
                on_target: false,
            }),
        );
        tree.bind(
            "New",
            "Custom named task on target",
            &[n, clone],
            Some(Message::New {
                named: true,
                on_target: true,
            }),
        );
        tree.bind(
            "New",
            "Random named empty task",
            &[n, KeyCode::Char('e')],
            Some(Message::NewEmpty { named: false }),
        );
        tree.bind(
            "New",
            "Custom named empty task",
            &[n, KeyCode::Char('E')],
            Some(Message::NewEmpty { named: true }),
        );
        tree.bind(
            "Commands",
            "Find and open",
            &[KeyCode::Char('o')],
            Some(Message::Find {
                open: true,
                active: false,
            }),
        );
        tree.bind(
            "Commands",
            "Find and open (active)",
            &[KeyCode::Char('O')],
            Some(Message::Find {
                open: true,
                active: true,
            }),
        );
        tree.bind("Commands", "Start", &[s], None);
        tree.bind(
            "Start",
            "Session with prompt",
            &[s, s],
            Some(Message::StartWithPrompt),
        );
        tree.bind(
            "Start",
            "Session",
            &[s, KeyCode::Char('S')],
            Some(Message::Start),
        );
        tree
    }

    fn bind(&mut self, group: &str, description: &str, keys: &[KeyCode], message: Option<Message>) {
        let (last, prefix) = keys.split_last().expect("bindings have at least one key");
        let parent = prefix.iter().fold(&mut self.root, |node, key| {
            node.children.entry(*key).or_default()
        });
        let label = last.to_string();
        let entry = (label, description.to_owned());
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
