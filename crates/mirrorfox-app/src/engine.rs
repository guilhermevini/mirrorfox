//! Sync state machine: pure logic, no I/O. Feed it [`Event`]s, execute the
//! returned [`Out`]s.

use mirrorfox_core::protocol::{Browser, ToApp, ToBrowser};
use mirrorfox_core::{adopt, diff, root_pairs, IdMap, Node, Op};
use serde::{Deserialize, Serialize};

/// Browsers cap host -> browser messages at 1 MiB; stay well under it.
const MAX_BATCH_BYTES: usize = 800 * 1024;
/// Safety valve: how many apply/verify rounds before giving up.
const MAX_ROUNDS: u32 = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Waiting for these browsers' extensions to connect.
    Waiting(Vec<Browser>),
    Syncing,
    InSync,
    /// First sync would delete Firefox bookmarks that aren't in Chrome.
    NeedsConfirm { removals: usize },
    Error(String),
}

#[derive(Debug)]
pub enum Event {
    Connected(Browser),
    Disconnected(Browser),
    Msg(Browser, ToApp),
    SyncNow,
    /// The user approved the first sync (which may delete Firefox-only bookmarks).
    Confirm,
}

#[derive(Debug, PartialEq)]
pub enum Out {
    Send(Browser, ToBrowser),
    Status(Status),
    /// Persist [`Persisted`] (call `Engine::persisted`).
    Save,
}

/// What survives restarts.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Persisted {
    /// Chrome id -> Firefox id.
    pub map: IdMap,
    /// False until the first sync was applied (guards against surprise deletions).
    pub onboarded: bool,
}

#[derive(Debug, Clone, PartialEq)]
enum Phase {
    Idle,
    WantChrome,
    WantFirefox,
    /// Batches still to send; one is in flight.
    Applying(Vec<Vec<Op>>),
    AwaitingConfirm(Vec<Op>),
}

pub struct Engine {
    chrome_up: bool,
    firefox_up: bool,
    phase: Phase,
    chrome_tree: Option<Node>,
    state: Persisted,
    rounds: u32,
    /// A change arrived mid-sync; start over when the current cycle ends.
    resync: bool,
}

impl Engine {
    pub fn new(mut state: Persisted) -> Self {
        for (c, f) in root_pairs() {
            state.map.insert(c, f);
        }
        Engine { chrome_up: false, firefox_up: false, phase: Phase::Idle, chrome_tree: None, state, rounds: 0, resync: false }
    }

    pub fn persisted(&self) -> &Persisted {
        &self.state
    }

    pub fn handle(&mut self, ev: Event) -> Vec<Out> {
        let mut out = Vec::new();
        match ev {
            Event::Connected(b) => {
                self.set_up(b, true);
                self.start(&mut out);
            }
            Event::Disconnected(b) => {
                self.set_up(b, false);
                self.phase = Phase::Idle;
                out.push(Out::Status(self.waiting_status().unwrap_or(Status::Syncing)));
            }
            Event::SyncNow => self.start(&mut out),
            Event::Confirm => {
                if let Phase::AwaitingConfirm(ops) = std::mem::replace(&mut self.phase, Phase::Idle) {
                    self.apply(ops, &mut out);
                }
            }
            Event::Msg(b, msg) => self.on_message(b, msg, &mut out),
        }
        out
    }

    fn set_up(&mut self, b: Browser, up: bool) {
        match b {
            Browser::Chrome => self.chrome_up = up,
            Browser::Firefox => self.firefox_up = up,
        }
    }

    fn waiting_status(&self) -> Option<Status> {
        let mut missing = Vec::new();
        if !self.chrome_up {
            missing.push(Browser::Chrome);
        }
        if !self.firefox_up {
            missing.push(Browser::Firefox);
        }
        (!missing.is_empty()).then_some(Status::Waiting(missing))
    }

    fn start(&mut self, out: &mut Vec<Out>) {
        if let Some(s) = self.waiting_status() {
            self.phase = Phase::Idle;
            out.push(Out::Status(s));
            return;
        }
        self.rounds = 0;
        self.resync = false;
        self.phase = Phase::WantChrome;
        out.push(Out::Status(Status::Syncing));
        out.push(Out::Send(Browser::Chrome, ToBrowser::RequestTree));
    }

