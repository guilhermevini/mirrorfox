// Mirrorfox, Firefox side: applies the operations computed by the app so that
// Firefox's bookmarks match Chrome's. Firefox is a mirror: local edits are
// reported to the app, which puts Chrome's version back.
const HOST = "dev.mirrorfox.host";
const SEPARATOR_URL = "separator:"; // Chrome has no separators; the app will delete them.
const PLACEHOLDER = "new:"; // "new:<chrome id>" = node created earlier in this batch
const DEBOUNCE_MS = 1500;
const QUIET_AFTER_APPLY_MS = 2000; // ignore the events our own changes produce
const RETRY_MIN_MS = 2000;
const RETRY_MAX_MS = 60000;

let port = null;
let queue = Promise.resolve(); // messages are handled strictly one at a time
let applying = false;
let quietUntil = 0;
let debounce = null;
let retryDelay = RETRY_MIN_MS;
let retryTimer = null;

function toNode(n) {
  if (n.type === "separator") return { id: n.id, title: "", url: SEPARATOR_URL };
  const node = { id: n.id, title: n.title || "" };
  if (n.type === "bookmark" || n.url) node.url = n.url;
  else node.children = (n.children || []).map(toNode);
  return node;
}

function send(msg) {
  if (port) port.postMessage(msg);
}

async function sendTree() {
  const [root] = await browser.bookmarks.getTree();
  send({ type: "tree", root: toNode(root) });
}

async function applyOp(op, created) {
  const resolve = (id) => (id.startsWith(PLACEHOLDER) ? created[id.slice(PLACEHOLDER.length)] ?? id : id);
  switch (op.op) {
    case "create": {
      const info = { parentId: resolve(op.parent), index: op.index, title: op.node.title };
      if (op.node.url) info.url = op.node.url;
      const made = await browser.bookmarks.create(info);
      created[op.node.id] = made.id;
      return;
    }
    case "update": {
      const changes = { title: op.title };
      if (op.url) changes.url = op.url;
      return browser.bookmarks.update(op.id, changes);
    }
    case "move":
      return browser.bookmarks.move(op.id, { parentId: resolve(op.parent), index: op.index });
    case "remove": {
      // removeTree is for folders; bookmarks and separators use remove.
      const [node] = await browser.bookmarks.get(op.id);
      return node.type === "folder" ? browser.bookmarks.removeTree(op.id) : browser.bookmarks.remove(op.id);
    }
  }
}

async function apply(ops) {
  const created = {};
  const failed = [];
  applying = true;
  try {
    // Ops must run in order: indexes and placeholders depend on earlier ops.
    for (const op of ops) {
      try {
        await applyOp(op, created);
      } catch (e) {
        // Keep going: one bad bookmark shouldn't block the rest. The app
        // re-checks the tree afterwards and reports if Firefox didn't converge.
        console.warn("Mirrorfox: op failed", op, e);
        failed.push(`${op.op} ${op.id || op.node?.url || op.node?.title || ""}: ${e}`);
      }
    }
  } finally {
    applying = false;
    quietUntil = Date.now() + QUIET_AFTER_APPLY_MS;
  }
  send({ type: "applied", created, failed });
}

async function handle(msg) {
  if (msg.type !== "error") retryDelay = RETRY_MIN_MS;
  if (msg.type === "request_tree") await sendTree();
  else if (msg.type === "apply") await apply(msg.ops);
}

function scheduleReconnect() {
  if (retryTimer) return;
  retryTimer = setTimeout(() => {
    retryTimer = null;
    connect();
  }, retryDelay);
  retryDelay = Math.min(retryDelay * 2, RETRY_MAX_MS);
}

function connect() {
  if (port) return;
  try {
    port = browser.runtime.connectNative(HOST);
  } catch (e) {
    port = null;
    scheduleReconnect();
    return;
  }
  port.onMessage.addListener((msg) => {
    queue = queue.then(() => handle(msg)).catch((e) => send({ type: "error", message: String(e) }));
  });
  port.onDisconnect.addListener(() => {
    port = null;
    scheduleReconnect();
  });
  send({ type: "hello", browser: "firefox" });
}

// Someone edited the mirror by hand: let the app restore Chrome's version.
function notifyChanged() {
  if (applying || Date.now() < quietUntil) return;
  clearTimeout(debounce);
  debounce = setTimeout(() => send({ type: "changed" }), DEBOUNCE_MS);
}

for (const ev of ["onCreated", "onRemoved", "onChanged", "onMoved"]) {
  browser.bookmarks[ev]?.addListener(notifyChanged);
}

connect();
