// Mirrorfox, Chrome side: read-only. Sends the bookmark tree to the app on request
// and tells it when something changed. Never modifies bookmarks.
const HOST = "dev.mirrorfox.host";
const DEBOUNCE_MS = 1500;

let port = null;
let debounce = null;

function toNode(n) {
  const node = { id: n.id, title: n.title || "" };
  if (n.url) node.url = n.url;
  else node.children = (n.children || []).map(toNode);
  return node;
}

function send(msg) {
  if (port) port.postMessage(msg);
}

async function sendTree() {
  const [root] = await chrome.bookmarks.getTree();
  send({ type: "tree", root: toNode(root) });
}

function connect() {
  if (port) return;
  try {
    port = chrome.runtime.connectNative(HOST);
  } catch (e) {
    port = null;
    return;
  }
  port.onMessage.addListener((msg) => {
    if (msg.type === "request_tree") sendTree().catch((e) => send({ type: "error", message: String(e) }));
    // The host reports "Mirrorfox app is not running" as an error message; ignore it.
  });
  port.onDisconnect.addListener(() => {
    void chrome.runtime.lastError; // mark as checked
    port = null;
    setTimeout(connect, 5000);
  });
  send({ type: "hello", browser: "chrome" });
}

function notifyChanged() {
  clearTimeout(debounce);
  debounce = setTimeout(() => send({ type: "changed" }), DEBOUNCE_MS);
}

for (const ev of ["onCreated", "onRemoved", "onChanged", "onMoved", "onChildrenReordered", "onImportEnded"]) {
  chrome.bookmarks[ev].addListener(notifyChanged);
}

// The service worker can be stopped by Chrome; these wake it up and reconnect.
chrome.runtime.onStartup.addListener(connect);
chrome.runtime.onInstalled.addListener(connect);
chrome.alarms.create("mirrorfox-keepalive", { periodInMinutes: 0.5 });
chrome.alarms.onAlarm.addListener(connect);
connect();
