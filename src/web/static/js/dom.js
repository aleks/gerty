export const $ = (selector, root = document) => root.querySelector(selector);

const listeners = new WeakMap();

export function moveListeners(from, to) {
  for (const [type, fn] of listeners.get(to) ?? []) to.removeEventListener(type, fn);
  for (const [type, fn] of listeners.get(from) ?? []) to.addEventListener(type, fn);
  listeners.set(to, listeners.get(from));
}

function on(node, type, fn) {
  node.addEventListener(type, fn);
  listeners.set(node, [...(listeners.get(node) ?? []), [type, fn]]);
}

export function el(tag, attrs = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(attrs)) {
    if (value == null || value === false) continue;
    if (key.startsWith("on")) on(node, key.slice(2), value);
    else node.setAttribute(key, value === true ? "" : value);
  }
  for (const child of children) if (child != null) node.append(child);
  return node;
}

export function setIcons(root = document) {
  for (const node of root.querySelectorAll("[data-icon]")) setIcon(node, node.dataset.icon);
}

export function icon(name) {
  return setIcon(el("span", { class: "icon", "aria-hidden": "true" }), name);
}

// Set through the CSSOM: the Content-Security-Policy blocks style attributes.
export function setIcon(node, name) {
  node.style.setProperty("--icon", `url("/icons/${name}.svg")`);
  return node;
}

export function badge(text, kind = "") {
  return el("span", { class: `badge ${kind}` }, text);
}
