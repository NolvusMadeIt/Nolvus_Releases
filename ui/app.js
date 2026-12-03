// Nolvus Launcher UI. Talks only to the Rust side through Tauri commands and events.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const dialog = window.__TAURI__.dialog;
const win = window.__TAURI__.window.getCurrentWindow();
const $ = (s, r = document) => r.querySelector(s);
const $$ = (s, r = document) => [...r.querySelectorAll(s)];
const GAME_NAME = { retail: "Retail", forever: "WoW Forever" };
const ORDER = ["forever", "retail"];
let state = { me: null, games: [], status: null, feed: null, settings: {}, wowRunning: false, pending: [], modules: {}, guides: { groups: [] } };

function esc(s) { return String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c])); }
function toast(msg, err = false) {
  const t = $("#toast"); t.textContent = msg; t.className = "toast" + (err ? " err" : "");
  clearTimeout(toast._t); toast._t = setTimeout(() => t.classList.add("hidden"), err ? 9000 : 6000);
}
function when(iso) { if (!iso) return ""; const d = new Date(iso); return isNaN(d) ? "" : d.toLocaleDateString(undefined, { year: "numeric", month: "short", day: "numeric" }); }
function left(iso) {
  if (!iso) return ""; const h = Math.round((new Date(iso) - Date.now()) / 3600000);
  return h <= 0 ? "expired" : h < 48 ? `${h} h left` : `${Math.round(h / 24)} days left`;
}
function mb(n) { return n ? (n / 1048576).toFixed(1) + " MB" : ""; }
// Admin text: blank line = paragraph, "- " lines = list, "## " = heading. Never HTML.
function rich(text) {
  return String(text || "").replace(/\r\n/g, "\n").split(/\n{2,}/).map((b) => b.trim()).filter(Boolean).map((b) => {
    const lines = b.split("\n");
    if (lines.every((l) => /^\s*[-*] /.test(l))) return `<ul>${lines.map((l) => `<li>${esc(l.replace(/^\s*[-*] /, ""))}</li>`).join("")}</ul>`;
    if (lines.length === 1 && b.startsWith("## ")) return `<h3>${esc(b.slice(3))}</h3>`;
    return `<p>${lines.map(esc).join("<br>")}</p>`;
  }).join("");
}
async function call(cmd, args) {
  try { return await invoke(cmd, args); }
  catch (e) {
    const m = String(e);
    if (m === "NOT_SIGNED_IN") { state.me = null; renderUser(); toast("Please sign in with Discord again.", true); }
    else toast(m, true);
    throw e;
  }
}

// ---------- window + nav ----------
$("#btn-min").onclick = () => win.minimize();
$("#btn-close").onclick = () => win.close();
function show(view) {
  $$(".nav").forEach((x) => x.classList.toggle("active", x.dataset.view === view));
  $$(".view").forEach((v) => v.classList.toggle("hidden", v.id !== "view-" + view));
  if (view === "news") markNewsSeen();
}
$$(".nav[data-view]").forEach((b) => b.onclick = () => { closeMenu(); show(b.dataset.view); });
function closeMenu() { $("#logo-menu").classList.add("hidden"); }
$("#logo-btn").onclick = (e) => { e.stopPropagation(); $("#logo-menu").classList.toggle("hidden"); };
document.addEventListener("click", (e) => { if (!e.target.closest(".menu-wrap")) closeMenu(); });
$("#menu-exit").onclick = () => win.close();
$$("[data-stab]").forEach((b) => b.onclick = () => {
  $$("[data-stab]").forEach((x) => x.classList.toggle("on", x === b));
  $$(".stab-card").forEach((c) => c.classList.toggle("hidden", c.dataset.tab !== b.dataset.stab));
});
$$(".stab-card").forEach((c) => c.classList.toggle("hidden", c.dataset.tab !== "folders"));

