// Atlas interface: home, tree, road and progress views over /api/data.
import { renderMd } from "./markdown";
import { habits, moved, pace, shiftDay } from "./pace";
import { openSettings, refreshSettings, settingsKey } from "./settings";
import type { Data, DayView, History, Metric, Milestone, Node, Part, PlanEntry, Point, Today } from "./types";
import { tick, $, $$, DAYS, MONTHS, bar, color, dlabel, esc, gaps, inline, norm, parseISO, pct, rel, whole } from "./util";

type View = "home" | "tree" | "road" | "progress";
type Tab = "overview" | "note";
const VIEWS: View[] = ["home", "tree", "road", "progress"];

const S = {
  logAll: false,
  data: null as Data | null,
  view: "home" as View,
  sel: "",
  psel: "",                        // card picked in the progress view
  tab: "overview" as Tab,
  notePath: "" as string,          // a linked note opened from inside another note
  open: new Set<string>(),
  notes: new Map<string, string>(),
  unfolded: new Set<string>(),     // long lines the user opened; they stay open across live updates
  lastSync: 0,
  error: "",
  day: "",                         // the day shown on home ("" = today)
  history: {} as History, historyTag: "",
  days: [] as DayView[], daysTag: "",   // every day but today
  find: "",                        // words to show in the note just opened from the search
  range: "1m" as Range,            // chart range in the detail view
};
type Range = "1d" | "1w" | "1m" | "1y" | "all";
const RANGES: Range[] = ["1d", "1w", "1m", "1y", "all"];

const D = (): Data => S.data!;
const N = (id: string): Node => D().nodes[id];
function ancestors(id: string): Node[] {
  const out: Node[] = [];
  let n = N(id);
  while (n && n.parent) { n = N(n.parent); out.unshift(n); }
  return out;
}
const obsidian = (path: string) =>
  `obsidian://open?vault=${encodeURIComponent(D().vault_name)}&file=${encodeURIComponent(path.replace(/\.md$/, ""))}`;

// ------------------------------------------------------------ data (live)
async function load(tag: string, wait: number): Promise<void> {
  const r = await fetch(`/api/data?tag=${encodeURIComponent(tag)}&wait=${wait}`, { cache: "no-store", signal: AbortSignal.timeout((wait + 10) * 1000) });
  if (r.status === 401) location.reload();     // the password changed: the server shows its sign-in page
  if (!r.ok) throw new Error(`HTTP ${r.status}`);
  const j = await r.json();
  S.lastSync = Date.now();
  S.error = "";
  if (j.unchanged) return;
  const first = !S.data;
  S.data = j as Data;
  S.notes.clear();
  void loadHistory();
  void loadDays();
  applyTheme();
  clock();
  if (!S.sel || !D().nodes[S.sel]) S.sel = D().root ?? "";
  if (first && D().root) S.open.add(D().root!);
  if (first) route(); else render(true, true);
  if (first && location.search.includes("bench")) bench();
}

/** The dated progress record grows with time, so it is only fetched when it changed. */
async function loadHistory(): Promise<void> {
  const tag = D().history_tag ?? "";
  if (tag === S.historyTag) return;
  const r = await fetch("/api/history").catch(() => null);
  if (!r?.ok) return;            // tried again with the next change
  S.history = await r.json() as History;
  S.historyTag = tag;
  render(true, true);
}

/** The days before and after today: half of the data, and most updates do not touch them. */
async function loadDays(): Promise<void> {
  const tag = D().days_tag ?? "";
  if (tag === S.daysTag) return;
  const r = await fetch("/api/days").catch(() => null);
  if (!r?.ok) return;            // tried again with the next change
  S.days = await r.json() as DayView[];
  S.daysTag = tag;
  if (S.view === "home") render(true, true);
}

/** `?bench`: time each view's render and print it to the console (used to check the speed targets). */
function bench(): void {
  const out: string[] = [];
  for (const v of VIEWS) {
    S.view = v;
    const t: number[] = [];
    for (let i = 0; i < 10; i++) { const a = performance.now(); render(); t.push(performance.now() - a); }
    t.sort((a, b) => a - b);
    out.push(`${v} median ${t[5].toFixed(1)} ms max ${t[9].toFixed(1)} ms`);
  }
  console.log("ATLAS_BENCH " + out.join(" | "));
}

async function live(): Promise<void> {
  for (;;) {
    try {
      await load(S.data?.tag ?? "", S.data ? 25 : 0);
    } catch (e) {
      S.error = String(e instanceof Error ? e.message : e);
      syncLine();
      await new Promise(r => setTimeout(r, 5000));
    }
    syncLine();
  }
}

function applyTheme(): void {
  for (const [k, v] of Object.entries(D().theme.colors)) document.documentElement.style.setProperty(`--${k}`, v);
}

function syncLine(): void {
  const el = $("#sync");
  if (!el) return;
  if (S.error) { el.innerHTML = `<span class="bad">offline (${esc(S.error)})</span> · showing the last data`; return; }
  if (!S.data) return;
  const ago = Math.round((Date.now() - S.lastSync) / 1000);
  const probs = D().problems.length ? ` · <a class="warn" data-cfg title="${esc(D().problems.join("\n"))}">${D().problems.length} config problem(s)</a>` : "";
  const c = D().claude;
  const claude = c ? ` · <a data-cfg title="${esc(c.requests.join("\n") || "nothing to fix")}">claude on${c.requests.length ? `, ${c.requests.length} to fix` : ""}</a> · <a data-ask title="${esc((c.asks ?? []).join("\n") || "a line for Claude: add, change or fix something here")}">tell claude${c.asks?.length ? ` (${c.asks.length} waiting)` : ""}</a>` : "";
  el.innerHTML = `<span class="ok">●</span> live · checked ${ago < 3 ? "just now" : ago + "s ago"} · theme ${esc(D().theme.name)}${claude}${probs}`;
}

function now(): Date {
  try { if (D().pinned) return new Date(D().generated); } catch { /* no data yet */ }
  return new Date();
}

let lastMinute = "";
function clock(): void {
  const d = now();
  const hm = `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
  $("#clock")!.textContent = `${DAYS[d.getDay()]} ${d.getDate()} ${MONTHS[d.getMonth()]} ${d.getFullYear()} · ${hm}`;
  // Plan items change state as their time passes: redraw the home view once a minute.
  if (hm !== lastMinute) { const first = !lastMinute; lastMinute = hm; if (!first && S.data && S.view === "home") render(true); }
}

// ------------------------------------------------------------ routing
function go(view: View, sel?: string, tab: Tab = "overview"): void {
  const id = view === "progress" ? (sel ?? "") : (sel ?? S.sel);
  const withSel = view === "tree" || (view === "progress" && id);
  const h = withSel ? `#${view}/${encodeURIComponent(id)}${tab === "note" ? ":note" : ""}` : `#${view}`;
  if (location.hash !== h) location.hash = h; else route();
}

function route(): void {
  if (!S.data) return;
  const h = decodeURIComponent(location.hash.slice(1)) || "home";
  const [view, ...rest] = h.split("/");
  S.view = (VIEWS as string[]).includes(view) ? (view as View) : "home";
  if (S.view === "progress") S.psel = "";
  if ((S.view === "tree" || S.view === "progress") && rest.length) {
    const [id, tab] = rest.join("/").split(":");
    if (D().nodes[id]) {
      const cur = S.view === "tree" ? S.sel : S.psel;
      if (id !== cur) S.notePath = "";
      if (S.view === "tree") { S.sel = id; ancestors(id).forEach(a => S.open.add(a.id)); }
      else S.psel = id;
    }
    S.tab = tab === "note" ? "note" : "overview";
    if (S.tab === "overview") S.notePath = "";
  }
  render();
}

