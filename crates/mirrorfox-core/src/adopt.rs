use std::collections::{HashMap, HashSet};

use crate::{IdMap, Node};

/// Synthetic id of the Chrome root as sent by the Chrome extension.
pub const CHROME_ROOT: &str = "root";
/// Synthetic ids of Chrome's top-level folders, named after Chrome's
/// `folderType`. The Chrome extension merges local and account-synced folders
/// of the same type under these ids, so the pairing doesn't depend on Chrome's
/// internal numeric ids.
pub const CHROME_BAR: &str = "bookmarks-bar";
pub const CHROME_OTHER: &str = "other";
pub const CHROME_MOBILE: &str = "mobile";

/// Chrome top-level ids -> Firefox top-level ids, plus the two roots.
pub fn root_pairs() -> IdMap {
    [
        (CHROME_ROOT, "root________"),
        (CHROME_BAR, "toolbar_____"),
        (CHROME_OTHER, "unfiled_____"),
        (CHROME_MOBILE, "mobile______"),
    ]
    .into_iter()
    .map(|(c, f)| (c.to_string(), f.to_string()))
    .collect()
}

/// First-run helper: pairs unmapped Chrome nodes with Firefox nodes that
/// already look the same (same URL for bookmarks, same title for folders,
/// within the same mapped parent), so an existing Firefox collection isn't
/// deleted and recreated. Returns how many pairs were added.
pub fn adopt(chrome: &Node, firefox: &Node, map: &mut IdMap) -> usize {
    let mut ff_by_id: HashMap<&str, &Node> = HashMap::new();
    index(firefox, &mut ff_by_id);
    let mut used: HashSet<String> = map.values().cloned().collect();
    let mut added = 0;
    walk(chrome, &ff_by_id, map, &mut used, &mut added);
    added
}

fn walk(chrome: &Node, ff: &HashMap<&str, &Node>, map: &mut IdMap, used: &mut HashSet<String>, added: &mut usize) {
    let Some(ff_parent) = map.get(&chrome.id).and_then(|id| ff.get(id.as_str())).copied() else {
        return;
    };
    for child in &chrome.children {
        if !map.contains_key(&child.id) {
            let hit = ff_parent.children.iter().find(|f| {
                !used.contains(&f.id) && f.url == child.url && (child.url.is_some() || f.title == child.title)
            });
            if let Some(f) = hit {
                map.insert(child.id.clone(), f.id.clone());
                used.insert(f.id.clone());
                *added += 1;
            }
        }
        walk(child, ff, map, used, added);
    }
}

fn index<'a>(n: &'a Node, out: &mut HashMap<&'a str, &'a Node>) {
    out.insert(&n.id, n);
    for c in &n.children {
        index(c, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{diff, Op};

    #[test]
    fn adopts_matching_nodes_so_nothing_is_recreated() {
        let chrome = Node::folder(
            CHROME_ROOT,
            "",
            vec![Node::folder(
                CHROME_BAR,
                "Bar",
                vec![
                    Node::folder("c10", "Work", vec![Node::bookmark("c11", "A", "https://a")]),
                    Node::bookmark("c12", "B", "https://b"),
                ],
            )],
        );
        let ff = Node::folder(
            "root________",
            "",
            vec![Node::folder(
                "toolbar_____",
                "Toolbar",
                vec![
                    Node::bookmark("fB", "B", "https://b"),
                    Node::folder("fW", "Work", vec![Node::bookmark("fA", "A", "https://a")]),
                ],
            )],
        );
        let mut map = root_pairs();
        assert_eq!(adopt(&chrome, &ff, &mut map), 3);
        // Only the order differs: one move, nothing created or removed.
        let ops = diff(&chrome, &ff, &map);
        assert_eq!(ops.len(), 1);
        assert!(matches!(ops[0], Op::Move { .. }));
    }
}