// ---------- user ----------
function tierOf(m) {
  if (!m) return { key: "public", label: "Public" };
  if (m.tier && m.tierLabel) return { key: m.tier, label: m.tierLabel };
  return m.allowed ? { key: "member", label: "Member" } : { key: "public", label: "Public" };
}
function renderTier() {
  const m = state.me;
  let title, text;
  if (!m) { title = "Free for everyone"; text = "Official guides ship with the addon. No key and no Discord-server role are required. Sign in with Discord if you want updates tied to your account."; }
  else if (m.banned) { title = "Blocked"; text = "This account is blocked."; }
  else { title = "Signed in"; text = "You're signed in. Official guides are free and come with the addon. The app can also send optional world data about every ten minutes if you leave that setting on."; }
  $("#tier-card").innerHTML = `<div><p class="kick">Your account</p><h2 style="margin-top:4px">${esc(title)}</h2><p>${esc(text)}</p></div>`;
}
function renderUser() {
  const box = $("#user");
  renderTier();
  if (!state.me) {
    box.innerHTML = `<button class="btn btn-dc" id="btn-login">${$("#dc-icon").innerHTML}Log in with Discord</button>`;
    $("#btn-login").onclick = login;
    $("#st-auth").textContent = "Not signed in";
    return;
  }
  const m = state.me, t = tierOf(m);
  box.innerHTML = `${m.avatar ? `<img src="${esc(m.avatar)}" alt="">` : ""}<span class="name">${esc(m.name)}</span><button class="btn btn-x" id="btn-logout-top" title="Log out">Log out</button>`;
  $("#btn-logout-top").onclick = () => $("#btn-logout").click();
  $("#st-auth").textContent = "Signed in";
}
async function login() {
  toast("Your browser opened Discord. Approve there, then come back.");
  try { applySession(await call("login")); await refreshAll(true); } catch {}
}
function applySession(s) { state.me = s.signedIn && s.me ? s.me : null; if (s.offline) toast("Can't reach Nolvus right now: " + s.error, true); renderUser(); renderChars(); }