// ------------------------------------------------------------ render
function render(keepScroll = false, live = false): void {
  if (!S.data) return;
  refreshSettings(D());
  $$("#tabs a").forEach(a => a.classList.toggle("on", a.dataset.view === S.view));
  const panes = () => $$("main, .tree, .detail");
  const scroll = keepScroll ? panes().map(e => e.scrollTop) : null;
  const html = { home, tree, road, progress }[S.view]();
  $("#view")!.innerHTML = html;
  if (S.unfolded.size) $$("#view .clamp").forEach(e => e.classList.toggle("open", S.unfolded.has(e.textContent ?? "")));
  if (scroll) panes().forEach((e, i) => (e.scrollTop = scroll[i] ?? 0));
  if (S.view === "tree" || S.view === "progress") afterTree(!keepScroll && S.view === "tree", live ? scroll : null);
  if (S.view === "road" || S.view === "home") drawRoads();
}

function mtext(m: Metric | null | undefined): string {
  if (!m) return '<span class="nodata">no data</span>';
  if (m.error) return `<span class="bad">${esc(m.error)}</span>`;
  return `${m.label ? `<span class="muted">${esc(m.label)}</span> ` : ""}${esc(m.text ?? "")}`;
}

// ---- home
// ---- days: step through yesterday / tomorrow on home
function dayBounds(): [string, string] {
  const ds = (S.days).map(d => d.date);
  const t = D().today.date;
  return [ds[0] && ds[0] < t ? ds[0] : t, ds.length && ds[ds.length - 1] > t ? ds[ds.length - 1] : t];
}
function stepDay(n: number): void {
  const [lo, hi] = dayBounds();
  const cur = S.day || D().today.date;
  const next = shiftDay(cur, n);
  if (next < lo || next > hi) return;
  S.day = next === D().today.date ? "" : next;
  render();
}
function dayNav(date: string): string {
  const [lo, hi] = dayBounds();
  const t = D().today.date;
  const diff = Math.round((parseISO(date).getTime() - parseISO(t).getTime()) / 86400000);
  const name = diff === 0 ? "today" : diff === -1 ? "yesterday" : diff === 1 ? "tomorrow" : diff < 0 ? `${-diff} days ago` : `in ${diff} days`;
  return `<span class="daynav"><button class="btn" data-day="-1" ${date <= lo ? "disabled" : ""} title="previous day (←)">‹</button>
    <b>${name}</b> ${dlabel(date, true)}
    <button class="btn" data-day="1" ${date >= hi ? "disabled" : ""} title="next day (→)">›</button>
    ${diff ? '<button class="btn" data-day="0" title="back to today (t)">today</button>' : ""}</span>`;
}
function otherDay(date: string): string {
  const t = D().today;
  const d: DayView = (S.days).find(x => x.date === date) ?? { date, label: date, plan: [], log: [], checks: [] };
  const past = date < t.date;
  const checks = d.checks.map(c => `<span class="check ${c.done ? "done" : ""}" title="${esc(c.text ?? "not logged that day")}">
      <span class="box">[${c.done ? "x" : " "}]</span> ${esc(c.name)}${c.time ? `<span class="t">${c.time}</span>` : ""}</span>`).join("");
  const item = (p: PlanEntry) => {
    const tag = past && !p.done && !p.dropped ? '<span class="tag warn">not done</span>' : "";
    return `<li class="${p.done ? "done" : ""} ${p.dropped ? "dropped" : ""}">${planBox(p)}<span class="txt clamp">${inline(p.raw || p.text).replace(/^\s*(✓|✅)\s*/, "")}</span>${tag}</li>`;
  };
  const done = d.plan.filter(p => p.done).length;
  const plan = d.plan.length ? `<ul class="plain plan">${d.plan.map(item).join("")}</ul>` : `<div class="nodata">no plan row for this day</div>`;
  const log = logList(d.log, past ? "nothing logged that day" : "the log fills in on the day");
  return `<div class="grid home"><div class="stack">
      <section class="panel"><h2>${dayNav(date)}<span class="spacer"></span><span>${!past ? "planned" : d.plan.length ? `${done}/${d.plan.length} planned items done` : ""}</span></h2>
        ${past ? `<div class="checks">${checks || '<span class="nodata">no daily checks configured</span>'}</div>` : ""}
        <div class="section-title">plan</div>${plan}
      </section>
      ${past ? `<section class="panel"><h2>log <b>${d.log.length}</b> entries</h2>${log}</section>` : ""}
    </div>
    <div class="stack"><section class="panel"><h2>map<span class="spacer"></span><a data-view="tree">open tree →</a></h2>${miniTree()}</section></div></div>`;
}

const LOG_SHOWN = 5;
function logList(entries: { time: string; text: string }[], empty: string): string {
  if (!entries.length) return `<div class="nodata">${empty}</div>`;
  const all = [...entries].reverse(), rest = all.length - LOG_SHOWN;
  const shown = S.logAll || rest <= 0 ? all : all.slice(0, LOG_SHOWN);
  const li = shown.map(e => `<li><span class="time">${e.time}</span><span>${inline(e.text)}</span></li>`).join("");
  const more = rest > 0 ? `<a class="logmore" data-logmore="1">${S.logAll ? "show less" : `show ${rest} more`}</a>` : "";
  return `<ul class="plain log">${li}</ul>${more}`;
}

