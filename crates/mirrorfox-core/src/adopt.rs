use std::collections::{HashMap, HashSet};

use crate::{IdMap, Node};

/// Chrome top-level ids -> Firefox top-level ids, plus the two virtual roots.
pub fn root_pairs() -> IdMap {
    [
        ("0", "root________"),
        ("1", "toolbar_____"),
        ("2", "unfiled_____"),
        ("3", "mobile______"),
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
                !used.contains(&f.id)
                    && f.url == child.url
                    && (child.url.is_some() || f.title == child.title)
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
        let chrome = Node::folder("0", "", vec![Node::folder("1", "Bar", vec![
            Node::folder("c10", "Work", vec![Node::bookmark("c11", "A", "https://a")]),
            Node::bookmark("c12", "B", "https://b"),
        ])]);
        let ff = Node::folder("root________", "", vec![Node::folder("toolbar_____", "Toolbar", vec![
            Node::bookmark("fB", "B", "https://b"),
            Node::folder("fW", "Work", vec![Node::bookmark("fA", "A", "https://a")]),
        ])]);
        let mut map = root_pairs();
        assert_eq!(adopt(&chrome, &ff, &mut map), 3);
        let ops = diff(&chrome, &ff, &map);
        assert_eq!(ops, vec![Op::Move { id: "fW".into(), parent: "toolbar_____".into(), index: 0 }]);
    }
}
