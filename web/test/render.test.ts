// Run by `npm test`: the text helpers and the note renderer, without a browser.
import assert from "node:assert/strict";
import { test } from "node:test";
import { renderMd } from "../src/markdown";
import { deadline, habits, moved, pace } from "../src/pace";
import type { DayView, Milestone, Node, Today } from "../src/types";
import { rows } from "../src/settings";
import { bar, color, esc, gaps, inline, norm, parseISO, pct } from "../src/util";

test("nothing from a note becomes markup", () => {
  assert.equal(esc(`<img src=x onerror="a('b')">&`), "&lt;img src=x onerror=&quot;a(&apos;b&apos;)&quot;&gt;&amp;");
  for (const evil of ["<script>alert(1)</script>", "# <img onerror=x>", "- [ ] <b>x</b>", "| <i>a</i> |\n|---|\n| <u>b</u> |", "> <a href=x>", "```\n</pre><script>\n```", "[[<b>|<i>]]", "---\nx: <b>\n---\n"]) {
    assert.doesNotMatch(renderMd(evil, "a.md"), /<(script|img|b|i|u|a href=x)[ >]/, evil);
  }
});

test("only web links leave the page, and they do not hand over the opener", () => {
  assert.match(inline("[a](https://example.org/x)"), /<a href="https:\/\/example\.org\/x" target="_blank" rel="noopener">a<\/a>/);
  assert.doesNotMatch(inline("[a](javascript:alert(1))"), /<a/);
  assert.doesNotMatch(inline(`[a](https://x.org/"onclick="y)`), /"onclick/);
  assert.doesNotMatch(inline(`[[a"onclick="y]]`), /"onclick/);
});

test("wikilinks keep their target and show their label", () => {
  assert.equal(inline("[[Notes/Limits#Rules|limits]]"), '<a class="wiki" data-wiki="Notes/Limits">limits</a>');
  assert.equal(inline("[[Limits]]"), '<a class="wiki" data-wiki="Limits">Limits</a>');
});

test("emphasis leaves arithmetic alone", () => {
  assert.equal(inline("**a** *b* ~~c~~ `d`"), "<strong>a</strong> <em>b</em> <s>c</s> <code>d</code>");
  assert.equal(inline("2*3*4 and 5 * 6"), "2*3*4 and 5 * 6");
});

test("a longer fence holds a shorter one, and an open fence ends with the note", () => {
  const h = renderMd("````\n```\n# not a heading\n```\n````\n# heading");
  assert.equal(h.match(/<pre>/g)?.length, 1);
  assert.match(h, /<h1>heading<\/h1>/);
  assert.match(renderMd("~~~\ntext"), /<pre>text<\/pre>/);
});

test("tables: escaped pipes, links with a label, no outer pipes", () => {
  assert.match(renderMd("| a \\| b | [[X|y]] |\n|---|---|\n| 1 | 2 |"), /<td>1<\/td><td>2<\/td>/);
  assert.equal(renderMd("| a \\| b | [[X|y]] |\n|---|---|").match(/<th>/g)?.length, 2);
  assert.match(renderMd("a | b\n--- | ---\n1 | 2"), /<th>a<\/th><th>b<\/th>.*<td>1<\/td><td>2<\/td>/);
  assert.doesNotMatch(renderMd("this | that"), /<table>/);
});

// The tick button names a line of the file: off by one would tick the wrong task.
test("task buttons point at their line, below frontmatter and comments too", () => {
  const src = "---\ntitle: x\n---\n<!-- two\nlines -->\n- [ ] first\n  - [x] second\n";
  const lines = src.split("\n");
  const h = renderMd(src, "a.md");
  const at = [...h.matchAll(/data-tick="(\d+)"/g)].map(m => +m[1]);
  assert.equal(at.length, 2, h);
  assert.deepEqual(at, [lines.indexOf("- [ ] first"), lines.indexOf("  - [x] second")]);
  assert.doesNotMatch(renderMd(src), /data-tick/);
});

test("numbers: rounding, no data, colours", () => {
  assert.match(pct(0.5), /50%/);
  assert.doesNotMatch(pct(null), /\d/);
  assert.doesNotMatch(pct(0.999), /100%/);
  assert.match(pct(1), /100%/);
  assert.match(pct(1.2), /120%/);
  assert.equal(color(null), "var(--muted)");
  assert.equal(color(0.1), "var(--red)");
  assert.equal(color(0.1, true), "var(--cyan)");
  const cells = (p: number | null) => (bar(p, 10).replace(/<[^>]*>/g, "").match(/./gu) ?? []).length;
  assert.equal(cells(0), cells(1));
  assert.equal(cells(-1), cells(2));
});

test("what a percent leaves out is said", () => {
  assert.equal(gaps({}), "");
  assert.equal(gaps({ measured: [1, 3] }), "1 of 3 parts have data");
  assert.equal(gaps({ measured: [1, 2] }, true), "a source below is missing · 1 of 2 parts have data");
  assert.equal(gaps({ lost: true, measured: [1, 2] }), "source missing, see problems · 1 of 2 parts have data");
});

test("days are local days, and search ignores case and accents", () => {
  const d = parseISO("2027-01-04");
  assert.deepEqual([d.getFullYear(), d.getMonth(), d.getDate()], [2027, 0, 4]);
  assert.equal(norm("Éclair"), norm("eclair"));
});

test("the settings panel shows what is on, and locks an open network without a password", () => {
  const lan = { host: "192.168.1.5", url: "http://192.168.1.5:8790", on: false, vpn: false };
  const open = rows({ here: true, edit: true, key: false, addresses: [lan] });
  assert.match(open, /aria-checked="true" data-edit/);
  assert.match(open, /data-host="192\.168\.1\.5" disabled/);
  assert.doesNotMatch(open, /data-nokey/);
  const safe = rows({ here: true, edit: false, key: true, addresses: [lan] });
  assert.match(safe, /aria-checked="false" data-edit/);
  assert.doesNotMatch(safe, /disabled/);
  assert.match(safe, /data-nokey/);
  assert.doesNotMatch(rows({ here: false }), /<button|<input/);
});

test("a week's movement and the pace to the deadline", () => {
  const h = { "2027-01-01": { a: [0.4, null] as [number, null] } };
  assert.equal(moved(h, "a", "2027-01-08", 0.6)!.toFixed(2), "0.20");
  assert.equal(moved(h, "a", "2027-01-10", 0.6)!.toFixed(2), "0.20");   // no record exactly a week ago
  assert.equal(moved(h, "a", "2027-01-05", 0.6), null);
  assert.equal(moved(h, "b", "2027-01-08", 0.6), null);
  const n = { id: "a", title: "BIO201", pct: 0.6 } as Node;
  const road = [{ label: "Final BIO201E", days: -3 }, { label: "XBIO201", days: 1 }, { label: "Final BIO201E", days: 10 }] as Milestone[];
  assert.equal(deadline(n, road)?.days, 10);
  assert.equal(pace(n, road, h, "2027-01-08"), "Final BIO201E in 10d · 40% left: 4 a day (last week 2.9)");
  assert.equal(pace({ ...n, pct: 1 }, road, h, "2027-01-08"), "");
  assert.equal(pace({ ...n, title: "GEO" }, road, h, "2027-01-08"), "");
});

test("a check missed yesterday and open today is slipping", () => {
  const day = (date: string, done: boolean) => ({ date, checks: [{ name: "Book", done }] }) as DayView;
  const t = (done: boolean) => ({ date: "2027-01-08", checks: [{ name: "Book", done }] }) as Today;
  const [open] = habits(t(false), [day("2027-01-06", true), day("2027-01-07", false)], 4);
  assert.deepEqual(open, { name: "Book", cells: [null, true, false, false], streak: 0, slipping: true });
  const [kept] = habits(t(true), [day("2027-01-06", true), day("2027-01-07", true)], 4);
  assert.deepEqual([kept.streak, kept.slipping], [3, false]);
  assert.equal(habits(t(false), [day("2027-01-07", true)], 4)[0].streak, 1);
});