function home(): string {
  const t = D().today;
  if (S.day && S.day !== t.date) return otherDay(S.day);
  const checks = t.checks.map(c => `<span class="check ${c.done ? "done" : ""}" title="${esc(c.text ?? "not logged yet today")}">
      <span class="box">[${c.done ? "x" : " "}]</span> ${esc(c.name)}${c.time ? `<span class="t">${c.time}</span>` : ""}</span>`).join("");
  const counters = t.counters.map(c => {
    const m = c.metric;
    const big = m && !m.error ? esc(m.text) : '<span class="nodata">no data</span>';
    return `<div class="counter" style="--c:${color(c.pct)}"><span class="big">${big}</span>
      ${bar(c.pct, 16)} <a data-node="${esc(c.id)}">${esc(c.title)}</a> <span class="muted">${esc(m?.context ?? "")}</span></div>`;
  }).join("");
  const plan = t.plan.length ? `<ul class="plain plan">${t.plan.map(p => planItem(p, t)).join("")}</ul>` : '<div class="nodata">no plan row for today</div>';
  const up = t.upcoming.length
    ? `<ul class="plain next">${t.upcoming.map(u => `<li><span class="d">${dlabel(u.date)}</span><span class="clamp">${inline(u.text)}</span></li>`).join("")}</ul>`
    : '<div class="nodata">nothing planned</div>';
  const log = logList(t.log, "nothing logged yet today");
  const next = D().road.filter(r => r.days >= 0).slice(0, 4)
    .map(r => `<li><span class="d">${rel(r.days)}</span><span>${esc(r.label)} <span class="muted">· ${dlabel(r.date)}</span></span></li>`).join("");
  return `<div class="grid home">
    <div class="stack">
      <section class="panel"><h2>${dayNav(t.date)}<span class="spacer"></span><span>the day ends when you sleep</span></h2>
        <div class="checks">${checks || '<span class="nodata">no daily checks configured</span>'}</div>
        ${habitStrip(t)}${counters}
        <div class="section-title">plan</div>${plan}
        ${t.yesterday_open ? `<div class="muted" style="margin-top:6px">${t.yesterday_open} open item(s) left on yesterday's row</div>` : ""}
        <div class="section-title">next 3 days</div>${up}
      </section>
      <section class="panel"><h2>log <b>${t.log.length}</b> entries today</h2>${log}</section>
    </div>
    <div class="stack">
      <section class="panel"><h2>you are here</h2><div class="road mini" data-road="mini"></div>
        <ul class="plain next" style="margin-top:6px">${next}</ul></section>
      ${weekPanel()}
      <section class="panel"><h2>map<span class="spacer"></span><a data-view="tree">open tree →</a></h2>${miniTree()}</section>
    </div></div>`;
}

/** The daily checks over two weeks; one missed yesterday and still open today stands out. */
function habitStrip(t: Today): string {
  if (!S.days.length || !t.checks.length) return "";
  const cell = (x: boolean | null) => x == null ? '<span class="e">·</span>' : x ? '<span class="f">■</span>' : '<span class="e">□</span>';
  return `<ul class="plain habits" title="the last 14 days, today on the right">${habits(t, S.days).map(h => `<li><span class="k">${esc(h.name)}</span><span class="cells">${h.cells.map(cell).join("")}</span>
    <span class="muted">${h.streak > 1 ? `${h.streak} days in a row` : ""}</span>${h.slipping ? '<span class="tag warn">missed yesterday</span>' : ""}</li>`).join("")}</ul>`;
}

const points = (d: number) => `<span class="${d > 0 ? "ok" : "warn"}">${d > 0 ? "+" : "−"}${Math.abs(Math.round(d * 100))}</span>`;
/** A change too small to show as a whole percent is none. */
function weekOf(n: Node): number | null {
  const d = moved(S.history, n.id, D().today.date, n.pct);
  return d != null && Math.abs(d) >= 0.005 ? d : null;
}
function weekPanel(): string {
  const rows = Object.values(D().nodes).filter(n => n.metric && !n.leaf).map(n => ({ n, d: weekOf(n) }))
    .filter((x): x is { n: Node; d: number } => x.d != null).sort((a, b) => Math.abs(b.d) - Math.abs(a.d)).slice(0, 6);
  if (!rows.length) return "";
  return `<section class="panel"><h2>this week<span class="spacer"></span><span>percent points in 7 days</span></h2><ul class="plain week">${
    rows.map(({ n, d }) => `<li data-node="${esc(n.id)}"><span class="d">${points(d)}</span><span class="k">${esc(n.title)}</span>${pct(n.pct, n.calm)}</li>`).join("")}</ul></section>`;
}
const paceLine = (n: Node) => { const p = pace(n, D().road, S.history, D().today.date); return p ? `<div class="pace">${esc(p)}</div>` : ""; };

// A leading time ("08:30 …", "08:30–10:00 …") or deadline ("until 10:59", "10:59'a kadar")
// lets an open item show that its moment has passed or is close.
const AT = /^\s*(?:\*\*)?(\d{1,2})[:.](\d{2})(?:\s*[–-]\s*(\d{1,2})[:.](\d{2}))?/;
const UNTIL = /^\s*(?:until|by|before)\s+(\d{1,2})[:.](\d{2})|^\s*(?:\*\*)?(\d{1,2})[:.](\d{2})\S*\s+(?:kadar|until|bis)\b/i;
const CODE = /(?<![\p{L}\d])\p{Lu}{2,}\d{2,}(?![\p{L}\d])/gu;

function planState(p: PlanEntry, t: Today): { cls: string; tag: string } {
  if (p.done || p.dropped) return { cls: "", tag: "" };
  const text = p.text || p.raw;
  const u = UNTIL.exec(text);
  const a = u ? null : AT.exec(text);
  if (!u && !a) return { cls: "", tag: "" };
  const [h, m] = u ? [u[1] ?? u[3], u[2] ?? u[4]] : [a![3] ?? a![1], a![4] ?? a![2]];
  const due = new Date(`${t.date}T${h.padStart(2, "0")}:${m}`);
  if (Number(h) < (t.day_starts_at ?? 5)) due.setDate(due.getDate() + 1); // after midnight, still this day
  const mins = Math.round((due.getTime() - now().getTime()) / 60000);
  if (Number.isNaN(mins)) return { cls: "", tag: "" };
  // A log line written around that time with the item's code (GEO101 …) is a strong hint
  // that it happened: show it, the user decides whether to tick it.
  const codes = text.match(CODE) ?? [];
  const at = (hm: string) => { const [x, y] = hm.split(":").map(Number); return (x < (t.day_starts_at ?? 5) ? x + 24 : x) * 60 + y; };
  const dueMin = at(`${h}:${m}`);
  const hit = codes.length ? t.log.find(l => /^\d{1,2}:\d{2}$/.test(l.time) && at(l.time) - dueMin >= -60
    && at(l.time) - dueMin <= 240 && codes.some(c => l.text.includes(c))) : undefined;
  if (hit) return { cls: "logged", tag: `<span class="tag ok" title="${esc(hit.text)}">in log ${esc(hit.time)}</span>` };
  if (mins < 0) return { cls: "past", tag: `<span class="tag warn">${u ? "deadline passed" : "time passed"}</span>` };
  if (mins <= 90) return { cls: "soon", tag: `<span class="tag accent">in ${mins < 60 ? `${mins} min` : `${Math.floor(mins / 60)} h ${mins % 60} min`}</span>` };
  return { cls: "", tag: "" };
}

function planBox(p: PlanEntry): string {
  if (D().edit && p.line != null && !p.dropped) return tick(p.source, p.line, (p.in_row ? p.raw : p.seen) ?? "", p.done, p.in_row);
  return `<span class="box">[${p.done ? "x" : p.dropped ? "~" : " "}]</span>`;
}

/** Write one tick into the note; the page redraws when the note has changed. */
async function sendTick(b: HTMLElement): Promise<void> {
  if (b.hasAttribute("disabled")) return;
  b.setAttribute("disabled", "");
  const done = b.getAttribute("aria-pressed") !== "true";
  let error = "";
  try {
    const r = await fetch("/api/tick", {
      method: "POST", headers: { "Content-Type": "application/json", "X-Atlas": "tick" },
      body: JSON.stringify({ path: b.dataset.path, line: +b.dataset.tick!, seen: b.dataset.seen, item: b.dataset.item, done }),
    });
    if (!r.ok) error = (await r.json().catch(() => null))?.error ?? `HTTP ${r.status}`;
  } catch { error = "no connection"; }
  if (!error) { b.textContent = done ? "[x]" : "[ ]"; b.classList.toggle("ok", done); return; }
  b.removeAttribute("disabled");
  b.insertAdjacentHTML("afterend", ` <span class="tag warn">${esc(error)}</span>`);
}

function planItem(p: PlanEntry, t: Today): string {
  const text = inline(p.raw || p.text).replace(/^\s*(✓|✅)\s*/, "");
  const st = planState(p, t);
  return `<li class="${p.done ? "done" : ""} ${p.dropped ? "dropped" : ""} ${st.cls}">${planBox(p)}<span class="txt clamp">${text}</span>${st.tag}</li>`;
}

function miniTree(): string {
  if (!D().root) return '<div class="nodata">no [[node]] in the config</div>';
  const root = N(D().root!);
  const rows: string[] = [];
  const line = (n: Node, lead: string) => rows.push(`<div class="row ${n.leaf ? "leaf" : ""}" data-node="${esc(n.id)}">
      <span class="lead">${lead}</span><span class="title">${esc(n.title)} <span class="mtxt">${n.metric && !n.metric.error ? esc(n.metric.text) : ""}</span></span>
      <span>${bar(n.pct, 10, n.calm)} ${pct(n.pct, n.calm)}</span></div>`);
  line(root, "");
  root.children.forEach((c, i) => {
    const last = i === root.children.length - 1;
    line(N(c), last ? "└─ " : "├─ ");
    const kids = N(c).children.filter(k => !N(k).leaf);
    kids.forEach((k, j) => line(N(k), (last ? "   " : "│  ") + (j === kids.length - 1 ? "└─ " : "├─ ")));
  });
  return `<div class="tree">${rows.join("")}</div>`;
}

// ---- tree
interface Row { id: string; lead: string; depth: number }
function visibleRows(): Row[] {
  const out: Row[] = [];
  const walk = (id: string, lead: string, last: boolean, depth: number) => {
    out.push({ id, lead: depth === 0 ? "" : lead + (last ? "└─ " : "├─ "), depth });
    if (!S.open.has(id)) return;
    const kids = N(id).children;
    kids.forEach((k, i) => walk(k, depth === 0 ? "" : lead + (last ? "   " : "│  "), i === kids.length - 1, depth + 1));
  };
  if (D().root) walk(D().root!, "", true, 0);
  return out;
}

function tree(): string {
  const rows = visibleRows().map(r => {
    const n = N(r.id);
    const has = n.children.length > 0;
    const tog = has ? (S.open.has(r.id) ? "▾" : "▸") : n.leaf ? (n.done === true ? "✓" : "·") : " ";
    const mt = n.metric && !n.metric.error && n.metric.text ? `<span class="mtxt">${esc(n.metric.text)}</span>` : "";
    const gap = n.lost ? '<span class="mtxt warn">source missing</span>' : n.measured ? `<span class="mtxt ${lostBelow(n) ? "warn" : ""}" title="${esc(gaps(n, lostBelow(n)))}">${n.measured.join("/")} with data</span>` : "";
    const more = has && !S.open.has(r.id) ? `<span class="mtxt">+${n.size - 1}</span>` : "";
    return `<div class="row ${n.leaf ? "leaf" : ""} ${n.leaf && n.done ? "done" : ""} ${r.id === S.sel ? "sel" : ""}" data-sel="${esc(r.id)}">
      <span class="lead">${r.lead}<span class="tog">${tog}</span></span>
      <span class="title">${esc(n.title)}${mt}${gap}${more}</span><span>${bar(n.pct, 10, n.calm)} ${pct(n.pct, n.calm)}</span></div>`;
  }).join("");
  return `<div class="tree-wrap"><section class="panel tree"><h2>tree <b>${Object.keys(D().nodes).length}</b> nodes<span class="spacer"></span><span>h/l fold · j/k move</span></h2>${rows}</section>
    <section class="panel detail">${detail(N(S.sel))}</section></div>`;
}

/** A source somewhere below is gone: the percent above it may look better than it is. */
const lostBelow = (n: Node): boolean => n.children.some(k => N(k).lost || lostBelow(N(k)));
const gapNote = (n: Node) => {
  const below = lostBelow(n), g = gaps(n, below);
  return g ? ` <span class="${n.lost || below ? "warn" : "muted"}">${esc(g)}</span>` : "";
};

function detail(n: Node | undefined): string {
  if (!n) return "";
  const crumbs = ancestors(n.id).map(a => `<a data-sel="${esc(a.id)}">${esc(a.title)}</a>`).join(" / ");
  const m = n.metric;
  const note = S.notePath || n.note;
  const tabs = `<div class="btns">
      <button class="btn ${S.tab === "overview" ? "on" : ""}" data-tab="overview">overview</button>
      ${note ? `<button class="btn ${S.tab === "note" ? "on" : ""}" data-tab="note">source note</button>
      <a class="btn" href="${obsidian(note)}">open in obsidian ↗</a>` : ""}
      ${S.view === "progress" ? `<a class="btn" data-totree="${esc(n.id)}">show in tree →</a> <a class="btn" data-view="progress">close</a>` : ""}</div>`;
  const state = n.leaf && n.done != null ? (n.done ? ' <span class="ok">done</span>' : ' <span class="warn">open</span>') : "";
  const head = `<div class="crumbs">${crumbs || "root"}</div><h1>${esc(n.title)}</h1>
    <div class="bigm" style="--c:${color(n.pct, n.calm)}">${bar(n.pct, 24, n.calm)} ${pct(n.pct, n.calm)} &nbsp;${!m && n.pct != null ? `<span class="muted">${n.measured ? "" : `average of ${n.children.length} parts`}</span>` : mtext(m)}${gapNote(n)}${state}</div>
    ${m?.context ? `<div class="muted">${esc(m.context)}</div>` : ""}${paceLine(n)}
    ${m?.series && !m.parts ? spark(m) : ""}${tabs}`;
  if (S.tab === "note" && note) return head + `<div class="note" id="note" data-path="${esc(note)}">loading ${esc(note)}…</div>`;

  const kids = n.children.map(N);
  const isDone = (k: Node) => !!k.leaf && (k.done === true || k.metric?.pct === 1);
  const done = kids.filter(isDone);
  const open = kids.filter(k => !isDone(k));
  const list = (arr: Node[]) => `<ul class="plain kids">${arr.map(k => `<li data-sel="${esc(k.id)}">${bar(k.pct, 8, k.calm)}<span class="k">${esc(k.title)}
      ${k.metric?.text ? `<span class="muted"> · ${esc(k.metric.text)}</span>` : ""}${k.date ? `<span class="muted"> · ${esc(k.date)}</span>` : ""}</span>${pct(k.pct, k.calm)}</li>`).join("")}</ul>`;
  let body = n.summary ? `<div class="summary">${inline(n.summary)}</div>` : "";
  if (m?.parts?.length) body += partsList(m.parts);
  body += charts(n);
  if (n.details?.length) body += `<div class="section-title">record</div><ul class="plain det">${n.details.map(d => `<li>${inline(d)}</li>`).join("")}</ul>`;
  body += `<div class="section-title">next</div>` + (n.next.length
    ? `<ul class="plain next">${n.next.map(x => `<li><span class="d">${dlabel(x.date)}</span><span>${inline(x.text)}</span></li>`).join("")}</ul>`
    : '<div class="nodata">nothing planned in the calendar</div>');
  if (kids.length) {
    const label = kids.some(k => k.leaf) ? "open / in progress" : "parts";
    if (open.length) body += `<div class="section-title">${label} <span class="muted">${open.length}</span></div>${list(open)}`;
    if (done.length) body += `<div class="section-title">done <span class="muted">${done.length}</span></div>${list(done)}`;
  }
  body += `<div class="section-title">what happened <span class="muted">${n.happened.length} log entries, newest first</span></div>` + (n.happened.length
    ? `<ul class="plain hap">${n.happened.map(h => `<li><span class="d">${dlabel(h.date)} ${h.time}</span><span>${inline(h.text)}</span></li>`).join("")}</ul>`
    : '<div class="nodata">no matching log entries in the last weeks</div>');
  return head + body;
}

// ---- how a composite is calculated, and the charts over time
function partsList(parts: Part[]): string {
  const total = parts.reduce((a, p) => a + (p.pct != null ? p.weight : 0), 0) || 1;
  return `<div class="section-title">how it is calculated</div>
    <div class="muted hint">weighted average; a part without data is left out, not counted as 0</div>
    <ul class="plain parts">${parts.map(p => {
      const share = p.pct != null && p.weight > 0 ? `${Math.round((p.weight / total) * 100)}%` : p.weight > 0 ? "no data" : "info";
      return `<li>${bar(p.pct, 10)}<span class="k">${esc(p.name)} <span class="muted">· ${share}</span>
        ${p.error ? `<span class="bad"> ${esc(p.error)}</span>` : p.text ? ` · ${esc(p.text)}` : ""}${p.context ? `<span class="muted"> · ${esc(p.context)}</span>` : ""}</span>${pct(p.pct)}</li>`;
    }).join("")}</ul>`;
}

const LINE_COLORS = ["var(--accent)", "var(--cyan)", "var(--magenta)", "var(--blue)", "var(--orange)", "var(--green)", "var(--red)"];
const ISO = /^\d{4}-\d{2}-\d{2}$/;
interface Line { name: string; pts: Point[]; color: string; gaps: boolean }

function rangeStart(all: string[]): string {
  const t = D().today.date;
  const back = { "1d": 0, "1w": 6, "1m": 29, "1y": 364, all: -1 }[S.range];
  if (back >= 0) return shiftDay(t, -back);
  return all.length ? all.reduce((a, b) => (a < b ? a : b)) : t;
}

/** A dotted line chart over dates. `gaps`: a missing day breaks the line (daily records). */
function lineChart(title: string, lines: Line[], unit = "", fixed?: [number, number]): string {
  const xs = lines.flatMap(l => l.pts.map(p => p.x));
  const lo = rangeStart(xs), hi = D().today.date;
  const shown = lines.map(l => ({ ...l, pts: l.pts.filter(p => p.x >= lo && p.x <= hi) })).filter(l => l.pts.length);
  if (!shown.length) return "";
  const ys = shown.flatMap(l => l.pts.map(p => p.y));
  let [ymin, ymax] = fixed ?? [Math.min(...ys), Math.max(...ys)];
  if (ymin === ymax) { ymin -= 1; ymax += 1; }
  const W = 640, H = 130, L = 34, R = 6, T = 8, B = 16;
  const t0 = parseISO(lo).getTime(), t1 = parseISO(hi).getTime();
  const X = (x: string) => t1 === t0 ? (L + W - R) / 2 : L + ((parseISO(x).getTime() - t0) / (t1 - t0)) * (W - L - R);
  const Y = (y: number) => T + (1 - (y - ymin) / (ymax - ymin)) * (H - T - B);
  const f = (v: number) => (Math.abs(v) >= 100 || Number.isInteger(v) ? String(Math.round(v)) : v.toFixed(1));
  let svg = `<line x1="${L}" x2="${W - R}" y1="${Y(ymin)}" y2="${Y(ymin)}" stroke="var(--overlay)"/>`
    + `<text x="${L - 4}" y="${Y(ymax) + 4}" text-anchor="end" font-size="10" fill="var(--muted)">${f(ymax)}${unit}</text>`
    + `<text x="${L - 4}" y="${Y(ymin)}" text-anchor="end" font-size="10" fill="var(--muted)">${f(ymin)}${unit}</text>`
    + `<text x="${L}" y="${H - 3}" font-size="10" fill="var(--muted)">${dlabel(lo)}</text>`
    + `<text x="${W - R}" y="${H - 3}" text-anchor="end" font-size="10" fill="var(--muted)">${dlabel(hi)}</text>`;
  for (const l of shown) {
    const pts = [...l.pts].sort((a, b) => (a.x < b.x ? -1 : 1));
    let d = "";
    pts.forEach((p, i) => {
      const gap = i > 0 && l.gaps && shiftDay(pts[i - 1].x, 1) < p.x;
      d += `${i === 0 || gap ? "M" : "L"}${X(p.x).toFixed(1)},${Y(p.y).toFixed(1)} `;
    });
    svg += `<path d="${d}" fill="none" stroke="${l.color}" stroke-width="1.5" stroke-dasharray="2 3"/>`;
    svg += pts.map(p => `<rect x="${X(p.x) - 2}" y="${Y(p.y) - 2}" width="4" height="4" fill="${l.color}"><title>${esc(p.x)} · ${esc(l.name)}${p.label && p.label !== l.name ? " · " + esc(p.label) : ""}: ${f(p.y)}${unit}</title></rect>`).join("");
  }
  const legend = shown.length > 1 || shown[0].name ? `<div class="legend">${shown.map(l => `<span><i style="background:${l.color}"></i>${esc(l.name)}</span>`).join("")}</div>` : "";
  return `<div class="chart"><div class="muted">${esc(title)}</div><svg viewBox="0 0 ${W} ${H}" width="${W}" height="${H}">${svg}</svg>${legend}</div>`;
}

function byLabel(name: string, pts: Point[], start: number): Line[] {
  const groups = new Map<string, Point[]>();
  for (const p of pts) if (ISO.test(p.x)) groups.set(p.label ?? "", [...(groups.get(p.label ?? "") ?? []), p]);
  if (groups.size <= 1 || groups.size > 7) return [{ name, pts: pts.filter(p => ISO.test(p.x)), color: LINE_COLORS[start % LINE_COLORS.length], gaps: false }];
  return [...groups].map(([k, v], i) => ({ name: k || name, pts: v, color: LINE_COLORS[(start + i) % LINE_COLORS.length], gaps: false }));
}

function charts(n: Node): string {
  const h = S.history;
  const m = n.metric;
  const days = Object.keys(h).filter(d => h[d][n.id]);
  const out: string[] = [];
  // progress over time: the node, and each part of a composite
  const prog: Line[] = [{ name: "progress", color: n.calm ? "var(--blue)" : "var(--accent)", gaps: true,
    pts: days.filter(d => h[d][n.id][0] != null).map(d => ({ x: d, y: Math.round((h[d][n.id][0] as number) * 100) })) }];
  (m?.parts ?? []).forEach((p, i) => {
    if (!p.weight) return;
    const pts = days.filter(d => h[d][n.id][2]?.[p.name] != null).map(d => ({ x: d, y: Math.round(h[d][n.id][2]![p.name] * 100) }));
    if (pts.length) prog.push({ name: p.name, pts, color: LINE_COLORS[(i + 1) % LINE_COLORS.length], gaps: true });
  });
  out.push(lineChart("progress %, one point per recorded day", prog, "%", [0, 100]));
  // the measured values themselves
  if (m?.series?.length && !m.parts) out.push(lineChart(m.label || "value", byLabel(m.label || "value", m.series, 1), ""));
  else if (!m?.parts && days.some(d => h[d][n.id][1] != null))
    out.push(lineChart(m?.label || "value", [{ name: m?.label || "value", gaps: true, color: "var(--cyan)",
      pts: days.filter(d => h[d][n.id][1] != null).map(d => ({ x: d, y: h[d][n.id][1] as number })) }]));
  if (m?.totals?.length) out.push(lineChart("gained per day (all together)", [{ name: "all", pts: m.totals, color: "var(--green)", gaps: false }]));
  (m?.parts ?? []).forEach((p, i) => {
    if (p.series?.length && p.series.some(s => ISO.test(s.x)) && !/days/.test(p.text ?? ""))
      out.push(lineChart(p.name, byLabel(p.name, p.series, i + 1)));
    if (p.totals?.length) out.push(lineChart(`${p.name}: gained per day`, [{ name: "all", pts: p.totals, color: "var(--green)", gaps: false }]));
  });
  const body = out.filter(Boolean).join("");
  const btns = RANGES.map(r => `<button class="btn ${S.range === r ? "on" : ""}" data-range="${r}">${r}</button>`).join("");
  return `<div class="section-title">over time <span class="btns inline">${btns}</span></div>`
    + (body || `<div class="nodata">no history in this range yet: one point is recorded each day Atlas runs (and \`atlas backfill\` fills past days from git)</div>`);
}