// ---------- games ----------
function newerVer(a, b) {
  const pa = String(a || "").split(/[.-]/), pb = String(b || "").split(/[.-]/);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const x = pa[i] ?? "0", y = pb[i] ?? "0", nx = parseInt(x, 10) || 0, ny = parseInt(y, 10) || 0;
    if (nx !== ny) return nx > ny;
    if (x !== y) return x > y;
  }
  return false;
}
function gameStatus(g) {
  const s = state.status?.[g.game];
  if (!g.dir) return { cls: "red", txt: "Game folder not found", btn: null };
  if (!state.me) return { cls: "", txt: "Sign in to check", btn: null };
  if (!s) return { cls: "", txt: "Checking…", btn: null };
  if (s.error) return { cls: "red", txt: "Build refused", btn: null };
  if (!s.available) return { cls: "", txt: "No build published yet", btn: null };
  if (!g.installed) return { cls: "upd", txt: "Not installed", btn: "Install" };
  const ahead = newerVer(s.version, g.installed);
  if (ahead && state.pending.includes(g.game)) return { cls: "upd", txt: "Installs when WoW closes", btn: "Update" };
  if (ahead && s.newer) return { cls: "upd", txt: "Update " + s.version, btn: "Update" };
  if (!ahead && s.differs) return { cls: "", txt: "Up to date (" + s.version + ", some files differ)", btn: null };
  return { cls: "ok", txt: "Up to date", btn: null };
}
function renderGames() {
  $("#game-cards").innerHTML = ORDER.map((id) => state.games.find((g) => g.game === id)).filter(Boolean).map((g) => {
    const s = state.status?.[g.game], st = gameStatus(g);
    const kick = g.game === "forever" ? "WoW Forever" : "World of Warcraft · Retail";
    const title = g.game === "forever" ? "WoW Forever" : "Midnight";
    const sub = [st.txt, g.clientVersion ? "Game client " + g.clientVersion : ""].filter(Boolean).join(" · ");
    return `<div class="banner ${g.game}" style="background-image:url(img/banner-${g.game}.jpg)">
      <div class="bshade"></div>
      <img class="blogo" src="img/wow-${g.game}.png" alt="${GAME_NAME[g.game]}">
      <div class="btext">
        <span class="bkick">${esc(kick)}</span>
        <h2>${esc(title)}</h2>
        <p class="bsub"><span class="dotc ${st.cls}"></span>${esc(sub)}</p>
        <p class="bver">${g.installed ? "Installed " + esc(g.installed) : "Not installed"} · Latest signed build ${esc(s?.version || "–")}${s?.tester ? " (tester)" : ""}</p>
        <div class="bbtns">
          ${st.btn ? `<button class="btn btn-p" data-act="update" data-game="${g.game}" ${state.me && !state.me.banned ? "" : "disabled"}>${st.btn.toUpperCase()}</button>` : ""}
          <button class="btn ${st.btn ? "btn-s" : "btn-p"}" data-act="play" data-game="${g.game}">PLAY</button>
        </div>
      </div></div>`;
  }).join("");
  renderAddons(); renderSettings();
}
function renderAddons() {
  $("#addon-games").innerHTML = ORDER.map((id) => state.games.find((g) => g.game === id)).filter(Boolean).map((g) => {
    const s = state.status?.[g.game], st = gameStatus(g);
    const folders = (s?.folders || []).filter((f) => !f.optional);
    const extras = s?.modules || [];
    const mods = state.modules[g.game]?.modules || [];
    const own = new Set(g.license?.modules || []);
    return `<div class="card pad">
      <div class="row"><h3 class="grow">${GAME_NAME[g.game]}</h3><span class="pill ${st.cls}">${esc(st.txt)}</span></div>
      ${s?.error ? `<p style="color:var(--danger)">${esc(s.error)}</p>` : ""}
      ${folders.length ? (() => { const main = folders.find((f) => f.name === "NolvusQuests") || folders.find((f) => f.name === "Nolvus_Guides") || folders[0]; const todo = folders.reduce((n, f) => n + (f.state === "ok" ? 0 : (f.changed || 0) + (f.missing || 0)), 0); const anyMissing = folders.every((f) => f.state === "missing");
        return `<table><thead><tr><th>Addon</th><th>Installed</th><th>Signed build</th><th>State</th></tr></thead><tbody>
        <tr><td>Nolvus Guides</td><td class="mono">${esc(main.installed || "–")}</td><td class="mono">${esc(s.version)}</td>
          <td>${anyMissing ? `<span class="pill upd">Not installed</span>` : todo ? `<span class="pill upd">${todo} files to update</span>` : `<span class="pill ok">OK</span>`}</td></tr>
      </tbody></table>`; })() : `<p class="dim">${state.me ? "No signed build to compare with yet." : "Sign in to see your addons."}</p>`}
      ${extras.length ? `<h4 class="mt">Addon modules</h4><table><thead><tr><th>Module</th><th>Installed</th><th>Signed build</th><th></th></tr></thead><tbody>
        ${extras.map((x) => `<tr><td>${esc(x.title || x.id)}<div class="dim mono" style="font-size:11.5px">${esc(x.folders.join(", "))}</div></td><td class="mono">${esc(x.installed ? (x.have || "?") : "–")}</td><td class="mono">${esc(x.version || s.version)}</td>
          <td style="text-align:right;white-space:nowrap">${!x.installed ? `<button class="btn btn-p" data-act="modget" data-game="${g.game}" data-mod="${esc(x.id)}" ${state.me?.allowed && g.installed ? "" : "disabled"}>Get</button>`
            : `${x.newer ? `<button class="btn btn-p" data-act="modget" data-game="${g.game}" data-mod="${esc(x.id)}" ${state.me && !state.me.banned ? "" : "disabled"}>Update</button>` : ""}<button class="btn btn-s" data-act="modremove" data-game="${g.game}" data-mod="${esc(x.id)}">Remove</button>`}</td></tr>`).join("")}
      </tbody></table>` : ""}
      <div class="row mt">
        ${st.btn ? `<button class="btn btn-p" data-act="update" data-game="${g.game}">${st.btn}</button>` : ""}
      </div>
      ${g.game === "forever" ? renderForeverGuidesCard(g) : ""}
    </div>`;
  }).join("");
}