    fn on_message(&mut self, from: Browser, msg: ToApp, out: &mut Vec<Out>) {
        match (from, msg) {
            (_, ToApp::Hello { .. }) => {}
            (Browser::Chrome, ToApp::Changed) => {
                if matches!(self.phase, Phase::Idle | Phase::AwaitingConfirm(_)) {
                    self.start(out);
                } else {
                    self.resync = true;
                }
            }
            (Browser::Chrome, ToApp::Tree { root }) if self.phase == Phase::WantChrome => {
                self.chrome_tree = Some(root);
                self.phase = Phase::WantFirefox;
                out.push(Out::Send(Browser::Firefox, ToBrowser::RequestTree));
            }
            (Browser::Firefox, ToApp::Tree { root }) if self.phase == Phase::WantFirefox => {
                self.plan(&root, out);
            }
            (Browser::Firefox, ToApp::Applied { created }) => {
                if let Phase::Applying(mut rest) = std::mem::replace(&mut self.phase, Phase::Idle) {
                    self.state.map.extend(created);
                    if rest.is_empty() {
                        // Verify: fetch Firefox again and expect an empty diff.
                        self.state.onboarded = true;
                        out.push(Out::Save);
                        self.phase = Phase::WantFirefox;
                        out.push(Out::Send(Browser::Firefox, ToBrowser::RequestTree));
                    } else {
                        let next = rest.remove(0);
                        self.phase = Phase::Applying(rest);
                        out.push(Out::Send(Browser::Firefox, ToBrowser::Apply { ops: next }));
                    }
                }
            }
            (_, ToApp::Error { message }) => {
                self.phase = Phase::Idle;
                out.push(Out::Status(Status::Error(message)));
            }
            _ => {} // stale or unexpected message
        }
    }

    fn plan(&mut self, firefox: &Node, out: &mut Vec<Out>) {
        let Some(chrome) = self.chrome_tree.clone() else { return };
        if !self.state.onboarded {
            adopt(&chrome, firefox, &mut self.state.map);
        }
        let ops = diff(&chrome, firefox, &self.state.map);
        // Forget mappings for Chrome nodes that no longer exist.
        let mut alive = std::collections::HashSet::new();
        collect_ids(&chrome, &mut alive);
        self.state.map.retain(|c, _| alive.contains(c.as_str()));
        for (c, f) in root_pairs() {
            self.state.map.insert(c, f);
        }

        if ops.is_empty() {
            self.finish(out);
            return;
        }
        self.rounds += 1;
        if self.rounds > MAX_ROUNDS {
            self.phase = Phase::Idle;
            out.push(Out::Status(Status::Error("Firefox did not converge with Chrome".into())));
            return;
        }
        let removals = ops.iter().filter(|o| matches!(o, Op::Remove { .. })).count();
        if !self.state.onboarded && removals > 0 {
            self.phase = Phase::AwaitingConfirm(ops);
            out.push(Out::Status(Status::NeedsConfirm { removals }));
            return;
        }
        self.apply(ops, out);
    }

    fn apply(&mut self, ops: Vec<Op>, out: &mut Vec<Out>) {
        match batch(ops) {
            Ok(mut batches) => {
                out.push(Out::Status(Status::Syncing));
                let first = batches.remove(0);
                self.phase = Phase::Applying(batches);
                out.push(Out::Send(Browser::Firefox, ToBrowser::Apply { ops: first }));
            }
            Err(e) => {
                self.phase = Phase::Idle;
                out.push(Out::Status(Status::Error(e)));
            }
        }
    }

    fn finish(&mut self, out: &mut Vec<Out>) {
        self.state.onboarded = true;
        out.push(Out::Save);
        self.phase = Phase::Idle;
        if self.resync {
            self.start(out);
        } else {
            out.push(Out::Status(Status::InSync));
        }
    }
}

fn collect_ids<'a>(n: &'a Node, out: &mut std::collections::HashSet<&'a str>) {
    out.insert(&n.id);
    for c in &n.children {
        collect_ids(c, out);
    }
}

