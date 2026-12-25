// Atlas interface: home, tree, road and progress views over /api/data.
import { renderMd } from "./markdown";
import type { Data, Metric, Milestone, Node, PlanEntry, Today } from "./types";
import { $, $$, DAYS, MONTHS, bar, color, dlabel, esc, inline, norm, parseISO, pct, rel } from "./util";

type View = "home" | "tree" | "road" | "progress";
type Tab = "overview" | "note";
const VIEWS: View[] = ["home", "tree", "road", "progress"];

const S = {
  data: null as Data | null,
  view: "home" as View,
  sel: "",
  psel: "",                        // card picked in the progress view
  tab: "overview" as Tab,
  notePath: "" as string,          // a linked note opened from inside another note
  open: new Set<string>(),
  notes: new Map<string, string>(),
  lastSync: 0,
  error: "",
};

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

// ------------------------------------------------------------ config panel
// Inside the desktop app the page may call a few window commands (see
// app/capabilities); in a browser the panel only shows the path and problems.
type Invoke = <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
const app = (): Invoke | null => (window as unknown as { __TAURI__?: { core?: { invoke: Invoke } } }).__TAURI__?.core?.invoke ?? null;

function configPanel(show = true): void {
  const el = $("#cfgpanel")!;
  el.hidden = !show;
  if (!show || !S.data) return;
  const probs = D().problems;
  const inApp = app();
  el.innerHTML = `<h2>config<span class="spacer"></span><span class="muted"><kbd>esc</kbd> close</span></h2>
    <div class="cfgbody">
      <div class="muted">file</div><div class="path">${esc(D().config_path ?? "?")}</div>
      <div class="muted">problems</div>
      <div>${probs.length ? `<ul>${probs.map(p => `<li class="warn">${esc(p)}</li>`).join("")}</ul>` : '<span class="ok">none</span>'}</div>
      <div class="muted">atlas</div><div>${esc(D().version ?? "?")}</div>
      <div class="muted">reload</div><div>saving the file updates this page; a broken edit is listed above and the last good config stays</div>
    </div>
    ${inApp ? `<div class="cfgacts">
      <button data-act="open_config"><kbd>e</kbd> open in editor</button>
      <button data-act="show_config"><kbd>f</kbd> show in folder</button>
      <button data-act="change_folder"><kbd>n</kbd> choose another notes folder…</button>
      <span class="err" id="cfgerr"></span></div>` : ""}`;
  el.querySelectorAll<HTMLElement>("button[data-act]").forEach(b => b.addEventListener("click", () => {
    app()!(b.dataset.act!).catch(e => { $("#cfgerr")!.textContent = String(e); });
  }));
}

