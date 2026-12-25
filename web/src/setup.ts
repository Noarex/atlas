// First start of the desktop app: pick a notes folder, the app writes a starter
// config and switches to the map. Only runs inside the Tauri window.
export {};

interface KnownVault { name: string; path: string }
declare global {
  interface Window {
    __TAURI__: {
      core: { invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> };
      dialog: { open(o: Record<string, unknown>): Promise<string | null> };
    };
  }
}

const T = window.__TAURI__;
const $ = <E extends HTMLElement>(s: string) => document.querySelector(s) as E;
const esc = (s: string) => s.replace(/[&<>"]/g, c => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]!);

function error(msg: string): void {
  const e = $("#err");
  e.textContent = msg;
  e.hidden = !msg;
}

async function pick(path: string): Promise<void> {
  error("");
  document.body.classList.add("busy");
  try {
    await T.core.invoke("create_config", { vault: path });
  } catch (e) {
    error(String(e));
  } finally {
    document.body.classList.remove("busy");
  }
}

async function main(): Promise<void> {
  const why = new URLSearchParams(location.search).get("error");
  if (why) error(`${why}\n\nPick a folder to write a fresh config (the old one is kept as a .bak file), or fix the file and restart Atlas.`);
  if (new URLSearchParams(location.search).get("again")) {
    const back = $("#back");
    back.hidden = false;
    const goBack = () => T.core.invoke("back_to_map").catch(e => error(String(e)));
    back.addEventListener("click", goBack);
    document.addEventListener("keydown", e => { if (e.key === "Escape") void goBack(); });
  }
  $("#cfg").textContent = await T.core.invoke<string>("config_path");
  const vaults = await T.core.invoke<KnownVault[]>("known_vaults");
  const ul = $("#vaults");
  ul.innerHTML = vaults.length
    ? vaults.map((v, i) => `<li><button class="pick" data-i="${i}"><b>${esc(v.name)}</b> <span class="muted">${esc(v.path)}</span></button></li>`).join("")
    : '<li class="nodata">none found</li>';
  ul.querySelectorAll<HTMLElement>("button[data-i]").forEach(a => a.addEventListener("click", () => pick(vaults[Number(a.dataset.i)].path)));
  $("#other").addEventListener("click", async () => {
    const dir = await T.dialog.open({ directory: true, title: "Your notes folder" });
    if (dir) await pick(dir);
  });
}

main().catch(e => error(String(e)));
