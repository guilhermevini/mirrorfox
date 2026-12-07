use std::collections::{HashMap, HashSet};

use crate::{Node, Op};

/// Mapping from Chrome node id to Firefox node id.
pub type IdMap = HashMap<String, String>;

/// Prefix of provisional ids: `new:<chrome id>` names the Firefox node that
/// an earlier `Create` op (for that Chrome node) produced. Firefox GUIDs never
/// contain `:`, so these can't collide with real ids.
pub const PLACEHOLDER: &str = "new:";

/// Provisional id for the Firefox node that will be created for `chrome_id`.
pub fn placeholder(chrome_id: &str) -> String {
    format!("{PLACEHOLDER}{chrome_id}")
}

/// Replaces provisional parent ids with real ones once they're known (`map`
/// holds Chrome id -> Firefox id, including nodes created by earlier batches).
pub fn resolve_placeholders(ops: &mut [Op], map: &IdMap) {
    for op in ops {
        let parent = match op {
            Op::Create { parent, .. } | Op::Move { parent, .. } => parent,
            _ => continue,
        };
        if let Some(real) = parent.strip_prefix(PLACEHOLDER).and_then(|c| map.get(c)) {
            *parent = real.clone();
        }
    }
}

/// Computes the ops that make `firefox` match `chrome`.
///
/// `map` must pair the two root nodes and their top-level folders
/// (bookmarks bar <-> toolbar, etc.). Top-level Chrome folders without a
/// mapping are skipped, and Firefox top-level folders without a Chrome
/// counterpart are left untouched. Everything below the top level is mirrored.
///
/// Ops are ordered: creates/updates/moves first (top-down), removals last.
/// `Create` ops are shallow (the node without children); the children follow
/// as their own ops whose `parent` is the provisional id [`placeholder`], so
/// bookmarks that already exist in Firefox are moved into a new folder
/// instead of being duplicated.
/// Indexes assume "final position" semantics: `index` is where the node ends
/// up in its parent once the op is applied. Within a folder, nodes that are
/// already in the right relative order (a longest increasing subsequence)
/// stay put, so a single drag in Chrome becomes a single `Move`.
pub fn diff(chrome: &Node, firefox: &Node, map: &IdMap) -> Vec<Op> {
    let mut ff_nodes: HashMap<&str, &Node> = HashMap::new();
    let mut ff_children: HashMap<String, Vec<String>> = HashMap::new();
    index_firefox(firefox, &mut ff_nodes, &mut ff_children);

    // Firefox ids that correspond to a node still present in Chrome.
    let mut kept: HashSet<&str> = HashSet::new();
    collect_kept(chrome, map, &mut kept);

    let mut ops = Vec::new();
    let mut state = State {
        map,
        ff_nodes: &ff_nodes,
        children: ff_children,
    };

    // Top level: only descend into mapped pairs.
    let mut top_ids = Vec::new();
    for top in &chrome.children {
        if let Some(ff_id) = map.get(&top.id) {
            if ff_nodes.contains_key(ff_id.as_str()) {
                state.sync_folder(top, ff_id, &mut ops);
                top_ids.push(ff_id.as_str());
            }
        }
    }

    // Removals: stale nodes below the top level, not descending into removed folders.
    for top in top_ids {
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
        // Firefox id each Chrome child should end up as (None = must be created).
        let targets: Vec<Option<String>> = chrome_folder
            .children
            .iter()
            .map(|c| {
                self.map
                    .get(&c.id)
                    .filter(|id| self.ff_nodes.contains_key(id.as_str()))
                    .cloned()
            })
            .collect();

        // Targets already in this folder, in their current order, as target positions.
        let target_pos: HashMap<&str, usize> = targets
            .iter()
            .enumerate()
            .filter_map(|(i, t)| t.as_deref().map(|id| (id, i)))
            .collect();
        let current: Vec<usize> = self
            .children
            .get(ff_folder)
            .map(|list| {
                list.iter()
                    .filter_map(|id| target_pos.get(id.as_str()).copied())
                    .collect()
            })
            .unwrap_or_default();
        let stable: HashSet<usize> = longest_increasing(&current).into_iter().collect();

        let mut prev: Option<String> = None;
        for (i, child) in chrome_folder.children.iter().enumerate() {
            match &targets[i] {
                None => {
                    let new_id = placeholder(&child.id);
                    let index = self.insert_after(ff_folder, prev.as_deref(), &new_id);
                    let shallow = Node {
                        children: vec![],
                        ..child.clone()
                    };
                    ops.push(Op::Create {
                        parent: ff_folder.into(),
                        index,
                        node: shallow,
                    });
                    if child.is_folder() {
                        self.sync_folder(child, &new_id, ops);
                    }
                    prev = Some(new_id);
                }
                Some(ff_id) => {
                    if !stable.contains(&i) {
                        self.detach(ff_id);
                        let index = self.insert_after(ff_folder, prev.as_deref(), ff_id);
                        ops.push(Op::Move {
                            id: ff_id.clone(),
                            parent: ff_folder.into(),
                            index,
                        });
                    }
                    let ff = self.ff_nodes[ff_id.as_str()];
                    if ff.title != child.title || ff.url != child.url {
                        ops.push(Op::Update {
                            id: ff_id.clone(),
                            title: child.title.clone(),
                            url: child.url.clone(),
                        });
                    }
                    if child.is_folder() {
                        self.sync_folder(child, ff_id, ops);
                    }
                    prev = Some(ff_id.clone());
                }
            }
        }
    }

    fn detach(&mut self, id: &str) {
        for list in self.children.values_mut() {
            list.retain(|c| c != id);
        }
    }

    /// Inserts `id` right after `prev` (or first) in the simulated folder; returns its index.
    fn insert_after(&mut self, folder: &str, prev: Option<&str>, id: &str) -> usize {
        let list = self.children.entry(folder.into()).or_default();
        let index = match prev {
            None => 0,
            Some(p) => list.iter().position(|c| c == p).map_or(list.len(), |i| i + 1),
        };
        list.insert(index, id.into());
        index
    }
}