// ------------------------------------------------------------ data (live)
async function load(tag: string, wait: number): Promise<void> {
  const r = await fetch(`/api/data?tag=${encodeURIComponent(tag)}&wait=${wait}`, { cache: "no-store" });
  if (!r.ok) throw new Error(`HTTP ${r.status}`);
  const j = await r.json();
  S.lastSync = Date.now();
  S.error = "";
  if (j.unchanged) return;
  const first = !S.data;
  S.data = j as Data;
  S.notes.clear();
  applyTheme();
  clock();
  if (!S.sel || !D().nodes[S.sel]) S.sel = D().root ?? "";
  if (first && D().root) S.open.add(D().root!);
  if (first) route(); else render(true);
  if (first && location.search.includes("bench")) bench();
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
  el.innerHTML = `<span class="ok">●</span> live · checked ${ago < 3 ? "just now" : ago + "s ago"} · theme ${esc(D().theme.name)}${probs}`;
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
function render(keepScroll = false): void {
  if (!S.data) return;
  if (!$("#cfgpanel")!.hidden) configPanel();
  $$("#tabs a").forEach(a => a.classList.toggle("on", a.dataset.view === S.view));
  const panes = () => $$("main, .tree, .detail");
  const scroll = keepScroll ? panes().map(e => e.scrollTop) : null;
  const html = { home, tree, road, progress }[S.view]();
  $("#view")!.innerHTML = html;
  if (scroll) panes().forEach((e, i) => (e.scrollTop = scroll[i] ?? 0));
  if (S.view === "tree" || S.view === "progress") afterTree(!keepScroll && S.view === "tree");
  if (S.view === "road" || S.view === "home") drawRoads();
}

function mtext(m: Metric | null | undefined): string {
  if (!m) return '<span class="nodata">no data</span>';
  if (m.error) return `<span class="bad">${esc(m.error)}</span>`;
  return `${m.label ? `<span class="muted">${esc(m.label)}</span> ` : ""}${esc(m.text ?? "")}`;
}

// ---- home
function home(): string {
  const t = D().today;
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
  const log = t.log.length
    ? `<ul class="plain log">${[...t.log].reverse().map(e => `<li><span class="time">${e.time}</span><span>${inline(e.text)}</span></li>`).join("")}</ul>`
    : '<div class="nodata">nothing logged yet today</div>';
  const next = D().road.filter(r => r.days >= 0).slice(0, 4)
    .map(r => `<li><span class="d">${rel(r.days)}</span><span>${esc(r.label)} <span class="muted">· ${dlabel(r.date)}</span></span></li>`).join("");
  return `<div class="grid home">
    <div class="stack">
      <section class="panel"><h2>today <b>${dlabel(t.date, true)}</b><span class="spacer"></span><span>the day ends when you sleep</span></h2>
        <div class="checks">${checks || '<span class="nodata">no daily checks configured</span>'}</div>
        ${counters}
        <div class="section-title">plan</div>${plan}
        ${t.yesterday_open ? `<div class="muted" style="margin-top:6px">${t.yesterday_open} open item(s) left on yesterday's row</div>` : ""}
        <div class="section-title">next 3 days</div>${up}
      </section>
      <section class="panel"><h2>log <b>${t.log.length}</b> entries today</h2>${log}</section>
    </div>
    <div class="stack">
      <section class="panel"><h2>you are here</h2><div class="road mini" data-road="mini"></div>
        <ul class="plain next" style="margin-top:6px">${next}</ul></section>
      <section class="panel"><h2>map<span class="spacer"></span><a data-view="tree">open tree →</a></h2>${miniTree()}</section>
    </div></div>`;
}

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
  const mins = Math.round((due.getTime() - now().getTime()) / 60000);
  if (Number.isNaN(mins)) return { cls: "", tag: "" };
  // A log line written around that time with the item's code (GEO101 …) is a strong hint
  // that it happened: show it, the user decides whether to tick it.
  const codes = text.match(CODE) ?? [];
  const at = (hm: string) => { const [x, y] = hm.split(":").map(Number); return x * 60 + y; };
  const dueMin = Number(h) * 60 + Number(m);
  const hit = codes.length ? t.log.find(l => /^\d{1,2}:\d{2}$/.test(l.time) && at(l.time) - dueMin >= -60
    && at(l.time) - dueMin <= 240 && codes.some(c => l.text.includes(c))) : undefined;
  if (hit) return { cls: "logged", tag: `<span class="tag ok" title="${esc(hit.text)}">in log ${esc(hit.time)}</span>` };
  if (mins < 0) return { cls: "past", tag: `<span class="tag warn">${u ? "deadline passed" : "time passed"}</span>` };
  if (mins <= 90) return { cls: "soon", tag: `<span class="tag accent">in ${mins < 60 ? `${mins} min` : `${Math.floor(mins / 60)} h ${mins % 60} min`}</span>` };
  return { cls: "", tag: "" };
}

function planItem(p: PlanEntry, t: Today): string {
  const box = p.done ? "x" : p.dropped ? "~" : " ";
  const text = inline(p.raw || p.text).replace(/^\s*(✓|✅)\s*/, "");
  const st = planState(p, t);
  return `<li class="${p.done ? "done" : ""} ${p.dropped ? "dropped" : ""} ${st.cls}"><span class="box">[${box}]</span><span class="txt clamp">${text}</span>${st.tag}</li>`;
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
    const more = has && !S.open.has(r.id) ? `<span class="mtxt">+${n.size - 1}</span>` : "";
    return `<div class="row ${n.leaf ? "leaf" : ""} ${n.leaf && n.done ? "done" : ""} ${r.id === S.sel ? "sel" : ""}" data-sel="${esc(r.id)}">
      <span class="lead">${r.lead}<span class="tog">${tog}</span></span>
      <span class="title">${esc(n.title)}${mt}${more}</span><span>${bar(n.pct, 10, n.calm)} ${pct(n.pct, n.calm)}</span></div>`;
  }).join("");
  return `<div class="tree-wrap"><section class="panel tree"><h2>tree <b>${Object.keys(D().nodes).length}</b> nodes<span class="spacer"></span><span>h/l fold · j/k move</span></h2>${rows}</section>
    <section class="panel detail">${detail(N(S.sel))}</section></div>`;
}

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
    <div class="bigm" style="--c:${color(n.pct, n.calm)}">${bar(n.pct, 24, n.calm)} ${pct(n.pct, n.calm)} &nbsp;${!m && n.pct != null ? `<span class="muted">average of ${n.children.length} parts</span>` : mtext(m)}${state}</div>
    ${m?.context ? `<div class="muted">${esc(m.context)}</div>` : ""}
    ${m?.series ? spark(m) : ""}${tabs}`;
  if (S.tab === "note" && note) return head + `<div class="note" id="note" data-path="${esc(note)}">loading ${esc(note)}…</div>`;

  const kids = n.children.map(N);
  const isDone = (k: Node) => !!k.leaf && (k.done === true || k.metric?.pct === 1);
  const done = kids.filter(isDone);
  const open = kids.filter(k => !isDone(k));
  const list = (arr: Node[]) => `<ul class="plain kids">${arr.map(k => `<li data-sel="${esc(k.id)}">${bar(k.pct, 8, k.calm)}<span class="k">${esc(k.title)}
      ${k.metric?.text ? `<span class="muted"> · ${esc(k.metric.text)}</span>` : ""}${k.date ? `<span class="muted"> · ${esc(k.date)}</span>` : ""}</span>${pct(k.pct, k.calm)}</li>`).join("")}</ul>`;
  let body = n.summary ? `<div class="summary">${inline(n.summary)}</div>` : "";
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

async function afterTree(scrollSel: boolean): Promise<void> {
  if (scrollSel) $(".row.sel")?.scrollIntoView({ block: "nearest" });
  const box = $("#note");
  if (!box) return;
  const path = box.dataset.path!;
  const text = await fetchNote(path);
  const now = $("#note");
  if (!now || now.dataset.path !== path) return;
  now.innerHTML = (S.notePath ? `<div class="muted">${esc(path)}</div>` : "") + renderMd(text);
  const n = N(S.sel);
  const needle = norm(n.leaf ? n.title.slice(0, 40) : n.anchor ?? "");
  if (needle && !S.notePath) {
    const el = $$("#note li, #note h1, #note h2, #note h3, #note h4, #note tr, #note p").find(e => norm(e.textContent ?? "").includes(needle));
    if (el) { el.classList.add("hit"); el.scrollIntoView({ block: "center" }); }
  }
}

async function openNote(path: string): Promise<void> {
  const owner = Object.values(D().nodes).find(x => x.note === path && !x.leaf);
  if (owner) { S.notePath = ""; return go("tree", owner.id, "note"); }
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
    html += `<div class="area-title">${esc(area.title)} <span class="muted">${area.pct == null ? "no data" : Math.round(area.pct * 100) + "%"}</span></div>`;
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
  const big = m && !m.error ? esc(m.text ?? "") : n.pct != null ? Math.round(n.pct * 100) + "%" : '<span class="nodata">no data</span>';
  return `<section class="panel card ${n.id === S.psel ? "sel" : ""}" data-node="${esc(n.id)}" style="--c:${color(n.pct, n.calm)}">
    <div class="path">${esc(path)}</div><div><b>${esc(n.title)}</b> ${m?.label ? `<span class="muted">· ${esc(m.label)}</span>` : ""}</div>
    <div class="big">${big}</div><div>${bar(n.pct, 28, n.calm)} ${pct(n.pct, n.calm)}</div>
    ${m?.context ? `<div class="ctx">${esc(m.context)}</div>` : ""}${m?.series ? spark(m) : ""}</section>`;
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
  $("#hits")!.innerHTML = hits.map((n, i) => `<li class="${i ? "" : "on"}" data-id="${esc(n.id)}">${n.leaf ? "·" : "▸"} ${esc(n.title)}<span class="p">${esc(ancestors(n.id).slice(1).map(a => a.title).join(" / "))}</span></li>`).join("");
}
function pickHit(id: string | undefined): void {
  $("#search")!.hidden = true;
  if (id) go("tree", id);
}

// ------------------------------------------------------------ events
document.addEventListener("click", e => {
  const t = (e.target as Element).closest<HTMLElement>("[data-totree],[data-view],[data-node],[data-sel],[data-tab],[data-wiki],[data-note],.clamp,#hits li");
  if (!t || !S.data) return;
  if (t.matches("#hits li")) return pickHit(t.dataset.id);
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
  if (t.classList.contains("clamp")) t.classList.toggle("open");
});

document.addEventListener("keydown", e => {
  if (!S.data) return;
  const panel = $("#cfgpanel")!;
  if (!panel.hidden) {
    const act = ({ e: "open_config", f: "show_config", n: "change_folder" } as Record<string, string>)[e.key];
    if (e.key === "Escape" || e.key === "c") { e.preventDefault(); configPanel(false); }
    else if (act && app()) app()!(act).catch(err => { $("#cfgerr")!.textContent = String(err); });
    return;
  }
  const search = $("#search")!;
  if (!search.hidden) {
    const items = $$("#hits li");
    let i = items.findIndex(x => x.classList.contains("on"));
    if (e.key === "Escape") { search.hidden = true; return; }
    if (e.key === "Enter") { e.preventDefault(); return pickHit(items[i]?.dataset.id); }
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      items[i]?.classList.remove("on");
      i = Math.max(0, Math.min(items.length - 1, i + (e.key === "ArrowDown" ? 1 : -1)));
      items[i]?.classList.add("on");
      items[i]?.scrollIntoView({ block: "nearest" });
    }
    return;
  }
  if ((e.target as Element).matches("input,textarea") || e.ctrlKey || e.metaKey || e.altKey) return;
  const k = e.key;
  if (k === "/") { e.preventDefault(); return openSearch(); }
  if (k === "c") return configPanel();
  if (/^[1-4]$/.test(k)) return go(VIEWS[+k - 1]);
  if (k === "Escape" && S.view === "progress" && S.psel) return go("progress");
  if (k === "Escape") return history.back();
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
  if ((e.target as Element).closest("[data-cfg]")) configPanel();
});
$("#q")!.addEventListener("input", e => searchHits((e.target as HTMLInputElement).value));
window.addEventListener("hashchange", route);
window.addEventListener("resize", () => { if (S.view === "road" || S.view === "home") drawRoads(); });

clock();
setInterval(clock, 15000);
setInterval(syncLine, 3000);
void live();
