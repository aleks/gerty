import { el } from "./dom.js";
import { morph } from "./morph.js";

// A table on wide screens and a list of cards on narrow ones; the stylesheet shows one of them.
// Every item has a name, a tag and numbers: `row(item)` gives `[name, tag, ...numbers]` and
// `card(item)` gives `[name, tag, summary]`. A `sorter` orders the items and makes the headers sort.
export function responsiveTable(container, { headers, items, row, card, empty, sorter, key = () => null }) {
  if (!items.length) return morph(container, el("p", { class: "hint empty" }, empty));
  if (sorter) items = sorter.sort(items);
  const cell = (content, i) => el("td", { class: i > 1 ? "num" : "" }, ...[content].flat());
  const head = el("thead", {}, el("tr", {}, ...headers.map((h, i) => el("th", { class: i > 1 ? "num" : "" }, h))));
  const rows = items.map((item) => el("tr", { "data-key": key(item) }, ...row(item).map(cell)));
  const cards = items.map((item) => {
    const [name, tag, summary] = card(item);
    return el("div", { class: "uprow", "data-key": key(item) }, el("div", {}, el("span", {}, ...[name].flat()), tag), el("small", {}, summary));
  });
  const table = el("table", { class: "uptable" }, head, el("tbody", {}, ...rows));
  sorter?.attach(table);
  morph(container, table, el("div", { class: "uplist" }, ...cards));
}