function renderForeverGuidesCard(g) {
  const groups = [
    { id: "alliance", title: "Alliance", desc: "Alliance leveling guides (levels 1-60), class, collectibles and reputation" },
    { id: "horde", title: "Horde", desc: "Horde leveling guides (levels 1-60), class, collectibles and reputation" },
  ];
  const installedMap = new Map((state.guides?.groups || []).map((x) => [x.groupId, x]));
  const err = state.guides?.error;
  return `
    <h4 class="mt">Leveling guides</h4>
    <p class="dim" style="margin-top:4px">The addon comes without guides. Pick your faction to install them. Installed guides update on their own while WoW is closed.</p>
    ${err ? `<p class="dim">${esc(err)}</p>` : ""}
    <table><thead><tr><th>Guide group</th><th>Status</th><th></th></tr></thead><tbody>
      ${groups.map((grp) => {
        const have = installedMap.get(grp.id);
        const statusTxt = !have?.installed ? "Not installed" : have.update ? `Installed${have.version ? " · v" + have.version : ""} · update available` : `Installed${have.version ? " · v" + have.version : ""} · up to date`;
        const btn = !have?.installed ? `<button class="btn btn-p" data-act="guideget" data-group="${grp.id}">Install guides</button>`
          : have.update ? `<button class="btn btn-p" data-act="guideget" data-group="${grp.id}">Update guides</button>` : "";
        return `<tr>
          <td><b>${esc(grp.title)}</b><div class="dim" style="font-size:12px">${esc(grp.desc)}</div></td>
          <td class="mono">${esc(statusTxt)}</td>
          <td style="text-align:right;white-space:nowrap">${btn}</td>
        </tr>`;
      }).join("")}
    </tbody></table>`;
}function renderChars() {
  invoke("local_characters").then((r) => { state.chars = r.characters || []; drawChars(); }).catch(() => { state.chars = []; drawChars(); });
}
const CLASS_COLOR = { DEATHKNIGHT: "#C41F3B", DEMONHUNTER: "#A330C9", DRUID: "#FF7D0A", EVOKER: "#33937F", HUNTER: "#ABD473", MAGE: "#69CCF0", MONK: "#00FF96", PALADIN: "#F58CBA", PRIEST: "#FFFFFF", ROGUE: "#FFF569", SHAMAN: "#0070DE", WARLOCK: "#9482C9", WARRIOR: "#C79C6E" };
const CLASS_NAME = { DEATHKNIGHT: "Death Knight", DEMONHUNTER: "Demon Hunter" };
function cap(s) { s = String(s || "").toLowerCase(); return s.charAt(0).toUpperCase() + s.slice(1); }
function ago(sec) {
  if (!sec) return "";
  const d = Date.now() / 1000 - sec;
  if (d < 90) return "just now";
  if (d < 3600) return Math.round(d / 60) + " min ago";
  if (d < 86400) return Math.round(d / 3600) + " h ago";
  return Math.round(d / 86400) + " d ago";
}
function drawChars() {
  const box = $("#char-cards"), list = state.chars || [];
  if (!list.length) { box.innerHTML = `<div class="card pad"><p class="dim">No characters found yet. Pick your game folder in Settings, then log in to a character once.</p></div>`; return; }
  box.innerHTML = list.map((c) => {
    const col = CLASS_COLOR[c.class] || "#99a1af";
    const cls = CLASS_NAME[c.class] || cap(c.class);
    const pct = c.xp != null && c.xpMax ? Math.min(100, Math.round(c.xp / c.xpMax * 100)) : null;
    const gold = c.money != null ? Math.floor(c.money / 10000) : null;
    const where = [c.zone, ago(c.seen)].filter(Boolean).join(" · ");
    const g = c.guide;
    return `<div class="ccard" style="--cc:${col}">
      <div class="ctop"><div class="cname" style="color:${col}">${esc(c.name)}</div>${c.level != null ? `<div class="clvl">${c.level}</div>` : ""}</div>
      <div class="csub">${[c.race && esc(c.race.replace(/([a-z])([A-Z])/g, "$1 $2")), c.class && esc(cls)].filter(Boolean).join(" ") || "No details yet"}</div>
      <div class="cmeta"><span class="${c.faction === "Horde" ? "fh" : c.faction === "Alliance" ? "fa" : ""}">${esc(c.faction || "")}</span><span>${GAME_NAME[c.game] || ""}</span>${gold != null ? `<span>${gold.toLocaleString()} g</span>` : ""}</div>
      ${pct != null ? `<div class="cxp"><i style="width:${pct}%"></i></div>` : ""}
      ${g ? `<div class="cguide">${esc(g.title)}${g.step && g.count ? ` · step ${g.step}/${g.count}` : ""}</div>` : ""}
      <div class="cwhere">${esc(where) || (c.hasData ? "" : "Log in once with Nolvus Guides on to fill this in.")}</div>
    </div>`;
  }).join("");
}const STAGED_NEWS = [{
  slug: "nolvus-forever-free-for-everyone",
  title: "Nolvus Forever is free for everyone",
  summary: "Every official guide ships with the addon. No access codes, no Discord-server gate, and no keys. Sign in with Discord or Battle.net if you want an account. Opt-in world data can go to our database about every ten minutes through this app.",
  body: "Nolvus Guides for WoW Forever is free for everyone. The next Forever build installs the full guide pack with the addon. You do not need an unlock code, a license key, or a Discord-server role. Joining the Nolvus Discord is welcome, not required.\n\nIf you leave data sharing on, this app forwards opt-in discoveries about every ten minutes, without your character name.",
  published: "2026-12-01T13:00:00-05:00",
  url: "https://nolvusaddons.vercel.app/updates/nolvus-forever-free-for-everyone",
}];
function renderFeed() {
  const f = state.feed || { news: [] };
  const have = new Set((f.news || []).map((n) => n.slug));
  const news = [...STAGED_NEWS.filter((n) => !have.has(n.slug)), ...(f.news || [])];
  $("#news-list").innerHTML = news.slice(0, 4).map((n) => `<div class="nitem"><h4>${esc(n.title)}</h4><div class="when">${when(n.published)}</div><div class="prose"><p>${esc(n.summary || "")}</p></div></div>`).join("")
    || `<p class="dim">No news yet.</p>`;
  $("#news-full").innerHTML = news.map((n) => `<div class="nitem"><h3>${esc(n.title)}</h3><div class="when">${when(n.published)}</div>
      <div class="prose">${rich(n.body || n.summary)}</div>${n.url ? `<div class="row mt"><button class="btn btn-s btn-sm" data-act="link" data-url="${esc(n.url)}">Open on the site</button></div>` : ""}</div>`).join("")
    || `<p class="dim">No news yet.</p>`;
  const notes = (f.updates || []).map((u) => `<div class="nitem"><h3>${esc(u.title)} <span class="pill">${esc(u.version)}</span> <span class="pill">${esc(u.game === "both" ? "Both games" : GAME_NAME[u.game] || u.game)}</span></h3>
      <div class="when">${when(u.released)} · ${esc(u.product)}</div><div class="prose">${rich(u.body)}</div></div>`);
  const rel = ORDER.filter((g) => state.status?.[g]?.available && state.status[g].notes).map((g) => `<div class="nitem"><h3>Build ${esc(state.status[g].version)} <span class="pill">${GAME_NAME[g]}</span></h3>
      <div class="when">${when(state.status[g].published)} · ${mb(state.status[g].size)}</div><div class="prose">${rich(state.status[g].notes)}</div></div>`);
  $("#updates-full").innerHTML = [...rel, ...notes].join("") || `<p class="dim">No update notes yet.</p>`;
  const newest = news[0]?.slug || "";
  $("#news-dot").classList.toggle("hidden", !newest || newest === state.settings.seenNews);
}
function markNewsSeen() {
  const newest = state.feed?.news?.[0]?.slug;
  if (newest && newest !== state.settings.seenNews) {
    invoke("set_setting", { key: "seenNews", value: newest }).then((s) => { state.settings = s; renderFeed(); }).catch(() => {});
  }
}
function renderSettings() {
  $("#settings-rows").innerHTML = state.games.map((g) => `
    <div class="srow"><b>${GAME_NAME[g.game]}</b><div class="grow"><div class="path">${esc(g.dir || "Not found")}</div><span class="dim">Play starts: ${esc(g.playExe || "nothing picked")}</span></div>
    <button class="btn btn-s" data-act="pickdir" data-game="${g.game}">Game folder…</button>
    <button class="btn btn-s" data-act="pickexe" data-game="${g.game}">Play exe…</button></div>`).join("");
  const s = state.settings;
  $$("[data-set=closeToTray]").forEach((b) => b.classList.toggle("on", String(s.closeToTray) === b.dataset.val));
  $$("[data-toggle]").forEach((i) => { i.checked = !!s[i.dataset.toggle]; });
  const sel = $("#toast-minutes"), mins = s.toastChoices || [10, 20, 30, 60, 120];
  sel.innerHTML = mins.map((m) => `<option value="${m}">${m < 60 ? m + " minutes" : m === 60 ? "1 hour" : m / 60 + " hours"}</option>`).join("");
  sel.value = String(s.toastMinutes || 20);
  sel.disabled = s.updateToasts === false;
  const cs = s.collectStatus || {};
  const el = $("#collect-status");
  if (el) {
    const when = cs.lastUpload ? (Number(cs.lastUpload) > 1000000000 ? new Date(Number(cs.lastUpload) * 1000) : new Date(cs.lastUpload)) : null;
    const whenTxt = when && !isNaN(when) ? when.toLocaleString() : "never";
    const err = cs.error ? ` Last error: ${cs.error}` : "";
    el.textContent = s.collectData
      ? `Last upload: ${whenTxt}. Sent: ${cs.npcs || 0} NPC/object locations, ${cs.vendors || 0} vendor lists, ${cs.givers || 0} quest givers, ${cs.quests || 0} quest accept/turn-ins.${err}`
      : "Off. Nothing is sent.";
  }
}
function renderStatus() {
  $("#st-wow").textContent = state.wowRunning ? (state.pending.length ? "WoW running · update waits until it closes" : "WoW running") : "WoW closed";
  $("#st-wow").className = state.wowRunning && state.pending.length ? "warn" : "";
}

