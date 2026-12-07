//! Messages exchanged between the browser extensions and the Mirrorfox app.
//! Transport: native messaging (browser <-> host), newline-delimited JSON over
//! a Unix socket (host <-> app). The payload is the same JSON in both hops.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::{Node, Op};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Browser {
    Chrome,
    Firefox,
}

/// Extension -> app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToApp {
    /// First message on every connection.
    Hello {
        browser: Browser,
    },
    /// Full bookmark tree snapshot. Chrome sends a synthetic root whose
    /// children are named after `folderType` (see `CHROME_BAR` etc.); Firefox
    /// sends its real tree.
    Tree {
        root: Node,
    },
    /// Bookmarks changed in the browser; the app runs a sync cycle. From
    /// Firefox it means the mirror was edited by hand.
    Changed,
    /// Result of an `Apply`: Chrome id -> Firefox id for every node that was
    /// created, plus a description of each op that failed.
    Applied {
        created: HashMap<String, String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        failed: Vec<String>,
    },
    Error {
        message: String,
    },
}

/// App -> extension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToBrowser {
    RequestTree,
    /// Firefox only: apply these ops in order (see [`Op`] for provisional ids).
    Apply {
        ops: Vec<Op>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_format_is_stable() {
        let m = ToApp::Hello {
            browser: Browser::Chrome,
        };
        assert_eq!(
            serde_json::to_string(&m).unwrap(),
            r#"{"type":"hello","browser":"chrome"}"#
        );
        let m: ToBrowser = serde_json::from_str(r#"{"type":"request_tree"}"#).unwrap();
        assert_eq!(m, ToBrowser::RequestTree);
    }
}
