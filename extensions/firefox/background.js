// Mirrorfox, Firefox side: applies the operations computed by the app so that
// Firefox's bookmarks match Chrome's. Firefox is a mirror: local edits are overwritten.
const HOST = "dev.mirrorfox.host";
const SEPARATOR_URL = "separator:"; // Chrome has no separators; the app will delete them.

let port = null;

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

// Creates `node` (and its subtree) and records chromeId -> firefoxId in `created`.
async function createNode(parentId, index, node, created) {
  const info = { parentId, index, title: node.title };
  if (node.url) info.url = node.url;
  const made = await browser.bookmarks.create(info);
  created[node.id] = made.id;
  const children = node.children || [];
  for (let i = 0; i < children.length; i++) {
    await createNode(made.id, i, children[i], created);
  }
}

async function applyOp(op, created) {
  switch (op.op) {
    case "create":
      return createNode(op.parent, op.index, op.node, created);
    case "update": {
      const changes = { title: op.title };
      if (op.url) changes.url = op.url;
      return browser.bookmarks.update(op.id, changes);
    }
    case "move":
      return browser.bookmarks.move(op.id, { parentId: op.parent, index: op.index });
    case "remove":
      return browser.bookmarks.removeTree(op.id);
  }
}

async function apply(ops) {
  const created = {};
  // Ops must run strictly in order: indexes depend on the previous ops.
  for (const op of ops) {
    try {
      await applyOp(op, created);
    } catch (e) {
      // Keep going: one bad bookmark shouldn't block the rest. The app re-checks
      // the tree afterwards and will report if Firefox didn't converge.
      console.warn("Mirrorfox: op failed", op, e);
    }
  }
  send({ type: "applied", created });
}

function connect() {
  if (port) return;
  try {
    port = browser.runtime.connectNative(HOST);
  } catch (e) {
    port = null;
    setTimeout(connect, 5000);
    return;
  }
  port.onMessage.addListener((msg) => {
    if (msg.type === "request_tree") sendTree().catch((e) => send({ type: "error", message: String(e) }));
    else if (msg.type === "apply") apply(msg.ops);
  });
  port.onDisconnect.addListener(() => {
    port = null;
    setTimeout(connect, 5000);
  });
  send({ type: "hello", browser: "firefox" });
}

connect();
