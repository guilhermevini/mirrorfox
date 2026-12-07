//! Property test: applying the diff's ops to the Firefox tree (with "final
//! index" move semantics) must make it identical to Chrome in one round.

use std::collections::HashMap;

use mirrorfox_core::{diff, IdMap, Node, Op};

/// Tiny deterministic PRNG so the test needs no dependencies.
struct Rng(u64);
impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % n.max(1)
    }
    fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            let j = self.below(i + 1);
            v.swap(i, j);
        }
    }
}

/// Mutable Firefox model: parent -> ordered children ids.
#[derive(Default)]
struct Ff {
    children: HashMap<String, Vec<String>>,
    next: usize,
    created: IdMap,
}

impl Ff {
    fn from(node: &Node) -> Self {
        let mut ff = Ff::default();
        ff.load(node);
        ff
    }
    fn load(&mut self, n: &Node) {
        self.children
            .insert(n.id.clone(), n.children.iter().map(|c| c.id.clone()).collect());
        for c in &n.children {
            self.load(c);
        }
    }
    fn resolve(&self, id: &str) -> String {
        match id.strip_prefix(mirrorfox_core::PLACEHOLDER) {
            Some(c) => self
                .created
                .get(c)
                .cloned()
                .unwrap_or_else(|| panic!("unresolved placeholder {id}")),
            None => id.to_string(),
        }
    }
    fn create(&mut self, parent: &str, index: usize, node: &Node) {
        assert!(node.children.is_empty(), "creates must be shallow");
        self.next += 1;
        let id = format!("ffnew{}", self.next);
        self.created.insert(node.id.clone(), id.clone());
        let parent = self.resolve(parent);
        let list = self.children.get_mut(&parent).unwrap();
        assert!(
            index <= list.len(),
            "create index {index} out of bounds ({})",
            list.len()
        );
        list.insert(index, id.clone());
        self.children.insert(id, vec![]);
    }
    fn apply(&mut self, ops: &[Op]) {
        for op in ops {
            match op {
                Op::Create { parent, index, node } => self.create(parent, *index, node),
                Op::Move { id, parent, index } => {
                    for l in self.children.values_mut() {
                        l.retain(|c| c != id);
                    }
                    let parent = self.resolve(parent);
                    let list = self.children.get_mut(&parent).unwrap();
                    assert!(
                        *index <= list.len(),
                        "move index {index} out of bounds ({})",
                        list.len()
                    );
                    list.insert(*index, id.clone());
                }
                Op::Remove { id } => {
                    for l in self.children.values_mut() {
                        l.retain(|c| c != id);
                    }
                }
                Op::Update { .. } => {}
            }
        }
    }
    /// Structure under `id`, rewritten with Chrome ids so it can be compared.
    fn shape(&self, id: &str, to_chrome: &HashMap<String, String>) -> Vec<(String, Vec<String>)> {
        let mut out = vec![];
        let kids = &self.children[id];
        out.push((
            to_chrome.get(id).cloned().unwrap_or(id.into()),
            kids.iter()
                .map(|k| to_chrome.get(k).cloned().unwrap_or(k.clone()))
                .collect(),
        ));
        for k in kids {
            out.extend(self.shape(k, to_chrome));
        }
        out
    }
}

fn chrome_shape(n: &Node) -> Vec<(String, Vec<String>)> {
    let mut out = vec![(n.id.clone(), n.children.iter().map(|c| c.id.clone()).collect())];
    for c in &n.children {
        out.extend(chrome_shape(c));
    }
    out
}