/// Values of one longest strictly increasing subsequence of `seq` (O(n log n)).
fn longest_increasing(seq: &[usize]) -> Vec<usize> {
    // tails[k] = index into seq of the smallest tail of an increasing run of length k+1.
    let mut tails: Vec<usize> = Vec::new();
    let mut parent: Vec<Option<usize>> = vec![None; seq.len()];
    for (i, &v) in seq.iter().enumerate() {
        let k = tails.partition_point(|&t| seq[t] < v);
        parent[i] = k.checked_sub(1).map(|k| tails[k]);
        if k == tails.len() {
            tails.push(i);
        } else {
            tails[k] = i;
        }
    }
    let mut out = Vec::with_capacity(tails.len());
    let mut cur = tails.last().copied();
    while let Some(i) = cur {
        out.push(seq[i]);
        cur = parent[i];
    }
    out.reverse();
    out
}

fn remove_stale(folder: &str, children: &HashMap<String, Vec<String>>, kept: &HashSet<&str>, ops: &mut Vec<Op>) {
    let Some(list) = children.get(folder) else { return };
    for id in list {
        // Created by this diff or still in Chrome: keep it, but look inside,
        // since existing nodes may have been moved into it.
        if id.starts_with(PLACEHOLDER) || kept.contains(id.as_str()) {
            remove_stale(id, children, kept, ops);
        } else {
            ops.push(Op::Remove { id: id.clone() });
        }
    }
}

fn index_firefox<'a>(
    node: &'a Node,
    nodes: &mut HashMap<&'a str, &'a Node>,
    children: &mut HashMap<String, Vec<String>>,
) {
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
            vec![Op::Create {
                parent: "toolbar".into(),
                index: 0,
                node: b("c1", "https://a")
            }]
        );
    }

    #[test]
    fn creates_folder_then_its_children_under_a_placeholder() {
        let folder = Node::folder("c1", "Work", vec![b("c2", "https://a")]);
        let (c, f, m) = roots(vec![folder], vec![]);
        assert_eq!(
            diff(&c, &f, &m),
            vec![
                Op::Create {
                    parent: "toolbar".into(),
                    index: 0,
                    node: Node::folder("c1", "Work", vec![])
                },
                Op::Create {
                    parent: "new:c1".into(),
                    index: 0,
                    node: b("c2", "https://a")
                },
            ]
        );
    }

    #[test]
    fn existing_bookmark_moved_into_new_folder_is_moved_not_duplicated() {
        let (c, f, mut m) = roots(
            vec![Node::folder("c1", "New", vec![b("c2", "https://a")])],
            vec![b("f2", "https://a")],
        );
        m.insert("c2".into(), "f2".into());
        assert_eq!(
            diff(&c, &f, &m),
            vec![
                Op::Create {
                    parent: "toolbar".into(),
                    index: 0,
                    node: Node::folder("c1", "New", vec![])
                },
                Op::Move {
                    id: "f2".into(),
                    parent: "new:c1".into(),
                    index: 0
                },
            ]
        );
    }

    #[test]
    fn resolves_placeholders_from_the_map() {
        let mut ops = vec![Op::Move {
            id: "f2".into(),
            parent: "new:c1".into(),
            index: 0,
        }];
        resolve_placeholders(&mut ops, &IdMap::from([("c1".into(), "f9".into())]));
        assert_eq!(
            ops,
            vec![Op::Move {
                id: "f2".into(),
                parent: "f9".into(),
                index: 0
            }]
        );
    }

    #[test]
    fn updates_title_and_url() {
        let (c, f, mut m) = roots(
            vec![Node::bookmark("c1", "New", "https://new")],
            vec![Node::bookmark("f1", "Old", "https://old")],
        );
        m.insert("c1".into(), "f1".into());
        assert_eq!(
            diff(&c, &f, &m),
            vec![Op::Update {
                id: "f1".into(),
                title: "New".into(),
                url: Some("https://new".into())
            }]
        );
    }

    #[test]
    fn removes_bookmarks_deleted_in_chrome_and_unknown_to_chrome() {
        let (c, f, mut m) = roots(
            vec![b("c1", "https://a")],
            vec![b("f1", "https://a"), b("f2", "https://b")],
        );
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
        // Either single move is minimal; the LIS keeps one of them in place.
        let ops = diff(&c, &f, &m);
        assert_eq!(ops.len(), 1);
        assert!(matches!(ops[0], Op::Move { .. }));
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
                Op::Move {
                    id: "f1".into(),
                    parent: "toolbar".into(),
                    index: 0
                },
                Op::Remove { id: "fold".into() },
            ]
        );
    }

    #[test]
    fn longest_increasing_subsequence() {
        assert_eq!(longest_increasing(&[]), Vec::<usize>::new());
        assert_eq!(longest_increasing(&[3, 0, 1, 2]), vec![0, 1, 2]);
        assert_eq!(longest_increasing(&[1, 2, 3, 0]), vec![1, 2, 3]);
    }

    #[test]
    fn leaves_unmapped_firefox_top_level_folders_alone() {
        let chrome = Node::folder("0", "", vec![]);
        let ff = Node::folder(
            "root",
            "",
            vec![Node::folder("menu", "Menu", vec![b("f1", "https://a")])],
        );
        let map = IdMap::from([("0".into(), "root".into())]);
        assert!(diff(&chrome, &ff, &map).is_empty());
    }
}