function spark(m: Metric): string {
  const s = m.series ?? [];
  if (!s.length) return "";
  const W = 420, H = 46;
  const max = Math.max(...s.map(p => p.y), m.target ?? 0) || 1;
  const bw = W / s.length;
  const y = (v: number) => H - (v / max) * (H - 12);
  const bars = s.map((p, i) => {
    const h = Math.max(2, H - y(p.y));
    return `<rect x="${i * bw + 1}" y="${H - h}" width="${Math.max(2, bw - 2)}" height="${h}" fill="${color(m.target ? p.y / m.target : null)}"><title>${esc(p.x)} ${p.label ? esc(p.label) + " · " : ""}${p.y}</title></rect>`;
  }).join("");
  const tgt = m.target ? `<line x1="0" x2="${W}" y1="${y(m.target)}" y2="${y(m.target)}" stroke="var(--muted)" stroke-dasharray="3 3"/>` : "";
  return `<svg viewBox="0 0 ${W} ${H}" width="${W}" height="${H}" style="max-width:100%;margin:6px 0">${bars}${tgt}</svg>`;
}

async function fetchNote(path: string): Promise<string> {
  const cached = S.notes.get(path);
  if (cached != null) return cached;
  const j = await (await fetch(`/api/note?path=${encodeURIComponent(path)}`)).json();
  const text = j.error ? `> ${j.error}` : (j.text as string);
  S.notes.set(path, text);
  return text;
}