async function loadGames() {
  try { const g = await invoke("games"); state.games = g.games; state.wowRunning = g.wowRunning; state.pending = g.pending || []; $("#st-ver").textContent = "Launcher " + g.version; } catch {}
  try { state.guides = await invoke("installed_guide_groups"); } catch {}
}
async function refreshAll(check = false) {
  await loadGames();
  if (state.me?.allowed) {
    if (check) { try { state.status = await invoke("releases"); } catch (e) { if (String(e) !== "NOT_SIGNED_IN") toast(String(e), true); } }
    else { const s = await invoke("last_status").catch(() => null); if (s) state.status = s; else { try { state.status = await invoke("releases"); } catch {} } }
    for (const g of ORDER) invoke("modules", { game: g }).then((m) => { state.modules[g] = m; renderAddons(); }).catch(() => {});
  }
  invoke("feed").then((f) => { state.feed = f; renderFeed(); }).catch(() => {});
  renderUser(); renderGames(); renderFeed(); renderChars(); renderStatus();
}

// ---------- actions ----------
const AFTER = {
  none: "Installed. Start the game when you're ready.",
  reload: "Installed. In game, type /reload to load it.",
  restart: "Installed. New files were added, so fully quit WoW and start it again (a /reload is not enough).",
};
document.addEventListener("click", async (e) => {
  const b = e.target.closest("[data-act]"); if (!b) return;
  const game = b.dataset.game, act = b.dataset.act;
  b.disabled = true;
  try {
    if (act === "update") {
      $("#st-build-text").textContent = "Checking the signed build…";
      const r = await call("update", { game });
      $("#st-build-text").textContent = `Signed build verified (${GAME_NAME[game]} ${r.version})`;
      toast(AFTER[r.action] || AFTER.none);
    } else if (act === "modget") {
      const r = await call("module_get", { game, module: b.dataset.mod });
      toast(AFTER[r.action] || AFTER.none);
    } else if (act === "modremove") {
      if (!confirm(`Remove this module from ${GAME_NAME[game]}? Its folder is deleted (no backup copy).`)) return;
      await call("module_remove", { game, module: b.dataset.mod });
      toast("Module removed. In game, /reload to finish.");
    } else if (act === "play") {
      await call("play", { game });
    } else if (act === "renew") {
      const r = await call("renew_license", { game });
      toast(r.written ? `License renewed (${left(r.expires)}). In game, /reload to load it.` : "License renewed. Install the addon to use it.");
    } else if (act === "guideget") {
      const grp = b.dataset.group;
      const r = await call("install_guide_group", { group: grp });
      if (r.summary) state.guides = r.summary;
      toast(`${r.title} guides ${r.files ? "installed" : "are up to date"}. ` + (r.files ? (AFTER[r.action] || AFTER.none) : ""));
    } else if (act === "pickdir") {
      const cur = (state.games.find((x) => x.game === game) || {}).dir;
      const dir = await dialog.open({ directory: true, defaultPath: cur || undefined, title: `Pick your ${game === "forever" ? "_forever_" : "_retail_"} folder (the AddOns folder works too)` });
      if (dir) { const g = await call("set_game_dir", { game, dir }); state.games = g.games; }
    } else if (act === "pickexe") {
      const exe = await dialog.open({ title: "Pick what Play starts", filters: [{ name: "Programs", extensions: ["exe"] }] });
      if (exe) { const g = await call("set_play_exe", { game, exe }); state.games = g.games; }
    } else if (act === "link") {
      await call("open_link", { url: b.dataset.url });
    }
  } catch {} finally { b.disabled = false; if (!["link", "play"].includes(act)) refreshAll(["update", "modget", "modremove"].includes(act)); }
});
$$("[data-set]").forEach((b) => b.onclick = async () => {
  try { state.settings = await call("set_setting", { key: b.dataset.set, value: b.dataset.val === "true" }); renderSettings(); } catch {}
});
$$("[data-toggle]").forEach((i) => i.onchange = async () => {
  try { state.settings = await call("set_setting", { key: i.dataset.toggle, value: i.checked }); } catch {}
  if (i.dataset.toggle === "collectData" && i.checked && state.me) {
    try { const st = await call("collect_now"); if (state.settings) state.settings.collectStatus = st; } catch (e) { if (state.settings) state.settings.collectStatus = { ...(state.settings.collectStatus || {}), error: String(e) }; }
  }
  renderSettings();
});
$("#toast-minutes").onchange = async (e) => {
  try { state.settings = await call("set_setting", { key: "toastMinutes", value: Number(e.target.value) }); } catch {} renderSettings();
};
$("#btn-testtoast").onclick = () => { invoke("test_toast").catch(() => {}); };
$("#btn-logout").onclick = async () => { await call("logout"); state.me = null; state.status = null; state.modules = {}; renderUser(); refreshAll(); };
$("#btn-check").onclick = async () => { toast("Checking for updates…"); await invoke("check_now").catch(() => {}); refreshAll(true); };
const SOCIALS = [
  { href: "https://discord.gg/uAekfZ4uDN", label: "Discord" },
  { href: "https://github.com/NolvusMadeIt", label: "GitHub" },
  { href: "https://www.curseforge.com/wow/addons/nolvus", label: "CurseForge" },
  { href: "https://www.buymeacoffee.com/spiritbocs", label: "Buy Me a Coffee" },
];
$("#nav-discord").onclick = () => { call("open_link", { url: (state.me?.discordInvite || SOCIALS[0].href) }).catch(() => {}); };
$("#menu-selfupdate").onclick = () => { closeMenu(); $("#btn-selfupdate").click(); };
$("#btn-discord").onclick = () => { call("open_link", { url: (state.me?.discordInvite || SOCIALS[0].href) }).catch(() => {}); };
document.querySelectorAll("[data-social]").forEach((b) => {
  b.onclick = () => { const s = SOCIALS.find((x) => x.label === b.dataset.social); if (s) call("open_link", { url: s.href }).catch(() => {}); };
});

