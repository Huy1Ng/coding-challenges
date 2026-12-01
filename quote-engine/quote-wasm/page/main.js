// The order form: builds a JSON line from the fields, sends it to the wasm engine, shows the output line and keeps a history. `bundle.py` inlines it into the page; "quote-wasm" is the wasm-bindgen glue, mapped by the page's import map.
import init, { QuoteEngine, names } from "quote-wasm";

const $ = (id) => document.getElementById(id);
const form = $("form");
const field = (name) => form.elements.namedItem(name);
const NUMBERS = ["weight_g", "length_cm", "width_cm", "height_cm"];

let engine;

// The line as the fields say: empty fields are left out, strings are JSON-escaped, numbers go in as typed (raw JSON).
function buildLine() {
  const parts = [];
  const str = (key, value) => value !== "" && parts.push(`${JSON.stringify(key)}: ${JSON.stringify(value)}`);
  str("order_id", field("order_id").value);
  str("created_at", field("created_at").value);
  for (const side of ["from", "to"]) {
    const address = [];
    for (const key of ["province", "district", "ward"]) {
      const value = field(`${side}.${key}`).value.trim();
      if (value !== "") address.push(`${JSON.stringify(key)}: ${JSON.stringify(value)}`);
    }
    parts.push(`${JSON.stringify(side)}: {${address.join(", ")}}`);
  }
  for (const key of NUMBERS) {
    const raw = field(key).value.trim();
    if (raw !== "") parts.push(`${JSON.stringify(key)}: ${raw}`);
  }
  return `{${parts.join(", ")}}`;
}

function refreshLine() {
  $("line").value = buildLine();
  $("error").textContent = "";
}

// `order-0009` → `order-0010`, keeping the zero padding; an id without a trailing number stays.
function nextId(id) {
  const m = /^(.*?)(\d+)$/.exec(id);
  if (!m) return id;
  const [, prefix, digits] = m;
  return prefix + String(Number(digits) + 1).padStart(digits.length, "0");
}

function addHistory(id, cls, text) {
  const li = document.createElement("li");
  const idSpan = document.createElement("span");
  idSpan.className = "id";
  idSpan.textContent = id;
  const what = document.createElement("span");
  what.className = cls;
  what.textContent = text;
  li.append(idSpan, what);
  $("history").prepend(li);
}

function summary(out) {
  const dup = out.duplicate ? " (duplicate, replayed)" : "";
  if (out.status === "quoted") {
    const km = out.distance_km === null ? "" : `, ${out.distance_km} km`;
    return [out.duplicate ? "duplicate" : "quoted", `quoted ${out.lane} ${out.total.toLocaleString("vi-VN")} ₫${km}, pickup ${out.pickup_date}, by ${out.promised_date}${dup}`];
  }
  return [out.duplicate ? "duplicate" : "rejected", `rejected ${out.reason}${dup}`];
}

function send(event) {
  event.preventDefault();
  const line = $("line").value.trim();
  let id = "?";
  try {
    id = JSON.parse(line).order_id ?? "?"; // for the history only: the engine judges the line
  } catch {}
  try {
    const out = JSON.parse(engine.handle(line));
    $("result").textContent = JSON.stringify(out, null, 2);
    $("error").textContent = "";
    addHistory(id, ...summary(out));
    if (!out.duplicate && id === field("order_id").value) {
      field("order_id").value = nextId(id);
      refreshLine();
    }
  } catch (e) {
    const message = e instanceof Error ? e.message : String(e);
    $("result").textContent = `error: ${message}`;
    addHistory(id, "rejected", `error: ${message}`);
    $("error").textContent = "Line refused; nothing changed. The CLI would stop here, the page goes on.";
  }
}

function reset() {
  engine?.free();
  engine = new QuoteEngine();
  $("history").replaceChildren();
  $("result").textContent = "—";
  refreshLine();
}

function fillList(id, values) {
  $(id).replaceChildren(...values.map((v) => Object.assign(document.createElement("option"), { value: v })));
}

// The wasm bytes sit in the page as base64, so the page needs no server.
const wasm = Uint8Array.from(atob($("wasm").textContent.trim()), (c) => c.charCodeAt(0));
await init({ module_or_path: wasm });
const { provinces, districts, wards } = JSON.parse(names());
fillList("provinces", provinces);
fillList("districts", districts);
fillList("wards", wards);
form.addEventListener("input", (e) => e.target.id !== "line" && refreshLine());
form.addEventListener("submit", send);
$("reset").addEventListener("click", reset);
$("reset").disabled = false;
reset();
$("send").disabled = false;