async function afterTree(scrollSel: boolean, scroll: number[] | null = null): Promise<void> {
  if (scrollSel) $(".row.sel")?.scrollIntoView({ block: "nearest" });
  const box = $("#note");
  if (!box) return;
  const path = box.dataset.path!;
  const text = await fetchNote(path);
  const now = $("#note");
  if (!now || now.dataset.path !== path) return;
  now.innerHTML = (S.notePath ? `<div class="muted">${esc(path)}</div>` : "") + renderMd(text, D().edit ? path : "");
  if (S.find) {
    const words = norm(S.find).split(/\s+/).filter(Boolean);
    const el = $$("#note li, #note h1, #note h2, #note h3, #note h4, #note tr, #note p").filter(e => { const t = norm(e.textContent ?? ""); return words.every(w => t.includes(w)); }).pop();
    if (el) { el.classList.add("hit"); if (!scroll) el.scrollIntoView({ block: "center" }); }
    if (scroll) $$("main, .tree, .detail").forEach((e, i) => (e.scrollTop = scroll[i] ?? 0));
    return;
  }
  const n = N(S.sel);
  const needle = norm(n.leaf ? n.title.slice(0, 40) : n.anchor ?? "");
  if (needle && !S.notePath) {
    const el = $$("#note li, #note h1, #note h2, #note h3, #note h4, #note tr, #note p").find(e => norm(e.textContent ?? "").includes(needle));
    if (el) { el.classList.add("hit"); if (!scroll) el.scrollIntoView({ block: "center" }); }
  }
  // a live update refills the note: stay where the reader was
  if (scroll) $$("main, .tree, .detail").forEach((e, i) => (e.scrollTop = scroll[i] ?? 0));
}

