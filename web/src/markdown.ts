// Enough markdown for reading notes: headings, lists, tasks, tables,
// quotes, code, frontmatter. Everything is escaped before formatting.
import { esc, inline, tick } from "./util";

const LIST = /^\s*[-*+]\s+|^\s*\d+\.\s+/;

const RULE = /^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$/;

/** With `path`, tasks become buttons that tick them in that note. */
export function renderMd(src: string, path = ""): string {
  let fm = "";
  const written = src.split("\n");
  if (src.startsWith("---")) {
    const end = src.indexOf("\n---", 3);
    if (end > 0) { fm = src.slice(3, end).trim(); src = src.slice(end + 4); }
  }
  // comments go, their line breaks stay: line numbers keep matching the file
  src = src.replace(/<!--[\s\S]*?-->/g, c => c.replace(/[^\n]/g, ""));
  const lines = src.split("\n");
  const above = written.length - lines.length;
  const out: string[] = [];
  let i = 0;
  while (i < lines.length) {
    const l = lines[i];
    const fence = l.match(/^\s*(`{3,}|~{3,})/);
    if (fence) {
      const buf: string[] = [];
      const mark = fence[1];
      const closes = (x: string) => { const t = x.trim(); return t.length >= mark.length && t === mark[0].repeat(t.length); };
      i++;
      while (i < lines.length && !closes(lines[i])) buf.push(lines[i++]);
      i++;
      out.push(`<pre>${esc(buf.join("\n"))}</pre>`);
      continue;
    }
    const h = l.match(/^(#{1,6})\s+(.*)/);
    if (h) {
      const k = Math.min(4, h[1].length);
      out.push(`<h${k}>${inline(h[2])}</h${k}>`);
      i++;
      continue;
    }
    // A table may leave its outer pipes out; then the ruled line below the header tells.
    if (/^\s*\|/.test(l) || (l.includes("|") && RULE.test(lines[i + 1] ?? "") && lines[i + 1].includes("|"))) {
      const rows: string[] = [];
      const open = !/^\s*\|/.test(l);
      while (i < lines.length && (open ? lines[i].includes("|") : /^\s*\|/.test(lines[i]))) rows.push(lines[i++]);
      const cells = (r: string) => r.trim().replace(/^\||\|$/g, "").split(/(?<!\\)\|(?![^[]*\]\])/).map(c => c.trim());
      const body = rows.filter(r => !RULE.test(r));
      out.push(`<table>${body.map((r, j) => `<tr>${cells(r).map(c => j === 0 ? `<th>${inline(c)}</th>` : `<td>${inline(c)}</td>`).join("")}</tr>`).join("")}</table>`);
      continue;
    }
    if (LIST.test(l)) {
      const items: { ind: number; task: string | null; text: string; at: number }[] = [];
      while (i < lines.length && (LIST.test(lines[i]) || (/^\s{2,}\S/.test(lines[i]) && items.length))) {
        const x = lines[i++];
        const t = x.match(/^(\s*)(?:[-*+]|\d+\.)\s+(?:\[([ xX/<>!?-])\]\s+)?(.*)$/);
        if (t) items.push({ ind: t[1].length, task: t[2] ?? null, text: t[3], at: above + i - 1 });
        else items[items.length - 1].text += " " + x.trim();
      }
      out.push(`<ul>${items.map(it => {
        const box = it.task == null ? "" : path && it.task !== "-" ? `${tick(path, it.at, written[it.at], /x/i.test(it.task))} ` : `<span class="${/x/i.test(it.task) ? "ok" : "muted"}">[${esc(it.task.toLowerCase())}]</span> `;
        return `<li class="${it.task != null ? "task" : ""}" style="margin-left:${it.ind}ch">${box}${inline(it.text)}</li>`;
      }).join("")}</ul>`);
      continue;
    }
    if (/^>\s?/.test(l)) {
      const buf: string[] = [];
      while (i < lines.length && /^>\s?/.test(lines[i])) buf.push(lines[i++].replace(/^>\s?/, ""));
      out.push(`<blockquote>${inline(buf.join(" "))}</blockquote>`);
      continue;
    }
    if (/^\s*(-{3,}|\*{3,})\s*$/.test(l)) { out.push("<hr>"); i++; continue; }
    if (!l.trim()) { i++; continue; }
    const buf: string[] = [];
    while (i < lines.length && lines[i].trim() && !/^(#{1,6}\s|\s*```|\s*\||\s*[-*+]\s|>)/.test(lines[i])) buf.push(lines[i++]);
    if (!buf.length) buf.push(lines[i++]);
    out.push(`<p>${inline(buf.join(" "))}</p>`);
  }
  return (fm ? `<div class="fm">${esc(fm).replace(/\n/g, " · ")}</div>` : "") + out.join("\n");
}