/// Random Chrome tree under the bookmarks bar, plus a Firefox tree that shares
/// some of its nodes (shuffled and scattered) and has some stale ones.
fn scenario(rng: &mut Rng) -> (Node, Node, IdMap) {
    let mut map = IdMap::from([("0".into(), "root".into()), ("1".into(), "tb".into())]);
    let mut counter = 0;
    let mut folders: Vec<(String, Vec<Node>)> = vec![];
    let mut make = |rng: &mut Rng, depth: usize, folders: &mut Vec<(String, Vec<Node>)>| -> Vec<Node> {
        fn rec(rng: &mut Rng, depth: usize, counter: &mut usize) -> Vec<Node> {
            (0..rng.below(5))
                .map(|_| {
                    *counter += 1;
                    let id = format!("c{counter}");
                    if depth < 2 && rng.below(3) == 0 {
                        Node::folder(&id, "f", rec(rng, depth + 1, counter))
                    } else {
                        Node::bookmark(&id, "t", "u")
                    }
                })
                .collect()
        }
        let _ = folders;
        rec(rng, depth, &mut counter)
    };
    let bar = make(rng, 0, &mut folders);
    let chrome = Node::folder("0", "", vec![Node::folder("1", "Bar", bar)]);

    // Firefox: map a random subset, then scatter those nodes randomly across
    // existing mapped folders (or the toolbar), with stale extras.
    let mut all = vec![];
    fn walk<'a>(n: &'a Node, out: &mut Vec<&'a Node>) {
        for c in &n.children {
            out.push(c);
            walk(c, out);
        }
    }
    walk(&chrome.children[0], &mut all);
    let mut ff_folders: Vec<String> = vec!["tb".into()];
    let mut placed: Vec<(String, bool)> = vec![];
    for n in &all {
        if rng.below(3) > 0 {
            let f = format!("f{}", &n.id[1..]);
            map.insert(n.id.clone(), f.clone());
            if n.is_folder() {
                ff_folders.push(f.clone());
            }
            placed.push((f, n.is_folder()));
        }
    }
    for k in 0..rng.below(3) {
        placed.push((format!("stale{k}"), false));
    }
    rng.shuffle(&mut placed);
    // Assign each placed node a parent among folders listed before it (keeps it a tree).
    let mut kids: HashMap<String, Vec<String>> = HashMap::new();
    let mut available = vec!["tb".to_string()];
    for (id, is_folder) in &placed {
        let parent = available[rng.below(available.len())].clone();
        kids.entry(parent).or_default().push(id.clone());
        if *is_folder {
            available.push(id.clone());
        }
    }
    fn build(id: &str, kids: &HashMap<String, Vec<String>>) -> Node {
        let children = kids
            .get(id)
            .map(|v| v.iter().map(|k| build(k, kids)).collect())
            .unwrap_or_default();
        Node {
            id: id.into(),
            title: "x".into(),
            url: None,
            children,
        }
    }
    let firefox = Node::folder("root", "", vec![build("tb", &kids)]);
    (chrome, firefox, map)
}

#[test]
fn one_round_converges_on_random_trees() {
    let mut rng = Rng(7);
    for case in 0..5000 {
        let (chrome, firefox, map) = scenario(&mut rng);
        let ops = diff(&chrome, &firefox, &map);
        let mut ff = Ff::from(&firefox);
        ff.apply(&ops);
        let mut to_chrome: HashMap<String, String> = map.iter().map(|(c, f)| (f.clone(), c.clone())).collect();
        to_chrome.extend(ff.created.iter().map(|(c, f)| (f.clone(), c.clone())));
        assert_eq!(
            ff.shape("tb", &to_chrome),
            chrome_shape(&chrome.children[0]),
            "case {case}: ops={ops:?}"
        );
    }
}

fn flat(chrome_order: &[&str], ff_order: &[&str]) -> (Node, Node, IdMap) {
    let mut map = IdMap::from([("0".into(), "root".into()), ("1".into(), "tb".into())]);
    for c in chrome_order {
        if ff_order.contains(&format!("f{c}").as_str()) {
            map.insert(c.to_string(), format!("f{c}"));
        }
    }
    let chrome = Node::folder(
        "0",
        "",
        vec![Node::folder(
            "1",
            "",
            chrome_order.iter().map(|c| Node::bookmark(c, "t", "u")).collect(),
        )],
    );
    let ff = Node::folder(
        "root",
        "",
        vec![Node::folder(
            "tb",
            "",
            ff_order.iter().map(|f| Node::bookmark(f, "t", "u")).collect(),
        )],
    );
    (chrome, ff, map)
}

#[test]
fn single_insertion_into_big_folder_is_one_op() {
    let chrome: Vec<String> = std::iter::once("new".to_string())
        .chain((0..200).map(|i| format!("b{i}")))
        .collect();
    let ff: Vec<String> = (0..200).map(|i| format!("fb{i}")).collect();
    let (c, f, m) = flat(
        &chrome.iter().map(String::as_str).collect::<Vec<_>>(),
        &ff.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    assert_eq!(diff(&c, &f, &m).len(), 1);
}

#[test]
fn dragging_first_to_last_is_one_move() {
    let chrome: Vec<String> = (1..200).chain(std::iter::once(0)).map(|i| format!("b{i}")).collect();
    let ff: Vec<String> = (0..200).map(|i| format!("fb{i}")).collect();
    let (c, f, m) = flat(
        &chrome.iter().map(String::as_str).collect::<Vec<_>>(),
        &ff.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    let ops = diff(&c, &f, &m);
    assert_eq!(
        ops,
        vec![Op::Move {
            id: "fb0".into(),
            parent: "tb".into(),
            index: 199
        }]
    );
}