async function openNote(path: string, find = ""): Promise<void> {
  S.find = find;
  const owner = Object.values(D().nodes).find(x => x.note === path && !x.leaf);
  if (owner && !find) { S.notePath = ""; return go("tree", owner.id, "note"); }
  S.notePath = path;
  if (S.view !== "tree" || S.tab !== "note") return go("tree", S.sel, "note");
  render(true);
}

// ---- road
const GROUP_COLOR: Record<string, string> = { final: "var(--red)", threshold: "var(--magenta)", goal: "var(--green)", plan: "var(--blue)" };
const gcolor = (g: string) => GROUP_COLOR[g] ?? "var(--cyan)";

function road(): string {
  const rows = D().road.map((r, i, arr) => {
    const nextup = r.days >= 0 && (i === 0 || arr[i - 1].days < 0);
    const note = r.note ? `<a data-note="${esc(r.note)}">${esc(r.note.split("/").pop()!.replace(/\.md$/, ""))}</a>` : "";
    return `<tr class="${r.days < 0 ? "past" : ""} ${nextup ? "nextup" : ""}"><td>${dlabel(r.date, true)}</td><td>${rel(r.days)}</td>
      <td><span class="tag" style="color:${gcolor(r.group)}">${esc(r.group)}</span></td><td>${esc(r.label)}</td><td>${note}</td></tr>`;
  }).join("");
  return `<div class="stack"><section class="panel road"><h2>road <b>${D().road.length}</b> milestones<span class="spacer"></span><span>the time scale compresses the far future</span></h2>
      <div data-road="full"></div></section>
    <section class="panel"><h2>milestones</h2><table class="list">${rows}</table></section></div>`;
}

