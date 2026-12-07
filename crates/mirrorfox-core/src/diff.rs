use std::collections::{HashMap, HashSet};

use crate::{Node, Op};

/// Mapping from Chrome node id to Firefox node id.
pub type IdMap = HashMap<String, String>;

/// Computes the ops that make `firefox` match `chrome`.
///
/// `map` must pair the two root nodes and their top-level folders
/// (bookmarks bar <-> toolbar, etc.). Top-level Chrome folders without a
/// mapping are skipped, and Firefox top-level folders without a Chrome
/// counterpart are left untouched. Everything below the top level is mirrored.
///
/// Ops are ordered: creates/updates/moves first (top-down), removals last.
pub fn diff(chrome: &Node, firefox: &Node, map: &IdMap) -> Vec<Op> {
    let mut ff_nodes: HashMap<&str, &Node> = HashMap::new();
    let mut ff_children: HashMap<String, Vec<String>> = HashMap::new();
    index_firefox(firefox, &mut ff_nodes, &mut ff_children);

    // Firefox ids that correspond to a node still present in Chrome.
    let mut kept: HashSet<&str> = HashSet::new();
    collect_kept(chrome, map, &mut kept);

    let mut ops = Vec::new();
    let mut state = State { map, ff_nodes: &ff_nodes, children: ff_children };

    // Top level: only descend into mapped pairs.
    for top in &chrome.children {
        if let Some(ff_id) = map.get(&top.id) {
            if ff_nodes.contains_key(ff_id.as_str()) {
                state.sync_folder(top, ff_id, &mut ops);
            }
        }
    }

    // Removals: stale nodes below the top level, not descending into removed folders.
    let top_ids: HashSet<&str> = chrome
        .children
        .iter()
        .filter_map(|c| map.get(&c.id).map(String::as_str))
        .collect();
    for top in &top_ids {
        remove_stale(top, &state.children, &kept, &mut ops);
    }
    ops
}

struct State<'a> {
    map: &'a IdMap,
    ff_nodes: &'a HashMap<&'a str, &'a Node>,
    /// Simulated children lists of the Firefox tree as ops are applied.
    children: HashMap<String, Vec<String>>,
}

impl State<'_> {
    fn sync_folder(&mut self, chrome_folder: &Node, ff_folder: &str, ops: &mut Vec<Op>) {
        for (i, child) in chrome_folder.children.iter().enumerate() {
            let ff_id = self
                .map
                .get(&child.id)
                .filter(|id| self.ff_nodes.contains_key(id.as_str()))
                .cloned();

            match ff_id {
                None => {
                    ops.push(Op::Create { parent: ff_folder.into(), index: i, node: child.clone() });
                    // New subtree: nothing further to sync inside it.
                    continue;
                }
                Some(ff_id) => {
                    if self.children[ff_folder].get(i) != Some(&ff_id) {
                        self.relocate(&ff_id, ff_folder, i);
                        ops.push(Op::Move { id: ff_id.clone(), parent: ff_folder.into(), index: i });
                    }
                    let ff = self.ff_nodes[ff_id.as_str()];
                    if ff.title != child.title || ff.url != child.url {
                        ops.push(Op::Update { id: ff_id.clone(), title: child.title.clone(), url: child.url.clone() });
                    }
                    if child.is_folder() {
                        self.sync_folder(child, &ff_id, ops);
                    }
                }
            }
        }
    }

    /// Updates the simulated children lists for a move.
    fn relocate(&mut self, id: &str, parent: &str, index: usize) {
        for list in self.children.values_mut() {
            list.retain(|c| c != id);
        }
        let list = self.children.entry(parent.into()).or_default();
        let index = index.min(list.len());
        list.insert(index, id.into());
    }
}

fn remove_stale(folder: &str, children: &HashMap<String, Vec<String>>, kept: &HashSet<&str>, ops: &mut Vec<Op>) {
    let Some(list) = children.get(folder) else { return };
    for id in list {
        if kept.contains(id.as_str()) {
            remove_stale(id, children, kept, ops);
        } else {
            ops.push(Op::Remove { id: id.clone() });
        }
    }
}

fn index_firefox<'a>(node: &'a Node, nodes: &mut HashMap<&'a str, &'a Node>, children: &mut HashMap<String, Vec<String>>) {
    nodes.insert(&node.id, node);
    children.insert(node.id.clone(), node.children.iter().map(|c| c.id.clone()).collect());
    for c in &node.children {
        index_firefox(c, nodes, children);
    }
}

