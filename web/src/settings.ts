// The settings panel: ticking, the phone and its password, and where the config file is.
// The server writes these into the config file, and only when asked from its own computer.
import type { Data } from "./types";
import { $, esc } from "./util";

export interface Address { host: string; url: string; on: boolean; vpn: boolean }
export interface Settings { here: boolean; edit?: boolean; key?: boolean; claude?: boolean; addresses?: Address[] }

// Inside the desktop app the page may call a few window commands (see app/capabilities).
type Invoke = <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
const app = (): Invoke | null => (window as unknown as { __TAURI__?: { core?: { invoke: Invoke } } }).__TAURI__?.core?.invoke ?? null;

const sw = (on: boolean, attr: string, label: string): string =>
  `<button class="switch${on ? " on" : ""}" role="switch" aria-checked="${on}" ${attr}><span class="box">[${on ? "x" : " "}]</span> ${label}</button>`;

/** The rows of the panel (no page needed, so `npm test` can check them). */
export function rows(s: Settings): string {
  if (!s.here) return `<div class="muted">settings</div><div>These can only be changed on the computer Atlas runs on.</div>`;
  const list = s.addresses ?? [];
  const phone = list.map(a => {
    const locked = !a.on && !a.vpn && !s.key;
    const what = a.vpn ? "VPN: only your own devices reach it" : locked ? "your network: set a password first" : "your network";
    return `<div class="addr">${sw(a.on, `data-host="${esc(a.host)}"${locked ? " disabled" : ""}`, `<span class="path">${esc(a.url)}</span>`)} <span class="muted">${what}</span></div>`;
  }).join("");
  return `<div class="muted">ticking</div>
    <div>${sw(!!s.edit, "data-edit", "tick tasks on this page")}
      <div class="muted">Writes only the mark: <code>[ ]</code> ↔ <code>[x]</code>, or a <code>✓</code> in front of a plan item. Off: your notes cannot be ticked here.</div></div>
    <div class="muted">claude</div>
    <div>${sw(!!s.claude, "data-claude", "Claude keeps this map up to date")}
      <div class="muted">The map moves into your notes folder, where Claude sessions can edit it, and Atlas lists what needs fixing in <code>.atlas/requests.md</code>. Off: Atlas works on its own.</div></div>
    <div class="muted">phone</div>
    <div>${phone || `<span class="muted">This computer has no network address right now.</span>`}
      ${list.some(a => a.on) ? `<div class="muted">Open the address on the phone${s.key ? " and enter the password once" : ""}.</div>` : ""}</div>
    <div class="muted">password</div>
    <form id="keyform">
      <input type="password" name="key" minlength="6" required autocomplete="new-password" aria-label="phone password" placeholder="${s.key ? "set · type a new one to change it" : "none · at least 6 characters"}">
      <button>${s.key ? "change" : "set"}</button>
      ${s.key ? `<button type="button" data-nokey>remove</button>` : ""}
      <div class="muted">${s.key ? "Other devices enter it once. A new password signs all of them out." : "Asked from every other device, never on this computer. Ticking from the phone needs one."}</div>
    </form>`;
}

let now: Settings | null = null;

async function save(change: Record<string, unknown>): Promise<string> {
  try {
    const r = await fetch("/api/settings", {
      method: "POST", headers: { "Content-Type": "application/json", "X-Atlas": "settings" }, body: JSON.stringify(change),
    });
    const j = await r.json().catch(() => null);
    if (r.ok) { now = j as Settings; return ""; }
    return j?.error ?? `HTTP ${r.status}`;
  } catch { return "no connection"; }
}

