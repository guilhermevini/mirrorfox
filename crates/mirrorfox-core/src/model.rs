use serde::{Deserialize, Serialize};

/// A bookmark or folder. A node with `url == None` is a folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Node {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default)]
    pub children: Vec<Node>,
}

impl Node {
    pub fn folder(id: &str, title: &str, children: Vec<Node>) -> Self {
        Node {
            id: id.into(),
            title: title.into(),
            url: None,
            children,
        }
    }

    pub fn bookmark(id: &str, title: &str, url: &str) -> Self {
        Node {
            id: id.into(),
            title: title.into(),
            url: Some(url.into()),
            children: vec![],
        }
    }

    pub fn is_folder(&self) -> bool {
        self.url.is_none()
    }
}

/// An operation to apply to the Firefox tree, in order.
///
/// `id`s are Firefox ids. A `parent` is a Firefox id or a provisional
/// `new:<chrome id>` naming a node created by an earlier `Create`. In a
/// `Create`, `node` is shallow (no children) and `node.id` is the Chrome id, so
/// the applier can report the Chrome id -> Firefox id mapping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    Create {
        parent: String,
        index: usize,
        node: Node,
    },
    Update {
        id: String,
        title: String,
        url: Option<String>,
    },
    Move {
        id: String,
        parent: String,
        index: usize,
    },
    Remove {
        id: String,
    },
}
