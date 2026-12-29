import { port } from "./config.js";

const frame = document.querySelector("iframe");
let shown;

async function show() {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  const url = tab?.url ?? "";
  if (url === shown) return;
  shown = url;
  frame.src = `http://127.0.0.1:${port}/?arg=${encodeURIComponent(url)}`;
}

chrome.tabs.onActivated.addListener(show);
chrome.tabs.onUpdated.addListener((_id, change, tab) => {
  if (change.url && tab.active) show();
});
show();
