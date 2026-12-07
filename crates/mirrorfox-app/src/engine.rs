//! Sync state machine: pure logic, no I/O. Feed it [`Event`]s, execute the
//! returned [`Out`]s.

use mirrorfox_core::protocol::{Browser, ToApp, ToBrowser};
use mirrorfox_core::{adopt, diff, resolve_placeholders, root_pairs, IdMap, Node, Op};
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
    /// Firefox matches Chrome; `changes` = ops applied in the cycle that just ended.
    InSync {
        changes: usize,
    },
    /// First sync would delete Firefox bookmarks that aren't in Chrome.
    NeedsConfirm {
        removals: usize,
    },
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
    /// Something worth writing to the log.
    Log(String),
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
    /// Batches still to send; one is in flight in Firefox.
    Applying(Vec<Vec<Op>>),
    AwaitingConfirm,
}

pub struct Engine {
    chrome_up: bool,
    firefox_up: bool,
    phase: Phase,
    chrome_tree: Option<Node>,
    state: Persisted,
    rounds: u32,
    /// Something changed (or a sync was requested) mid-cycle; run another
    /// cycle when the current one ends.
    resync: bool,
    /// The user approved deleting Firefox-only bookmarks on the first sync.
    removals_confirmed: bool,
    /// Ops sent to Firefox in the current cycle.
    applied: usize,
}

impl Engine {
    pub fn new(mut state: Persisted) -> Self {
        state.map.extend(root_pairs());
        Engine {
            chrome_up: false,
            firefox_up: false,
            phase: Phase::Idle,
            chrome_tree: None,
            state,
            rounds: 0,
            resync: false,
            removals_confirmed: false,
            applied: 0,
        }
    }

    pub fn persisted(&self) -> &Persisted {
        &self.state
    }

