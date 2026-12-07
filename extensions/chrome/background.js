// Mirrorfox, Chrome side: read-only. Sends the bookmark tree to the app on request
// and tells it when something changed. Never modifies bookmarks.
const HOST = "dev.mirrorfox.host";
const DEBOUNCE_MS = 1500;
const RETRY_MIN_MS = 2000;
const RETRY_MAX_MS = 60000;

// Chrome < 134 has no `folderType`; fall back to the historical ids.
const LEGACY_FOLDER_TYPE = { 1: "bookmarks-bar", 2: "other", 3: "mobile" };
const MIRRORED_TYPES = ["bookmarks-bar", "other", "mobile"];

let port = null;
let debounce = null;
let retryDelay = RETRY_MIN_MS;
let retryTimer = null;

function toNode(n) {
  const node = { id: n.id, title: n.title || "" };
  if (n.url) node.url = n.url;
  else node.children = (n.children || []).map(toNode);
  return node;
}

// Builds the tree the app expects: a synthetic root whose children are named
// after folderType. Chrome can have two folders of the same type (local and
// account-synced); their contents are merged, account-synced first.
function normalize(root) {
  const groups = Object.fromEntries(MIRRORED_TYPES.map((t) => [t, []]));
  const tops = [...(root.children || [])].sort((a, b) => Number(b.syncing === true) - Number(a.syncing === true));
  for (const top of tops) {
    const type = top.folderType || LEGACY_FOLDER_TYPE[top.id];
    if (!groups[type]) continue; // "managed" (set by an administrator) or unknown
    groups[type].push(...(top.children || []).map(toNode));
  }
  return {
    id: "root",
    title: "",
    children: MIRRORED_TYPES.map((t) => ({ id: t, title: t, children: groups[t] })),
  };
}

function send(msg) {
  if (port) port.postMessage(msg);
}

async function sendTree() {
  const [root] = await chrome.bookmarks.getTree();
  send({ type: "tree", root: normalize(root) });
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
    port = chrome.runtime.connectNative(HOST);
  } catch (e) {
    port = null;
    scheduleReconnect();
    return;
  }
  port.onMessage.addListener((msg) => {
    // The host reports "Mirrorfox app is not running" as an error and exits;
    // anything else means the app is there, so reset the backoff.
    if (msg.type !== "error") retryDelay = RETRY_MIN_MS;
    if (msg.type === "request_tree") sendTree().catch((e) => send({ type: "error", message: String(e) }));
  });
  port.onDisconnect.addListener(() => {
    void chrome.runtime.lastError; // mark as checked
    port = null;
    scheduleReconnect();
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

// Chrome may stop the service worker (timers die with it); these wake it up.
chrome.runtime.onStartup.addListener(connect);
chrome.runtime.onInstalled.addListener(connect);
chrome.alarms.create("mirrorfox-keepalive", { periodInMinutes: 1 });
chrome.alarms.onAlarm.addListener(connect);
connect();
