import { $, badge, el } from "./dom.js";
import { api, run } from "./api.js";
import { button } from "./form.js";
import { morph, setText } from "./morph.js";
import { SortableTable } from "./sort.js";
import { ago, ipToInt } from "./util.js";

const NEW_FOR_SECS = 86400;

let snapshot = { now: 0, devices: [] };

export async function loadDevices() {
  snapshot = await api("GET", "/api/devices");
  renderDevices();
  renderVendorStatus(snapshot.vendors);
}

function renderVendorStatus({ prefixes, updated_at, error }) {
  const node = $("#vendor-status");
  node.classList.toggle("warn", Boolean(error));
  if (error) setText(node, `The vendor list could not be updated: ${error}${prefixes ? "" : ". Vendors stay empty until it can."}`);
  else if (!prefixes) setText(node, "The vendor list has not been downloaded yet.");
  else setText(node, `Vendors from the IEEE registry as of ${new Date(updated_at * 1000).toLocaleDateString()}.`);
}

function vendor(device) {
  return device.vendor || (device.private ? "private address" : "");
}

function matches(device, filter) {
  return !filter || [device.hostname || "", vendor(device), device.ip, device.mac].some((v) => v.toLowerCase().includes(filter));
}

const table = new SortableTable(
  [(d) => d.hostname, vendor, (d) => ipToInt(d.ip), (d) => d.mac, (d) => d.first_seen, (d) => (d.online ? Infinity : d.last_seen), null],
  { column: 5, descending: true },
  () => renderDevices(),
).attach($("#device-rows").closest("table"));

export function renderDevices() {
  const filter = $("#device-filter").value.trim().toLowerCase();
  const showOffline = $("#device-offline").checked;
  const since = (secs) => `${ago(Math.max(0, snapshot.now - secs))} ago`;
  const rows = table
    .sort(snapshot.devices.filter((d) => (showOffline || d.online) && matches(d, filter)))
    .map((d) =>
      el(
        "tr",
        { class: d.online ? "" : "inactive", "data-key": d.mac },
        el(
          "td",
          {},
          el(
            "div",
            { class: "tags" },
            d.hostname ? el("span", {}, d.hostname) : null,
            snapshot.now - d.first_seen < NEW_FOR_SECS ? badge("new", "warn") : null,
            d.reserved ? badge("reserved") : null,
          ),
        ),
        el("td", { class: d.vendor ? "" : "muted" }, vendor(d)),
        el("td", { class: "mono" }, d.ip),
        el("td", { class: "mono" }, d.mac),
        el("td", {}, since(d.first_seen)),
        el("td", {}, d.online ? badge("online", "ok") : since(d.last_seen)),
        el("td", {}, d.online ? null : button("trash-2", "Remove", { class: "danger", onclick: () => remove(d) })),
      ),
    );
  morph($("#device-rows"), ...rows);
  $("#device-empty").hidden = rows.length > 0;
}

function remove(device) {
  const name = device.hostname ? `${device.hostname} (${device.mac})` : device.mac;
  if (!confirm(`Remove ${name}?`)) return;
  run(async () => {
    await api("DELETE", `/api/devices/${encodeURIComponent(device.mac)}`);
    await loadDevices();
  }, `Removed ${name}`);
}