/// Splits ops into batches whose serialized size fits the browser's message limit.
fn batch(ops: Vec<Op>) -> Result<Vec<Vec<Op>>, String> {
    let mut batches: Vec<Vec<Op>> = Vec::new();
    let mut cur: Vec<Op> = Vec::new();
    let mut size = 0;
    for op in ops {
        let n = serde_json::to_vec(&op).map(|v| v.len()).unwrap_or(0) + 1;
        if n > MAX_BATCH_BYTES {
            return Err("a single bookmark folder is too large to send to Firefox in one message".into());
        }
        if size + n > MAX_BATCH_BYTES && !cur.is_empty() {
            batches.push(std::mem::take(&mut cur));
            size = 0;
        }
        size += n;
        cur.push(op);
    }
    if !cur.is_empty() {
        batches.push(cur);
    }
    Ok(batches)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn chrome_tree() -> Node {
        Node::folder("0", "", vec![Node::folder("1", "Bar", vec![Node::bookmark("c1", "A", "https://a")])])
    }

    fn ff_tree(children: Vec<Node>) -> Node {
        Node::folder("root________", "", vec![Node::folder("toolbar_____", "Toolbar", children)])
    }

    fn connected() -> Engine {
        let mut e = Engine::new(Persisted::default());
        e.handle(Event::Connected(Browser::Chrome));
        e
    }

    fn sent(out: &[Out]) -> Vec<(Browser, &ToBrowser)> {
        out.iter().filter_map(|o| if let Out::Send(b, m) = o { Some((*b, m)) } else { None }).collect()
    }

    #[test]
    fn waits_until_both_browsers_are_connected() {
        let mut e = Engine::new(Persisted::default());
        let out = e.handle(Event::Connected(Browser::Chrome));
        assert_eq!(out, vec![Out::Status(Status::Waiting(vec![Browser::Firefox]))]);
    }

    #[test]
    fn full_cycle_creates_bookmark_then_verifies() {
        let mut e = connected();
        let out = e.handle(Event::Connected(Browser::Firefox));
        assert_eq!(sent(&out), vec![(Browser::Chrome, &ToBrowser::RequestTree)]);

        let out = e.handle(Event::Msg(Browser::Chrome, ToApp::Tree { root: chrome_tree() }));
        assert_eq!(sent(&out), vec![(Browser::Firefox, &ToBrowser::RequestTree)]);

        // Firefox is empty: one Create, no removals, so no confirmation needed.
        let out = e.handle(Event::Msg(Browser::Firefox, ToApp::Tree { root: ff_tree(vec![]) }));
        assert!(matches!(sent(&out)[0], (Browser::Firefox, ToBrowser::Apply { .. })));

        let created = HashMap::from([("c1".to_string(), "f1".to_string())]);
        let out = e.handle(Event::Msg(Browser::Firefox, ToApp::Applied { created }));
        assert!(out.contains(&Out::Save));
        assert_eq!(sent(&out), vec![(Browser::Firefox, &ToBrowser::RequestTree)]);

        // Verification pass: Firefox now matches, so we're in sync.
        let out = e.handle(Event::Msg(Browser::Firefox, ToApp::Tree { root: ff_tree(vec![Node::bookmark("f1", "A", "https://a")]) }));
        assert!(out.contains(&Out::Status(Status::InSync)));
        assert!(e.persisted().onboarded);
    }

    #[test]
    fn first_sync_with_deletions_needs_confirmation() {
        let mut e = connected();
        e.handle(Event::Connected(Browser::Firefox));
        e.handle(Event::Msg(Browser::Chrome, ToApp::Tree { root: chrome_tree() }));
        let extra = ff_tree(vec![Node::bookmark("fx", "Only in Firefox", "https://x")]);
        let out = e.handle(Event::Msg(Browser::Firefox, ToApp::Tree { root: extra }));
        assert!(out.contains(&Out::Status(Status::NeedsConfirm { removals: 1 })));
        assert!(sent(&out).is_empty());

        let out = e.handle(Event::Confirm);
        assert!(matches!(sent(&out)[0], (Browser::Firefox, ToBrowser::Apply { .. })));
    }

    #[test]
    fn change_during_sync_triggers_another_cycle() {
        let mut e = connected();
        e.handle(Event::Connected(Browser::Firefox));
        e.handle(Event::Msg(Browser::Chrome, ToApp::Tree { root: chrome_tree() }));
        e.handle(Event::Msg(Browser::Chrome, ToApp::Changed)); // mid-cycle
        let synced = ff_tree(vec![Node::bookmark("f1", "A", "https://a")]);
        e.state.map.insert("c1".into(), "f1".into());
        let out = e.handle(Event::Msg(Browser::Firefox, ToApp::Tree { root: synced }));
        assert_eq!(sent(&out), vec![(Browser::Chrome, &ToBrowser::RequestTree)]);
    }

    #[test]
    fn oversized_single_op_is_an_error() {
        let big = Node::folder("c9", "Big", (0..40_000).map(|i| Node::bookmark(&format!("b{i}"), "title title", "https://example.com/a/long/path")).collect());
        assert!(batch(vec![Op::Create { parent: "p".into(), index: 0, node: big }]).is_err());
    }

    #[test]
    fn batches_split_by_size() {
        let ops: Vec<Op> = (0..5)
            .map(|i| Op::Create { parent: "p".into(), index: i, node: Node::folder(&format!("c{i}"), "F", (0..3000).map(|j| Node::bookmark(&format!("b{j}"), "title", "https://example.com/x")).collect()) })
            .collect();
        let batches = batch(ops).unwrap();
        assert!(batches.len() > 1);
        assert_eq!(batches.iter().map(Vec::len).sum::<usize>(), 5);
    }
}