fn collect_kept<'a>(chrome: &Node, map: &'a IdMap, kept: &mut HashSet<&'a str>) {
    if let Some(ff) = map.get(&chrome.id) {
        kept.insert(ff);
    }
    for c in &chrome.children {
        collect_kept(c, map, kept);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roots(chrome_bar: Vec<Node>, ff_bar: Vec<Node>) -> (Node, Node, IdMap) {
        let chrome = Node::folder("0", "", vec![Node::folder("1", "Bookmarks bar", chrome_bar)]);
        let ff = Node::folder("root", "", vec![Node::folder("toolbar", "Bookmarks Toolbar", ff_bar)]);
        let map = IdMap::from([("0".into(), "root".into()), ("1".into(), "toolbar".into())]);
        (chrome, ff, map)
    }

    fn b(id: &str, url: &str) -> Node {
        Node::bookmark(id, url, url)
    }

    #[test]
    fn identical_trees_produce_no_ops() {
        let (c, f, mut m) = roots(vec![b("c1", "https://a")], vec![b("f1", "https://a")]);
        m.insert("c1".into(), "f1".into());
        assert!(diff(&c, &f, &m).is_empty());
    }

    #[test]
    fn creates_missing_bookmark() {
        let (c, f, m) = roots(vec![b("c1", "https://a")], vec![]);
        assert_eq!(
            diff(&c, &f, &m),
            vec![Op::Create { parent: "toolbar".into(), index: 0, node: b("c1", "https://a") }]
        );
    }

    #[test]
    fn creates_whole_folder_subtree_in_one_op() {
        let folder = Node::folder("c1", "Work", vec![b("c2", "https://a")]);
        let (c, f, m) = roots(vec![folder.clone()], vec![]);
        assert_eq!(diff(&c, &f, &m), vec![Op::Create { parent: "toolbar".into(), index: 0, node: folder }]);
    }

    #[test]
    fn updates_title_and_url() {
        let (c, f, mut m) = roots(vec![Node::bookmark("c1", "New", "https://new")], vec![Node::bookmark("f1", "Old", "https://old")]);
        m.insert("c1".into(), "f1".into());
        assert_eq!(
            diff(&c, &f, &m),
            vec![Op::Update { id: "f1".into(), title: "New".into(), url: Some("https://new".into()) }]
        );
    }

    #[test]
    fn removes_bookmarks_deleted_in_chrome_and_unknown_to_chrome() {
        let (c, f, mut m) = roots(vec![b("c1", "https://a")], vec![b("f1", "https://a"), b("f2", "https://b")]);
        m.insert("c1".into(), "f1".into());
        // f2 is unmapped: Firefox must mirror Chrome, so it goes away.
        let ops = diff(&c, &f, &m);
        assert!(ops.contains(&Op::Remove { id: "f2".into() }));
        assert_eq!(ops.len(), 1);
    }

    #[test]
    fn reorders_within_folder() {
        let (c, f, mut m) = roots(
            vec![b("c1", "https://a"), b("c2", "https://b")],
            vec![b("f2", "https://b"), b("f1", "https://a")],
        );
        m.insert("c1".into(), "f1".into());
        m.insert("c2".into(), "f2".into());
        assert_eq!(diff(&c, &f, &m), vec![Op::Move { id: "f1".into(), parent: "toolbar".into(), index: 0 }]);
    }

    #[test]
    fn moves_between_folders_before_removing_old_folder() {
        let chrome_bar = vec![b("c1", "https://a")];
        let ff_bar = vec![Node::folder("fold", "Old", vec![b("f1", "https://a")])];
        let (c, f, mut m) = roots(chrome_bar, ff_bar);
        m.insert("c1".into(), "f1".into());
        let ops = diff(&c, &f, &m);
        assert_eq!(
            ops,
            vec![
                Op::Move { id: "f1".into(), parent: "toolbar".into(), index: 0 },
                Op::Remove { id: "fold".into() },
            ]
        );
    }

    #[test]
    fn leaves_unmapped_firefox_top_level_folders_alone() {
        let chrome = Node::folder("0", "", vec![]);
        let ff = Node::folder("root", "", vec![Node::folder("menu", "Menu", vec![b("f1", "https://a")])]);
        let map = IdMap::from([("0".into(), "root".into())]);
        assert!(diff(&chrome, &ff, &map).is_empty());
    }
}
