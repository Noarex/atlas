// Small helpers shared by the views: escaping, inline markdown, bars, dates.

export const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
export const DAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

export const $ = <T extends Element = HTMLElement>(q: string, el: ParentNode = document) => el.querySelector<T>(q as string) as T | null;
export const $$ = <T extends Element = HTMLElement>(q: string, el: ParentNode = document) => [...el.querySelectorAll<T>(q)];

const ESC: Record<string, string> = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&apos;" };
export function esc(s: unknown): string {
  return String(s ?? "").replace(/[&<>"']/g, c => ESC[c]);
}

/** Inline markdown → HTML (wikilinks become clickable, links open outside). */
export function inline(s: string): string {
  let h = esc(s);
  h = h.replace(/!\[\[([^\]]+)\]\]/g, '<span class="muted">[image: $1]</span>');
  h = h.replace(/\[\[([^\]|#]+)(#[^\]|]*)?(?:\|([^\]]+))?\]\]/g,
    (_m, t: string, _a: string, l: string) => `<a class="wiki" data-wiki="${t.trim()}">${l || t}</a>`);
  h = h.replace(/\[([^\]]+)\]\((https?:[^)\s]+)\)/g, '<a href="$2" target="_blank" rel="noopener">$1</a>');
  h = h.replace(/`([^`]+)`/g, "<code>$1</code>");
  h = h.replace(/\*\*(.+?)\*\*/g, "<strong>$1</strong>");
  h = h.replace(/(^|[^\w*])\*(?!\s)(.+?)(?<!\s)\*(?![\w*])/g, "$1<em>$2</em>");
  h = h.replace(/~~(.+?)~~/g, "<s>$1</s>");
  return h.replace(/\*\*/g, "");
}

/** Fullness colour: red < 25% < orange < 50% < yellow < 75% < green. */
export function color(p: number | null | undefined, calm = false): string {
  if (p == null) return "var(--muted)";
  if (calm) return "var(--cyan)";   // hobbies: no red, nothing is "late"
  if (p < 0.25) return "var(--red)";
  if (p < 0.5) return "var(--orange)";
  if (p < 0.75) return "var(--yellow)";
  return "var(--green)";
}

export function bar(p: number | null | undefined, w = 10, calm = false): string {
  if (p == null) return `<span class="bar"><span class="e">${"·".repeat(w)}</span></span>`;
  const f = Math.round(Math.min(1, Math.max(0, p)) * w);
  return `<span class="bar" style="--c:${color(p, calm)}"><span class="f">${"█".repeat(f)}</span><span class="e">${"░".repeat(w - f)}</span></span>`;
}

export function pct(p: number | null | undefined, calm = false): string {
  return `<span class="pct" style="--c:${color(p, calm)}">${p == null ? "–" : whole(p) + "%"}</span>`;
}

/** Whole percent; 100 only when it is really all done. */
export const whole = (p: number) => p < 1 ? Math.min(99, Math.round(p * 100)) : Math.round(p * 100);

/** What a node's percent leaves out: sources that are gone, parts without data. */
export function gaps(n: { lost?: boolean; measured?: [number, number] }, below = false): string {
  const parts = n.measured ? `${n.measured[0]} of ${n.measured[1]} parts have data` : "";
  return [n.lost ? "source missing, see problems" : below ? "a source below is missing" : "", parts].filter(Boolean).join(" · ");
}

export function parseISO(s: string): Date {
  const [y, m, d] = s.split("-").map(Number);
  return new Date(y, m - 1, d);
}

export function dlabel(s: string | null | undefined, year = false): string {
  if (!s || !/^\d{4}-\d\d-\d\d$/.test(s)) return esc(s ?? "");
  const d = parseISO(s);
  return `${DAYS[d.getDay()]} ${d.getDate()} ${MONTHS[d.getMonth()]}${year ? " " + d.getFullYear() : ""}`;
}

export function rel(days: number): string {
  if (days === 0) return "today";
  if (days === 1) return "tomorrow";
  if (days === -1) return "yesterday";
  return days > 0 ? `in ${days}d` : `${-days}d ago`;
}

/** Accent- and case-insensitive text for search. */
export function norm(s: string): string {
  return s.toLocaleLowerCase("tr").normalize("NFD").replace(/[\u0300-\u036f]/g, "").replace(/ı/g, "i");
}

/** A box that ticks its task in the note (only drawn when the config allows editing). */
export function tick(path: string, line: number, seen: string, done: boolean, inRow = false): string {
  return `<button class="tick ${done ? "ok" : ""}" title="${done ? "open it again" : "tick it"} in ${esc(path)}" aria-pressed="${done}" data-tick="${line}" data-path="${esc(path)}" data-${inRow ? "item" : "seen"}="${esc(seen)}">[${done ? "x" : " "}]</button>`;
}