function drawRoads(): void {
  $$("[data-road]").forEach(el => {
    const mini = el.dataset.road === "mini";
    let items: Milestone[] = D().road;
    if (mini) items = items.filter(r => r.days >= -7).slice(0, 10);
    if (!items.length) { el.innerHTML = '<div class="nodata">no milestones</div>'; return; }
    const W = Math.max(320, el.clientWidth), lanes = mini ? 4 : 5, lh = 15;
    const H = lanes * lh * 2 + 40, mid = lanes * lh + 20;
    const minD = Math.min(-7, items[0].days), maxD = Math.max(30, items[items.length - 1].days);
    const f = (d: number) => Math.sign(d) * Math.log1p(Math.abs(d) / 7);
    const pad = 14;
    const x = (d: number) => pad + ((f(d) - f(minD)) / (f(maxD) - f(minD))) * (W - 2 * pad);
    let svg = `<line x1="${pad}" x2="${W - pad}" y1="${mid}" y2="${mid}" stroke="var(--overlay)" stroke-width="2"/>`;
    svg += `<line x1="${pad}" x2="${x(0)}" y1="${mid}" y2="${mid}" stroke="var(--muted)" stroke-width="2"/>`;
    const today = parseISO(D().today.date);
    let lastTick = -99;
    for (let k = -1; k < 60; k++) {
      const d = new Date(today.getFullYear(), today.getMonth() + k, 1);
      const days = Math.round((d.getTime() - today.getTime()) / 864e5);
      if (days < minD || days > maxD) continue;
      const xx = x(days);
      const year = d.getMonth() === 0;
      if (xx - lastTick < (year ? 30 : 34)) continue;
      lastTick = xx;
      svg += `<line x1="${xx}" x2="${xx}" y1="${mid - 3}" y2="${mid + 3}" stroke="var(--muted)"/>`;
      svg += `<text x="${xx}" y="${H - 4}" fill="var(--muted)" font-size="10" text-anchor="middle">${year ? d.getFullYear() : MONTHS[d.getMonth()]}</text>`;
    }
    const ends: Record<"up" | "down", number[]> = { up: Array(lanes).fill(-1e9), down: Array(lanes).fill(-1e9) };
    items.forEach((r, i) => {
      const xx = x(r.days), c = r.days < 0 ? "var(--muted)" : gcolor(r.group);
      const label = `${r.label} · ${rel(r.days)}`, w = label.length * 6.6 + 10;
      const right = xx + w > W;
      const [from, to] = right ? [xx - w, xx] : [xx, xx + w];
      let side: "up" | "down" | null = null, lane = 0;
      outer: for (lane = 0; lane < lanes; lane++) {
        for (const sd of (i % 2 ? ["down", "up"] : ["up", "down"]) as ("up" | "down")[]) {
          if (ends[sd][lane] < from) { side = sd; break outer; }
        }
      }
      if (!side) {   // no free lane: marker only, the label lives in the tooltip and the list
        svg += `<rect x="${xx - 3.5}" y="${mid - 3.5}" width="7" height="7" fill="${c}"><title>${esc(label)} · ${r.date}</title></rect>`;
        return;
      }
      ends[side][lane] = to;
      const ly = side === "up" ? mid - 12 - lane * lh : mid + 20 + lane * lh;
      svg += `<line x1="${xx}" x2="${xx}" y1="${mid}" y2="${side === "up" ? ly + 3 : ly - 10}" stroke="${c}" stroke-opacity=".45"/>`;
      svg += `<rect x="${xx - 3.5}" y="${mid - 3.5}" width="7" height="7" fill="${c}"><title>${esc(r.label)} · ${r.date}</title></rect>`;
      svg += `<text x="${right ? xx - 4 : xx + 4}" y="${ly}" fill="${r.days < 0 ? "var(--muted)" : "var(--text)"}" font-size="11" text-anchor="${right ? "end" : "start"}">${esc(label)}</text>`;
    });
    const tx = x(0);
    svg += `<path d="M${tx - 6} ${mid - 13} L${tx + 6} ${mid - 13} L${tx} ${mid - 4} Z" fill="var(--accent)"/>`;
    svg += `<line x1="${tx}" x2="${tx}" y1="${mid - 4}" y2="${mid + 8}" stroke="var(--accent)" stroke-width="2"/>`;
    svg += `<text x="${tx}" y="${H + 10}" fill="var(--accent)" font-size="11" text-anchor="middle">▲ you are here</text>`;
    el.innerHTML = `<svg viewBox="0 0 ${W} ${H + 14}" height="${H + 14}">${svg}</svg>`;
  });
}

// ---- progress
function progress(): string {
  if (!D().root) return '<div class="nodata">no [[node]] in the config</div>';
  const root = N(D().root!);
  const sel = S.psel && D().nodes[S.psel] ? S.psel : "";
  let html = `<div class="prog-wrap ${sel ? "has-sel" : ""}"><div class="grid cards">`;
  for (const aid of root.children) {
    const area = N(aid);
    html += `<div class="area-title">${esc(area.title)} <span class="muted">${area.pct == null ? (area.lost ? "" : "no data") : whole(area.pct) + "%"}</span>${gapNote(area)}</div>`;
    if (area.metric) html += card(area);
    const walk = (id: string) => {
      const n = N(id);
      const leafKids = n.children.length > 0 && n.children.every(k => N(k).leaf);
      const show = !n.leaf && (n.metric || !n.children.length || (leafKids && n.pct != null));
      if (show && id !== aid) html += card(n);
      n.children.forEach(k => { if (!N(k).leaf) walk(k); });
    };
    walk(aid);
  }
  html += "</div>";
  if (sel) html += `<section class="panel detail">${detail(N(sel))}</section>`;
  return html + "</div>";
}

function card(n: Node): string {
  const m = n.metric;
  const path = ancestors(n.id).slice(1).map(a => a.title).join(" / ");
  const big = m && !m.error ? esc(m.text ?? "") : n.pct != null ? whole(n.pct) + "%" : '<span class="nodata">no data</span>';
  return `<section class="panel card ${n.id === S.psel ? "sel" : ""}" data-node="${esc(n.id)}" style="--c:${color(n.pct, n.calm)}">
    <div class="path">${esc(path)}</div><div><b>${esc(n.title)}</b> ${m?.label ? `<span class="muted">· ${esc(m.label)}</span>` : ""}</div>
    <div class="big">${big}</div><div>${bar(n.pct, 28, n.calm)} ${pct(n.pct, n.calm)}${weekOf(n) != null ? ` <span class="muted" title="percent points in 7 days">${points(weekOf(n)!)} this week</span>` : ""}${gapNote(n)}</div>
    ${m?.context ? `<div class="ctx">${esc(m.context)}</div>` : ""}${paceLine(n)}${m?.series ? spark(m) : ""}</section>`;
}

// ------------------------------------------------------------ search
function openSearch(): void {
  $("#search")!.hidden = false;
  const q = $<HTMLInputElement>("#q")!;
  q.value = "";
  q.focus();
  searchHits("");
}
function searchHits(q: string): void {
  const nq = norm(q.trim());
  const all = Object.values(D().nodes);
  const hits = (nq ? all.filter(n => norm(n.title).includes(nq) || norm(n.note ?? "").includes(nq)) : all.filter(n => !n.leaf)).slice(0, 40);
  $("#hits")!.innerHTML = hitRows(hits.slice(0, nq ? 12 : 40));
  clearTimeout(asked);
  if (nq.length < 2) return;
  asked = window.setTimeout(async () => {
    const r = await fetch(`/api/search?q=${encodeURIComponent(q)}`).catch(() => null);
    if (!r?.ok || $<HTMLInputElement>("#q")!.value !== q) return;      // typed on meanwhile
    const notes = (await r.json()).notes as { path: string; lines: string[] }[];
    if ($("#search")!.hidden) return;
    const first = !$("#hits li");
    $("#hits")!.insertAdjacentHTML("beforeend", notes.map((x, i) => `<li class="innote ${first && !i ? "on" : ""}" data-path="${esc(x.path)}"><span>≡ ${esc(x.path.split("/").pop()!.replace(/\.md$/, ""))}
      ${x.lines.map(l => `<span class="line">${esc(l)}</span>`).join("")}</span><span class="p">${esc(x.path.split("/").slice(0, -1).join(" / "))}</span></li>`).join("")
      || (first ? '<li class="nodata">nothing found</li>' : ""));
  }, 150);
}
let asked = 0;
function hitRows(hits: Node[]): string {
  return hits.map((n, i) => `<li class="${i ? "" : "on"}" data-id="${esc(n.id)}">${n.leaf ? "·" : "▸"} ${esc(n.title)}<span class="p">${esc(ancestors(n.id).slice(1).map(a => a.title).join(" / "))}</span></li>`).join("");
}
function pickHit(li: HTMLElement | undefined): void {
  $("#search")!.hidden = true;
  if (li?.dataset.path) return void openNote(li.dataset.path, $<HTMLInputElement>("#q")!.value.trim());
  if (li?.dataset.id) go("tree", li.dataset.id);
}

