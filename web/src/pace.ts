// What the record of past days says about a goal: how it moved, whether it will be ready in
// time, and which daily checks are slipping. No page needed, so `npm test` can check it.
import type { DayView, History, Milestone, Node, Today } from "./types";
import { norm, parseISO } from "./util";

export function shiftDay(iso: string, n: number): string {
  const d = parseISO(iso);
  d.setDate(d.getDate() + n);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

/** Change of a node's part done over the last week (0.1 = 10 points); null without a record that old. */
export function moved(h: History, id: string, today: string, now: number | null): number | null {
  if (now == null) return null;
  for (let back = 7; back <= 14; back++) {     // the days Atlas did not run have no record
    const then = h[shiftDay(today, -back)]?.[id]?.[0];
    if (then != null) return now - then;
  }
  return null;
}

/** The next milestone that names this goal: "Final BIO201E" for BIO201. */
export function deadline(n: Node, road: Milestone[]): Milestone | null {
  const t = norm(n.title);
  if (t.length < 4 || n.leaf) return null;
  const at = (label: string) => { const l = norm(label), i = l.indexOf(t); return i === 0 || (i > 0 && !/[\p{L}\d]/u.test(l[i - 1])); };
  return road.find(r => r.days >= 0 && at(r.label)) ?? null;
}

/** "Final BIO201E in 13d · 24% left: 1.8 a day (last week 0.9)" */
export function pace(n: Node, road: Milestone[], h: History, today: string): string {
  const m = deadline(n, road);
  if (!m || n.pct == null || n.pct >= 1) return "";
  const left = (1 - n.pct) * 100, week = moved(h, n.id, today, n.pct);
  const f = (v: number) => v.toFixed(1).replace(/\.0$/, "");
  const when = m.days === 0 ? "today" : m.days === 1 ? "tomorrow" : `in ${m.days}d`;
  return `${m.label} ${when} · ${Math.round(left)}% left`
    + (m.days > 0 ? `: ${f(left / m.days)} a day${week == null ? "" : ` (last week ${f((week * 100) / 7)})`}` : "");
}

export interface Habit { name: string; cells: (boolean | null)[]; streak: number; slipping: boolean }

/** Each daily check over the last `len` days, oldest first; null = no note that day. */
export function habits(t: Today, days: DayView[], len = 14): Habit[] {
  const by = new Map(days.map(d => [d.date, d]));
  return t.checks.map(c => {
    const cells: (boolean | null)[] = [];
    for (let i = len - 1; i > 0; i--) cells.push(by.get(shiftDay(t.date, -i))?.checks.find(x => x.name === c.name)?.done ?? null);
    const past = [...cells].reverse();
    let streak = c.done ? 1 : 0;
    for (const x of past) { if (!x) break; streak++; }
    return { name: c.name, cells: [...cells, c.done], streak, slipping: !c.done && past[0] === false };
  });
}
