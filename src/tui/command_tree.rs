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
        let n = KeyCode::Char('n');
        let s = KeyCode::Char('s');
        tree.bind("Commands", "Open", &[KeyCode::Enter], Some(Message::Open));
        tree.bind(
            "Commands",
            "Find and open (active)",
            &[KeyCode::Char('o')],
            Some(Message::Find {
                open: true,
                active: true,
            }),
        );
        tree.bind(
            "Commands",
            "Find and open",
            &[KeyCode::Char('O')],
            Some(Message::Find {
                open: true,
                active: false,
            }),
        );
        tree.bind(
            "Commands",
            "Refresh",
            &[KeyCode::Backspace],
            Some(Message::Refresh),
        );
        tree.bind("Commands", "New", &[n], None);
        tree.bind("New", "Random workspace", &[n, n], Some(Message::New));
        tree.bind(
            "New",
            "Named workspace",
            &[n, KeyCode::Char('N')],
            Some(Message::NewNamed),
        );
        tree.bind(
            "New",
            "Random workspace, start with prompt",
            &[n, s],
            Some(Message::NewStart),
        );
        tree.bind("Commands", "Clone", &[c], None);
        tree.bind(
            "Clone",
            "Repo with default name",
            &[c, c],
            Some(Message::Clone { named: false }),
        );
        tree.bind(
            "Clone",
            "Repo with custom name",
            &[c, KeyCode::Char('C')],
            Some(Message::Clone { named: true }),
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
        tree.bind("Commands", "Delete", &[d], None);
        tree.bind("Delete", "Sessions", &[d, d], Some(Message::DeleteSession));
        tree.bind(
            "Delete",
            "Sessions and workspaces",
            &[d, KeyCode::Char('D')],
            Some(Message::Delete),
        );
        tree
    }

    fn bind(&mut self, group: &str, description: &str, keys: &[KeyCode], message: Option<Message>) {
        let (last, prefix) = keys.split_last().expect("bindings have at least one key");
        let parent = prefix.iter().fold(&mut self.root, |node, key| {
            node.children.entry(*key).or_default()
        });
        let label = match last {
            KeyCode::Backspace => "Bksp".to_owned(),
            key => key.to_string(),
        };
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