$("#btn-selfupdate").onclick = async () => {
  try {
    const r = await call("check_self_update", { installNow: false });
    if (!r.available) return toast("The launcher is up to date.");
    if (confirm(`Launcher ${r.version} is available. Install now? The launcher will restart.`)) await call("check_self_update", { installNow: true });
  } catch {}
};


// ---------- background events ----------
listen("nolvus://status", (e) => { state.status = e.payload; loadGames().then(() => { renderGames(); renderFeed(); renderStatus(); }); });
listen("nolvus://installed", (e) => { const p = e.payload; toast(`${GAME_NAME[p.game]} updated to ${p.result.version}. ` + (AFTER[p.result.action] || "")); refreshAll(); });
listen("nolvus://license", () => { loadGames().then(() => { renderTier(); renderGames(); }); });
listen("nolvus://guides", (e) => { const p = e.payload || {}; if (p.summary) state.guides = p.summary; if (p.title) toast(`${p.title} guides ${p.auto ? "updated" : "installed"}. ` + (AFTER[p.action] || AFTER.none)); renderAddons(); });
listen("nolvus://feed", (e) => { state.feed = e.payload.feed; renderFeed(); });
listen("nolvus://note", (e) => { if (e.payload?.error) $("#st-build-text").textContent = e.payload.error; });

// ---------- start ----------
(async () => {
  try { state.settings = await invoke("get_settings"); } catch {}
  renderUser(); renderChars();
  try { applySession(await invoke("session")); } catch {}
  await refreshAll();
  if (state.me) invoke("check_self_update", { installNow: false }).then((r) => { if (r.available) toast(`Launcher ${r.version} is available (Settings).`); }).catch(() => {});
  setInterval(async () => {
    try { state.wowRunning = await invoke("wow_running"); const g = await invoke("games"); state.pending = g.pending || []; renderStatus(); } catch {}
  }, 30000);
})();