    pub fn handle(&mut self, ev: Event) -> Vec<Out> {
        let mut out = Vec::new();
        match ev {
            Event::Connected(b) => {
                self.set_up(b, true);
                // A new Firefox connection means the old one (and any batch it
                // was applying) is gone, so restart. A new Chrome connection
                // must not interrupt Firefox mid-apply.
                if matches!(self.phase, Phase::Applying(_)) && b == Browser::Chrome {
                    self.resync = true;
                } else {
                    self.start(&mut out);
                }
            }
            Event::Disconnected(b) => {
                self.set_up(b, false);
                self.phase = Phase::Idle;
                if let Some(s) = self.waiting_status() {
                    out.push(Out::Status(s));
                }
            }
            Event::SyncNow => self.request_cycle(&mut out),
            Event::Confirm => {
                if self.phase == Phase::AwaitingConfirm {
                    // Recompute from fresh trees rather than replaying old ops.
                    self.removals_confirmed = true;
                    self.start(&mut out);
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

    /// Starts a cycle now if idle, or queues one if a cycle is running.
    fn request_cycle(&mut self, out: &mut Vec<Out>) {
        match self.phase {
            Phase::Idle | Phase::AwaitingConfirm => self.start(out),
            _ => self.resync = true,
        }
    }

    fn start(&mut self, out: &mut Vec<Out>) {
        if let Some(s) = self.waiting_status() {
            self.phase = Phase::Idle;
            out.push(Out::Status(s));
            return;
        }
        self.rounds = 0;
        self.applied = 0;
        self.resync = false;
        self.phase = Phase::WantChrome;
        out.push(Out::Status(Status::Syncing));
        out.push(Out::Send(Browser::Chrome, ToBrowser::RequestTree));
    }

    fn on_message(&mut self, from: Browser, msg: ToApp, out: &mut Vec<Out>) {
        match (from, msg) {
            (_, ToApp::Hello { .. }) => {}
            // Chrome changed (new source data) or Firefox changed (someone edited the mirror).
            (_, ToApp::Changed) => self.request_cycle(out),
            (Browser::Chrome, ToApp::Tree { root }) if self.phase == Phase::WantChrome => {
                self.chrome_tree = Some(root);
                self.phase = Phase::WantFirefox;
                out.push(Out::Send(Browser::Firefox, ToBrowser::RequestTree));
            }
            (Browser::Firefox, ToApp::Tree { root }) if self.phase == Phase::WantFirefox => {
                self.plan(&root, out);
            }
            (Browser::Firefox, ToApp::Applied { created, failed }) => {
                for f in failed {
                    out.push(Out::Log(format!("Firefox could not apply an operation: {f}")));
                }
                // Always keep the new ids, even if the cycle was interrupted:
                // forgetting them would make the next diff create duplicates.
                self.state.map.extend(created);
                out.push(Out::Save);
                if let Phase::Applying(mut rest) = std::mem::replace(&mut self.phase, Phase::Idle) {
                    if rest.is_empty() {
                        // Verify: fetch Firefox again and expect an empty diff.
                        self.state.onboarded = true;
                        self.phase = Phase::WantFirefox;
                        out.push(Out::Send(Browser::Firefox, ToBrowser::RequestTree));
                    } else {
                        let mut next = rest.remove(0);
                        resolve_placeholders(&mut next, &self.state.map);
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
        // Pair up look-alike nodes every time, not just on the first sync: this
        // heals a lost or stale state file without recreating bookmarks.
        adopt(&chrome, firefox, &mut self.state.map);
        let ops = diff(&chrome, firefox, &self.state.map);
        // Forget mappings for Chrome nodes that no longer exist.
        let mut alive = std::collections::HashSet::new();
        collect_ids(&chrome, &mut alive);
        self.state.map.retain(|c, _| alive.contains(c.as_str()));
        self.state.map.extend(root_pairs());

        if ops.is_empty() {
            self.finish(out);
            return;
        }
        self.rounds += 1;
        if self.rounds > MAX_ROUNDS {
            out.push(Out::Log(format!(
                "still {} differences after {MAX_ROUNDS} rounds: {ops:?}",
                ops.len()
            )));
            self.phase = Phase::Idle;
            out.push(Out::Status(Status::Error(
                "Firefox did not converge with Chrome".into(),
            )));
            return;
        }
        let removals = ops.iter().filter(|o| matches!(o, Op::Remove { .. })).count();
        if !self.state.onboarded && removals > 0 && !self.removals_confirmed {
            self.phase = Phase::AwaitingConfirm;
            out.push(Out::Status(Status::NeedsConfirm { removals }));
            return;
        }
        self.apply(ops, out);
    }

    fn apply(&mut self, ops: Vec<Op>, out: &mut Vec<Out>) {
        self.applied += ops.len();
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
            out.push(Out::Status(Status::InSync { changes: self.applied }));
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
            return Err("a single bookmark is too large to send to Firefox".into());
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
    use mirrorfox_core::{CHROME_BAR, CHROME_ROOT};
    use std::collections::HashMap;

    fn chrome_tree() -> Node {
        Node::folder(
            CHROME_ROOT,
            "",
            vec![Node::folder(
                CHROME_BAR,
                "Bar",
                vec![Node::bookmark("c1", "A", "https://a")],
            )],
        )
    }

    fn ff_tree(children: Vec<Node>) -> Node {
        Node::folder(
            "root________",
            "",
            vec![Node::folder("toolbar_____", "Toolbar", children)],
        )
    }

    fn connected() -> Engine {
        let mut e = Engine::new(Persisted::default());
        e.handle(Event::Connected(Browser::Chrome));
        e.handle(Event::Connected(Browser::Firefox));
        e
    }

    fn sent(out: &[Out]) -> Vec<(Browser, &ToBrowser)> {
        out.iter()
            .filter_map(|o| if let Out::Send(b, m) = o { Some((*b, m)) } else { None })
            .collect()
    }

    /// Drives a connected engine up to the point where it sent an Apply.
    fn until_apply(e: &mut Engine, ff: Node) -> Vec<Out> {
        e.handle(Event::Msg(Browser::Chrome, ToApp::Tree { root: chrome_tree() }));
        e.handle(Event::Msg(Browser::Firefox, ToApp::Tree { root: ff }))
    }

    #[test]
    fn waits_until_both_browsers_are_connected() {
        let mut e = Engine::new(Persisted::default());
        let out = e.handle(Event::Connected(Browser::Chrome));
        assert_eq!(out, vec![Out::Status(Status::Waiting(vec![Browser::Firefox]))]);
    }

    #[test]
    fn full_cycle_creates_bookmark_then_verifies() {
        let mut e = Engine::new(Persisted::default());
        e.handle(Event::Connected(Browser::Chrome));
        let out = e.handle(Event::Connected(Browser::Firefox));
        assert_eq!(sent(&out), vec![(Browser::Chrome, &ToBrowser::RequestTree)]);

        let out = e.handle(Event::Msg(Browser::Chrome, ToApp::Tree { root: chrome_tree() }));
        assert_eq!(sent(&out), vec![(Browser::Firefox, &ToBrowser::RequestTree)]);

        // Firefox is empty: one Create, no removals, so no confirmation needed.
        let out = e.handle(Event::Msg(Browser::Firefox, ToApp::Tree { root: ff_tree(vec![]) }));
        assert!(matches!(sent(&out)[0], (Browser::Firefox, ToBrowser::Apply { .. })));

        let created = HashMap::from([("c1".to_string(), "f1".to_string())]);
        let out = e.handle(Event::Msg(
            Browser::Firefox,
            ToApp::Applied {
                created,
                failed: vec![],
            },
        ));
        assert!(out.contains(&Out::Save));
        assert_eq!(sent(&out), vec![(Browser::Firefox, &ToBrowser::RequestTree)]);

        // Verification pass: Firefox now matches, so we're in sync.
        let out = e.handle(Event::Msg(
            Browser::Firefox,
            ToApp::Tree {
                root: ff_tree(vec![Node::bookmark("f1", "A", "https://a")]),
            },
        ));
        assert!(out.contains(&Out::Status(Status::InSync { changes: 1 })));
        assert!(e.persisted().onboarded);
    }

    #[test]
    fn first_sync_with_deletions_needs_confirmation_and_recomputes() {
        let mut e = connected();
        let extra = || ff_tree(vec![Node::bookmark("fx", "Only in Firefox", "https://x")]);
        let out = until_apply(&mut e, extra());
        assert!(out.contains(&Out::Status(Status::NeedsConfirm { removals: 1 })));
        assert!(sent(&out).is_empty());

        // Confirming starts a fresh cycle instead of replaying stale ops.
        let out = e.handle(Event::Confirm);
        assert_eq!(sent(&out), vec![(Browser::Chrome, &ToBrowser::RequestTree)]);
        let out = until_apply(&mut e, extra());
        assert!(matches!(sent(&out)[0], (Browser::Firefox, ToBrowser::Apply { .. })));
    }

    #[test]
    fn existing_firefox_bookmark_is_adopted_not_duplicated() {
        let mut e = connected();
        let out = until_apply(&mut e, ff_tree(vec![Node::bookmark("f1", "A", "https://a")]));
        assert!(out.contains(&Out::Status(Status::InSync { changes: 0 })));
        assert_eq!(e.persisted().map.get("c1"), Some(&"f1".to_string()));
    }

    #[test]
    fn sync_now_during_apply_does_not_lose_created_ids() {
        let mut e = connected();
        until_apply(&mut e, ff_tree(vec![]));
        // User clicks "Sync now" while Firefox is applying: must not restart.
        let out = e.handle(Event::SyncNow);
        assert!(sent(&out).is_empty());
        let created = HashMap::from([("c1".to_string(), "f1".to_string())]);
        e.handle(Event::Msg(
            Browser::Firefox,
            ToApp::Applied {
                created,
                failed: vec![],
            },
        ));
        assert_eq!(e.persisted().map.get("c1"), Some(&"f1".to_string()));
        // After verifying, the queued cycle runs.
        let out = e.handle(Event::Msg(
            Browser::Firefox,
            ToApp::Tree {
                root: ff_tree(vec![Node::bookmark("f1", "A", "https://a")]),
            },
        ));
        assert_eq!(sent(&out), vec![(Browser::Chrome, &ToBrowser::RequestTree)]);
    }

    #[test]
    fn late_applied_after_error_still_records_ids() {
        let mut e = connected();
        until_apply(&mut e, ff_tree(vec![]));
        e.handle(Event::Msg(Browser::Chrome, ToApp::Error { message: "boom".into() }));
        let created = HashMap::from([("c1".to_string(), "f1".to_string())]);
        let out = e.handle(Event::Msg(
            Browser::Firefox,
            ToApp::Applied {
                created,
                failed: vec![],
            },
        ));
        assert!(out.contains(&Out::Save));
        assert_eq!(e.persisted().map.get("c1"), Some(&"f1".to_string()));
    }

    #[test]
    fn firefox_reconnect_during_apply_restarts() {
        let mut e = connected();
        until_apply(&mut e, ff_tree(vec![]));
        let out = e.handle(Event::Connected(Browser::Firefox));
        assert_eq!(sent(&out), vec![(Browser::Chrome, &ToBrowser::RequestTree)]);
    }

    #[test]
    fn change_during_sync_triggers_another_cycle() {
        let mut e = connected();
        e.handle(Event::Msg(Browser::Chrome, ToApp::Tree { root: chrome_tree() }));
        e.handle(Event::Msg(Browser::Chrome, ToApp::Changed)); // mid-cycle
        let synced = ff_tree(vec![Node::bookmark("f1", "A", "https://a")]);
        let out = e.handle(Event::Msg(Browser::Firefox, ToApp::Tree { root: synced }));
        assert_eq!(sent(&out), vec![(Browser::Chrome, &ToBrowser::RequestTree)]);
    }

    #[test]
    fn firefox_change_while_idle_starts_a_cycle() {
        let mut e = connected();
        until_apply(&mut e, ff_tree(vec![Node::bookmark("f1", "A", "https://a")])); // in sync
        let out = e.handle(Event::Msg(Browser::Firefox, ToApp::Changed));
        assert_eq!(sent(&out), vec![(Browser::Chrome, &ToBrowser::RequestTree)]);
    }

    #[test]
    fn later_batches_get_placeholders_resolved() {
        let mut e = connected();
        e.phase = Phase::Applying(vec![vec![Op::Create {
            parent: "new:c9".into(),
            index: 0,
            node: Node::bookmark("c10", "x", "https://x"),
        }]]);
        let created = HashMap::from([("c9".to_string(), "f9".to_string())]);
        let out = e.handle(Event::Msg(
            Browser::Firefox,
            ToApp::Applied {
                created,
                failed: vec![],
            },
        ));
        match sent(&out)[0] {
            (_, ToBrowser::Apply { ops }) => assert!(matches!(&ops[0], Op::Create { parent, .. } if parent == "f9")),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn batches_split_by_size() {
        let ops: Vec<Op> = (0..30_000)
            .map(|i| Op::Create {
                parent: "p".into(),
                index: i,
                node: Node::bookmark(&format!("c{i}"), "title", "https://example.com/some/path"),
            })
            .collect();
        let batches = batch(ops).unwrap();
        assert!(batches.len() > 1);
        assert_eq!(batches.iter().map(Vec::len).sum::<usize>(), 30_000);
    }
}