function draw(d: Data, error = "", said = ""): void {
  const el = $("#cfgpanel")!;
  const probs = d.problems;
  el.innerHTML = `<h2><b>settings</b><span class="spacer"></span><button class="plain" data-close><kbd>esc</kbd> close</button></h2>
    <div class="cfgbody">
      ${now ? rows(now) : `<div class="muted">settings</div><div class="muted">loading…</div>`}
      ${error || said ? `<div></div><div role="status" class="${error ? "bad" : "ok"}">${esc(error || said)}</div>` : ""}
      <div class="muted">problems</div>
      <div>${probs.length ? `<ul>${probs.map(p => `<li class="warn">${esc(p)}</li>`).join("")}</ul>` : '<span class="ok">none</span>'}</div>
      ${d.claude ? `<div class="muted">for claude</div>
      <div>${d.claude.requests.length ? `<ul>${d.claude.requests.map(r => `<li>${esc(r)}</li>`).join("")}</ul>` : '<span class="ok">nothing to fix</span>'}
        ${d.claude.map ? `<div class="muted">map: <span class="path">${esc(d.claude.map)}</span></div>` : ""}</div>` : ""}
      <div class="muted">config</div>
      <div><span class="path">${esc(d.config_path ?? "?")}</span>
        <div class="muted">Goals, plan and colours live in this file. Saving it updates the page; a broken edit is listed above and the last good config stays.</div></div>
      <div class="muted">atlas</div><div>${esc(d.version ?? "?")}</div>
    </div>
    ${app() ? `<div class="cfgacts">
      <button data-act="open_config"><kbd>e</kbd> open in editor</button>
      <button data-act="show_config"><kbd>f</kbd> show in folder</button>
      <button data-act="change_folder"><kbd>n</kbd> choose another notes folder…</button></div>` : ""}`;
  const send = async (change: Record<string, unknown>, done: string): Promise<void> => {
    el.querySelectorAll<HTMLButtonElement>(".cfgbody button").forEach(b => { b.disabled = true; });
    const e = await save(change);
    if (!el.hidden) draw(d, e, done);
  };
  el.querySelector("[data-close]")!.addEventListener("click", () => { el.hidden = true; });
  el.querySelector("[data-edit]")?.addEventListener("click", () => void send({ edit: !now!.edit }, now!.edit ? "Ticking is off." : "Ticking is on."));
  el.querySelector("[data-claude]")?.addEventListener("click", () => void send({ claude: !now!.claude }, now!.claude ? "Claude mode is off." : "Claude mode is on."));
  el.querySelectorAll<HTMLElement>("[data-host]").forEach(b => b.addEventListener("click", () => {
    const on = b.getAttribute("aria-checked") !== "true";
    void send({ host: { address: b.dataset.host, on } }, on ? "Open for your phone." : "Closed.");
  }));
  el.querySelector("[data-nokey]")?.addEventListener("click", () => void send({ key: "" }, "Password removed."));
  el.querySelector<HTMLFormElement>("#keyform")?.addEventListener("submit", e => {
    e.preventDefault();
    void send({ key: (e.target as HTMLFormElement).key.value }, "Password saved.");
  });
  el.querySelectorAll<HTMLElement>("button[data-act]").forEach(b => b.addEventListener("click", () => act(d, b.dataset.act!)));
}

function act(d: Data, cmd: string): void {
  app()?.(cmd).catch(e => draw(d, String(e)));
}

export async function openSettings(d: Data): Promise<void> {
  const el = $("#cfgpanel")!;
  el.hidden = false;
  draw(d);
  const r = await fetch("/api/settings", { cache: "no-store" }).catch(() => null);
  now = r?.ok ? await r.json() as Settings : null;
  if (!el.hidden) draw(d, now ? "" : "the settings could not be loaded");
}

/** New data while the panel is open; a password being typed stays. */
export function refreshSettings(d: Data): void {
  const el = $("#cfgpanel")!, input = el.querySelector("input");
  if (!el.hidden && !(input && (input.value || input === document.activeElement))) draw(d);
}

/** A key pressed while the panel is open. */
export function settingsKey(d: Data, e: KeyboardEvent): void {
  if (e.key === "Escape") { e.preventDefault(); $("#cfgpanel")!.hidden = true; return; }
  if (e.ctrlKey || e.metaKey || e.altKey || (e.target instanceof Element && e.target.matches("input"))) return;
  const cmd = ({ e: "open_config", f: "show_config", n: "change_folder" } as Record<string, string>)[e.key];
  if (e.key === "c") { e.preventDefault(); $("#cfgpanel")!.hidden = true; }
  else if (cmd) act(d, cmd);
}