// ------------------------------------------------------------ events
document.addEventListener("click", e => {
  const t = (e.target as Element).closest<HTMLElement>("[data-logmore],[data-tick],[data-day],[data-range],[data-totree],[data-view],[data-node],[data-sel],[data-tab],[data-wiki],[data-note],.clamp,#hits li");
  if (!t || !S.data) return;
  S.find = "";
  if (t.dataset.logmore) { S.logAll = !S.logAll; return render(true); }
  if (t.dataset.tick) { void sendTick(t); return; }
  if (t.dataset.day) { const k = +t.dataset.day; if (k) stepDay(k); else { S.day = ""; render(); } return; }
  if (t.dataset.range) { S.range = t.dataset.range as Range; return render(true); }
  if (t.matches("#hits li")) return pickHit(t);
  if (t.dataset.totree) return go("tree", t.dataset.totree);
  if (t.dataset.view) return go(t.dataset.view as View);
  if (t.dataset.node) return go(S.view === "progress" ? "progress" : "tree", t.dataset.node);
  if (t.dataset.sel && S.view === "progress") return go("progress", t.dataset.sel, S.tab);
  if (t.dataset.sel) {
    const id = t.dataset.sel;
    if (id === S.sel && N(id).children.length && t.classList.contains("row")) {
      if (S.open.has(id)) S.open.delete(id); else S.open.add(id);
      return render(true);
    }
    if (N(id).children.length) S.open.add(id);
    return go("tree", id, S.tab);
  }
  if (t.dataset.tab) { if (t.dataset.tab === "overview") S.notePath = ""; return S.view === "progress" ? go("progress", S.psel, t.dataset.tab as Tab) : go("tree", S.sel, t.dataset.tab as Tab); }
  if (t.dataset.note) { e.preventDefault(); void openNote(t.dataset.note); return; }
  if (t.dataset.wiki) {
    e.preventDefault();
    void fetch(`/api/resolve?name=${encodeURIComponent(t.dataset.wiki)}`).then(r => r.json()).then(j => { if (j.path) void openNote(j.path); });
    return;
  }
  if (t.classList.contains("clamp")) {
    const key = t.textContent ?? "";
    if (t.classList.toggle("open")) S.unfolded.add(key); else S.unfolded.delete(key);
  }
});

document.addEventListener("keydown", e => {
  if (!S.data) return;
  const panel = $("#cfgpanel")!;
  if (!panel.hidden) return settingsKey(D(), e);
  if (!$("#ask")!.hidden) { if (e.key === "Escape") $("#ask")!.hidden = true; return; }
  if (!$("#help")!.hidden) { $("#help")!.hidden = true; if (e.key === "Escape" || e.key === "?") return; }
  const search = $("#search")!;
  if (!search.hidden) {
    const items = $$("#hits li");
    let i = items.findIndex(x => x.classList.contains("on"));
    if (e.key === "Escape") { search.hidden = true; return; }
    if (e.key === "Enter") { e.preventDefault(); return pickHit(items[i]); }
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      items[i]?.classList.remove("on");
      i = Math.max(0, Math.min(items.length - 1, i + (e.key === "ArrowDown" ? 1 : -1)));
      items[i]?.classList.add("on");
      items[i]?.scrollIntoView({ block: "nearest" });
    }
    return;
  }
  if ((e.target instanceof Element && e.target.matches("input,textarea")) || e.ctrlKey || e.metaKey || e.altKey) return;
  const k = e.key;
  if (k === "/") { e.preventDefault(); return openSearch(); }
  if (k === "c") return void openSettings(D());
  if (k === "?") { $("#help")!.hidden = false; return; }
  if (k === "a" && D().claude) { e.preventDefault(); return openAsk(); }
  if (S.find && k !== "o") S.find = "";
  if (/^[1-4]$/.test(k)) return go(VIEWS[+k - 1]);
  if (k === "Escape" && S.view === "progress" && S.psel) return go("progress");
  if (k === "Escape") return history.back();
  if (S.view === "home") {
    if (k === "ArrowLeft" || k === "h") { e.preventDefault(); return stepDay(-1); }
    if (k === "ArrowRight" || k === "l") { e.preventDefault(); return stepDay(1); }
    if ((k === "t" || k === "Home") && S.day) { e.preventDefault(); S.day = ""; return render(); }
    return;
  }
  if (k === "o" && S.view === "tree") { const p = S.notePath || N(S.sel)?.note; if (p) location.href = obsidian(p); return; }
  if (S.view !== "tree") return;
  const rows = visibleRows();
  const i = rows.findIndex(r => r.id === S.sel);
  const n = N(S.sel);
  if (k === "j" || k === "ArrowDown") { e.preventDefault(); if (rows[i + 1]) go("tree", rows[i + 1].id, S.tab); }
  else if (k === "k" || k === "ArrowUp") { e.preventDefault(); if (rows[i - 1]) go("tree", rows[i - 1].id, S.tab); }
  else if (k === "l" || k === "ArrowRight") { if (n.children.length) { S.open.add(n.id); render(true); } }
  else if (k === "h" || k === "ArrowLeft") {
    if (S.open.has(n.id) && n.children.length) { S.open.delete(n.id); render(true); }
    else if (n.parent) go("tree", n.parent, S.tab);
  }
  else if (k === "Enter") go("tree", S.sel, S.tab === "note" ? "overview" : "note");
});

document.addEventListener("click", e => {
  if ((e.target as Element).closest("[data-cfg]") && S.data) void openSettings(D());
});
// ---- a line for Claude (Claude mode)
function openAsk(): void {
  $("#ask")!.hidden = false;
  $("#asked")!.innerHTML = (D().claude?.asks ?? []).map(a => `<li>${esc(a)}</li>`).join("");
  $("#askerr")!.textContent = "";
  $<HTMLInputElement>("#askline")!.focus();
}
$("#ask")!.addEventListener("submit", async e => {
  e.preventDefault();
  const line = $<HTMLInputElement>("#askline")!;
  if (!line.value.trim()) return;
  const r = await fetch("/api/ask", { method: "POST", headers: { "Content-Type": "application/json", "X-Atlas": "ask" }, body: JSON.stringify({ text: line.value }) }).catch(() => null);
  if (!r?.ok) { $("#askerr")!.textContent = (await r?.json().catch(() => null))?.error ?? "no connection"; return; }   // what was typed stays
  line.value = "";
  $("#ask")!.hidden = true;
});
document.addEventListener("click", e => {
  const t = e.target as Element;
  if (t.closest("[data-ask]") && S.data) openAsk();
  else if (t.closest("[data-help]")) $("#help")!.hidden = !$("#help")!.hidden;
  else if (!t.closest("#help")) $("#help")!.hidden = true;
});
$("#q")!.addEventListener("input", e => searchHits((e.target as HTMLInputElement).value));
window.addEventListener("hashchange", route);
// swipe left / right on home steps through days (phones)
let touch: { x: number; y: number } | null = null;
document.addEventListener("touchstart", e => { touch = { x: e.touches[0].clientX, y: e.touches[0].clientY }; }, { passive: true });
document.addEventListener("touchend", e => {
  if (!touch || S.view !== "home" || !S.data || !$("#search")!.hidden || !$("#cfgpanel")!.hidden) return;
  const dx = e.changedTouches[0].clientX - touch.x, dy = e.changedTouches[0].clientY - touch.y;
  touch = null;
  if (Math.abs(dx) > 60 && Math.abs(dy) < 40) stepDay(dx < 0 ? 1 : -1);
}, { passive: true });
window.addEventListener("resize", () => { if (S.view === "road" || S.view === "home") drawRoads(); });

clock();
setInterval(clock, 15000);
setInterval(syncLine, 3000);
void live();
