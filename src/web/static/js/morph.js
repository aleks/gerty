import { moveListeners } from "./dom.js";

// Like `replaceChildren`, but keeps unchanged nodes so a text selection survives a refresh.
export function morph(container, ...children) {
  const next = document.createDocumentFragment();
  next.append(...children.filter((c) => c != null));
  morphChildren(container, next);
}

export function setText(node, text) {
  if (node.textContent !== text) node.textContent = text;
}

function morphChildren(parent, source) {
  const next = [...source.childNodes];
  const wanted = new Set(next.map(keyOf));
  const keyed = new Map();
  for (const child of [...parent.childNodes]) {
    const key = keyOf(child);
    if (key == null) continue;
    if (wanted.has(key)) keyed.set(key, child);
    else child.remove();
  }
  let cursor = parent.firstChild;
  for (const node of next) {
    const key = keyOf(node);
    const match = key == null ? cursor && keyOf(cursor) == null && cursor : keyed.get(key);
    if (!match || match.nodeName !== node.nodeName) {
      parent.insertBefore(node, cursor);
      continue;
    }
    keyed.delete(key);
    update(match, node);
    if (match === cursor) cursor = cursor.nextSibling;
    else parent.insertBefore(match, cursor);
  }
  while (cursor) {
    const after = cursor.nextSibling;
    cursor.remove();
    cursor = after;
  }
}

function keyOf(node) {
  return node.dataset?.key;
}

function update(old, next) {
  if (!(old instanceof Element)) {
    if (old.data !== next.data) old.data = next.data;
    return;
  }
  const keep = (name) => name === "style" || (name === "open" && old.nodeName === "DETAILS");
  for (const { name } of [...old.attributes]) if (!next.hasAttribute(name) && !keep(name)) old.removeAttribute(name);
  for (const { name, value } of next.attributes) if (name !== "style" && old.getAttribute(name) !== value) old.setAttribute(name, value);
  // The Content-Security-Policy blocks style attributes, but not the CSSOM.
  if (old.style.cssText !== next.style.cssText) old.style.cssText = next.style.cssText;
  moveListeners(next, old);
  morphChildren(old, next);
}
