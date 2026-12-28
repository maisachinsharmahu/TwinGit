"use strict";
/* The page. It knows nothing by itself: it shows what the program says and
   sends back what the person wants. */
const app = { s: null, tab: "home", fresh: true, open: 0, find: "", only: "all", busy: null, box: null, map: null, year: 0, whose: 0, log: {}, gh: null, chosen: null, days: null, back: { repo: "", day: "" } };

/** Makes an element: h("div.name", { onclick }, "text", others). */
const h = (tag, more, ...kids) => {
  const [name, ...cls] = tag.split(".");
  const e = document.createElement(name);
  if (cls.length) e.className = cls.join(" ");
  for (const [k, v] of Object.entries(more || {})) {
    if (k.startsWith("on")) e.addEventListener(k.slice(2), v);
    else if (v === true) e.setAttribute(k, "");
    else if (v !== false && v != null) e.setAttribute(k, v);
  }
  e.append(...kids.flat(9).filter(k => k != null && k !== false));
  return e;
};
const drawn = (box, html, w, tall = w) => {
  const e = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  e.setAttribute("viewBox", box);
  e.setAttribute("width", w);
  e.setAttribute("height", tall);
  e.innerHTML = html;
  return e;
};
const calm = matchMedia("(prefers-reduced-motion: reduce)").matches;

const calls = new Map();
let count = 0;
app.call = (cmd, more) => new Promise((yes, no) => {
  calls.set(++count, { yes, no });
  webkit.messageHandlers.twingit.postMessage(JSON.stringify({ id: count, cmd, ...more }));
});
app.reply = r => {
  const c = calls.get(r.id);
  calls.delete(r.id);
  if (c) "error" in r ? c.no(r.error) : c.yes(r.ok);
};

/* Pictures */
const pic = (name, size) => h("img", { src: ART[name], width: size, height: size, alt: "", draggable: "false" });
const LINES = {
  home: '<rect x="2.5" y="2.5" width="6" height="7" rx="1.6"/><rect x="11.5" y="2.5" width="6" height="4" rx="1.6"/><rect x="2.5" y="12.5" width="6" height="5" rx="1.6"/><rect x="11.5" y="9.5" width="6" height="8" rx="1.6"/>',
  repos: '<circle cx="5.5" cy="4.5" r="2"/><circle cx="5.5" cy="15.5" r="2"/><circle cx="14.5" cy="7" r="2"/><path d="M5.5 6.500v7M14.500 9c0 3-5.500 2.500-8.300 4.700"/>',
  mac: '<rect x="3.500" y="4" width="13" height="9" rx="1.800"/><path d="M1.800 16h16.400"/>',
  back: '<path d="M3 4v4.500h4.500"/><path d="M3.400 8.500A7 7 0 1 1 3.200 12"/><path d="M10 6.700V10l2.300 1.500"/>',
  settings: '<path d="M3 6h7M14 6h3M3 14h3M10 14h7"/><circle cx="12" cy="6" r="2"/><circle cx="8" cy="14" r="2"/>',
  warn: '<path d="M10 3 18 16.500H2z"/><path d="M10 8v4M10 14.200v.100"/>',
  tip: '<circle cx="10" cy="10" r="7.500"/><path d="M10 9v5M10 6.200v.100"/>',
  check: '<path d="M4 10.500 8.200 14.500 16 6"/>',
  add: '<path d="M10 4v12M4 10h12"/>',
  clock: '<circle cx="10" cy="10" r="7.500"/><path d="M10 5.800V10l3 1.800"/>',
  shield: '<path d="M10 2.500 16.500 5v5c0 4-2.800 6.500-6.500 7.700C6.300 16.500 3.500 14 3.500 10V5z"/><path d="m7.200 10 2 2 3.600-4"/>',
};
const icon = (name, size = 18) => drawn("0 0 20 20", `<g fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">${LINES[name]}</g>`, size);
/* GitHub's and Google Drive's marks show what is connected. */
const hub = size => drawn("0 0 16 16", '<path fill="currentColor" d="M8 0c4.42 0 8 3.58 8 8a8.013 8.013 0 0 1-5.45 7.59c-.4.08-.55-.17-.55-.38 0-.27.01-1.13.01-2.2 0-.75-.25-1.23-.54-1.48 1.78-.2 3.65-.88 3.65-3.95 0-.88-.31-1.59-.82-2.15.08-.2.36-1.02-.08-2.12 0 0-.67-.22-2.2.82-.64-.18-1.32-.27-2-.27-.68 0-1.36.09-2 .27-1.53-1.03-2.2-.82-2.2-.82-.44 1.1-.16 1.92-.08 2.12-.51.56-.82 1.28-.82 2.15 0 3.06 1.86 3.75 3.64 3.95-.23.2-.44.55-.51 1.07-.46.21-1.61.55-2.33-.66-.15-.24-.6-.83-1.23-.82-.67.01-.27.38.01.53.34.19.73.9.82 1.13.16.45.68 1.31 2.69.94 0 .67.01 1.3.01 1.49 0 .21-.15.45-.55.38A7.995 7.995 0 0 1 0 8c0-4.42 3.58-8 8-8Z"/>', size);
const gdrive = size => drawn("0 0 87.3 78", '<path fill="#0066da" d="m6.6 66.85 3.85 6.65c.8 1.4 1.95 2.5 3.3 3.3l13.75-23.8H0c0 1.55.4 3.1 1.2 4.5z"/><path fill="#00ac47" d="M43.65 25 29.9 1.2c-1.35.8-2.5 1.9-3.3 3.3l-25.4 44A9.06 9.06 0 0 0 0 53h27.5z"/><path fill="#ea4335" d="M73.55 76.8c1.35-.8 2.5-1.9 3.3-3.3l1.6-2.75 7.65-13.25c.8-1.4 1.2-2.95 1.2-4.5H59.8l5.85 11.5z"/><path fill="#00832d" d="M43.65 25 57.4 1.2C56.05.4 54.5 0 52.9 0H34.4c-1.6 0-3.15.45-4.5 1.2z"/><path fill="#2684fc" d="M59.8 53H27.5L13.75 76.8c1.35.8 2.9 1.2 4.5 1.2h50.8c1.6 0 3.15-.45 4.5-1.2z"/><path fill="#ffba00" d="M73.4 26.5 60.7 4.5c-.8-1.4-1.95-2.5-3.3-3.3L43.65 25 59.8 53h27.45c0-1.55-.4-3.1-1.2-4.5z"/>', size);
const HUES = ["#3b76f6", "#12a150", "#c026d3", "#e0590b", "#0891b2", "#8b5cf6", "#d9264a", "#a16207"];
/* Each account keeps the colour it was first shown with. */
const seen = [];
const own = login => HUES[(seen.includes(login) ? seen.indexOf(login) : seen.push(login) - 1) % HUES.length];
const hue = name => HUES[[...name].reduce((n, c) => n * 31 + c.charCodeAt(0) >>> 0, 7) % HUES.length];
function face(a, size) {
  if (a.face) return h("img.face", { src: "data:image/png;base64," + a.face, width: size, height: size, alt: "" });
  return h("span.face", { style: `width:${size}px;height:${size}px;background:${own(a.login)};font-size:${size * .44}px` }, a.login[0].toUpperCase());
}
/* The colours GitHub gives to languages. */
const LANGS = { JavaScript: "#f1e05a", TypeScript: "#3178c6", Rust: "#dea584", Python: "#3572a5", HTML: "#e34c26", CSS: "#663399", Go: "#00add8", Java: "#b07219", Swift: "#f05138", Kotlin: "#a97bff", "C++": "#f34b7d", C: "#8a8a8a", "C#": "#178600", PHP: "#7a86b8", Ruby: "#a01e24", Shell: "#89e051", Dart: "#00b4ab", Vue: "#41b883", Svelte: "#ff3e00", "Jupyter Notebook": "#da5b0b", SCSS: "#c6538c", Lua: "#5b6fd6", HCL: "#844fba", MDX: "#fcb32c", Astro: "#ff5a03" };
const colour = r => LANGS[r.lang] || (r.lang ? hue(r.lang) : "#7f8aa3");
const tile = (r, size) => h("span.tile", { style: `width:${size}px;height:${size}px;font-size:${size * .42}px;background:color-mix(in oklab, ${colour(r)} 22%, var(--card));color:color-mix(in oklab, ${colour(r)} 62%, var(--ink))` }, r.name.replace(/^\W+/, "").slice(0, 2).toLowerCase() || "·");

/* Words */
const day = 86400;
const many = (n, one, more = one + "s") => `${n.toLocaleString()} ${n === 1 ? one : more}`;
const hour = d => d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
const ago = t => {
  if (!t) return "never";
  const s = app.s.now - t, date = x => new Date(x * 1000).toDateString();
  if (s < 90) return "just now";
  if (s < 3600) return `${Math.round(s / 60)} min ago`;
  if (date(t) === date(app.s.now)) return `today, ${hour(new Date(t * 1000))}`;
  if (date(t) === date(app.s.now - day)) return "yesterday";
  const n = Math.round(s / day);
  return n < 45 ? `${n} days ago` : new Date(t * 1000).toLocaleDateString("en-GB", { day: "numeric", month: "short", year: "numeric" });
};
const DAYS = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const nth = n => n + (n % 100 > 10 && n % 100 < 14 ? "th" : ["th", "st", "nd", "rd"][n % 10] || "th");
const soon = t => {
  const d = new Date(t * 1000), n = Math.round((new Date(d).setHours(0, 0, 0, 0) - new Date(app.s.now * 1000).setHours(0, 0, 0, 0)) / 864e5);
  return (n < 1 ? "Today" : n === 1 ? "Tomorrow" : n < 7 ? DAYS[(d.getDay() + 6) % 7] : d.toLocaleDateString("en-GB", { day: "numeric", month: "short" })) + ", " + hour(d);
};
/** Every copy there is: the full backups and the one on GitHub. */
const kept = () => [...app.s.places, ...(app.s.twin ? [app.s.twin] : [])];
const placeName = p => p.kind === "github" ? "Another GitHub" : p.kind === "drive" ? "Google Drive" : p.path.startsWith("/Volumes/") ? p.path.split("/")[2] : "This Mac";
const placeWhere = p => p.kind === "github" ? p.login : p.kind === "drive" ? p.email : p.path;
const placePic = (p, size) => p.kind === "github" ? hub(size * .7) : p.kind === "drive" ? gdrive(size * .74) : pic(p.path.startsWith("/Volumes/") ? "disk" : "laptop", size);
const active = r => !r.gone && app.s.accounts.some(a => a.login === r.account && !a.lost && !a.skip.includes(r.id));
const branch = w => w.replace(/^(wiki )?(heads|tags)\//, "$1");

/** What needs the person, the most important first. */
function needs() {
  const s = app.s, all = [];
  const add = (text, button, act, mild) => all.push({ text, button, act, mild });
  for (const a of s.accounts.filter(a => !a.lost)) {
    const e = a.health && a.health.error;
    if (!e) continue;
    if (e.includes("suspended")) add(`GitHub has suspended ${a.login}. Your copy from ${ago(a.health.good)} is safe.`, "What now?", () => go("back"));
    else add(`${a.login}: ${e}`, e.includes("Sign in") ? "Sign in" : "Try again", e.includes("Sign in") ? signIn : run);
  }
  for (const p of s.places) {
    const e = p.health && p.health.error;
    if (e) add(`${placeName(p)}: ${e}`, e.includes("Sign in") ? "Sign in" : "Try again", e.includes("Sign in") ? addDrive : run);
  }
  const te = s.twin?.health?.error;
  if (te) add(`Second copy on GitHub: ${te}`, /sign[- ]in/i.test(te) ? "Sign in" : "Try again", /sign[- ]in/i.test(te) ? twinPage : run);
  const bad = s.repos.filter(r => r.error && active(r));
  const tight = bad.filter(r => r.error.startsWith("Too little space"));
  if (tight.length) add(`${many(tight.length, "repository does", "repositories do")} not fit on the disk with the working copies.`, "Choose a disk", moveShelf);
  else if (bad.length) add(bad.length === 1 ? `${bad[0].name}: ${bad[0].error}` : `${many(bad.length, "repository", "repositories")} could not be copied.`, "Show", () => { app.only = "bad"; go("repos"); });
  if (s.last && s.now - s.last > { hour: 1, day: 3, week: 10, month: 35 }[s.when.every] * day && !all.length) add(`The last backup is from ${ago(s.last)}.`, "Back up now", run);
  if (!s.keyNoted) add("Your recovery key is only on this Mac. Without it nobody can open the backup.", "Save it", showKey);
  if (!s.daily) add("Backups do not run by themselves yet.", "Choose a time", () => go("settings"), true);
  if (kept().length === 1) add("A second place, somewhere else, also protects your work from fire and theft.", "Add a place", addPlace, true);
  return all;
}

/* The window */
const root = document.body, main = h("main");
app.begin = async () => {
  addEventListener("keydown", keys);
  addEventListener("resize", () => draw());
  // The page covers the title bar, so it passes the grip on to the window.
  addEventListener("mousedown", e => e.button === 0 && e.target.closest("header, .lights, .brand, .drag") && !e.target.closest("button, input, select") && app.call(e.detail === 2 ? "zoom" : "drag"));
  await load();
};
async function load(s) {
  app.s = s || await app.call("state");
  if (app.s.repos.length) app.call("map").then(m => { app.map = m; if (app.tab === "home" && ready()) draw(); }, () => {});
  if (!ready() && !app.gh) app.call("gh").then(g => { app.gh = g; app.chosen = new Set(g.accounts); draw(); app.call("gh-faces").then(f => { app.faces = f || {}; if (!ready()) draw(); }, () => {}); }, () => {});
  draw();
  // One that macOS has started is shown like any other.
  if (app.s.running && !app.busy) run();
}
const change = (cmd, more) => app.call(cmd, more).then(load, tell);
function go(tab) {
  app.fresh = app.tab !== tab;
  app.tab = tab;
  main.scrollTop = 0;
  if (tab === "back" && !app.days) app.call("days", { place: goodPlace() }).then(d => { app.days = d; if (app.tab === "back") draw(); }, () => {});
  draw();
}
const goodPlace = () => (app.s.places.find(p => p.health && !p.health.error) || app.s.places[0] || {}).id;
const ready = () => app.s.accounts.length && app.s.places.length && app.s.keyNoted && app.s.last;
const TABS = [["home", "Overview", home], ["repos", "Repositories", repos], ["mac", "This Mac", mac], ["back", "Restore", restore], ["settings", "Settings", settings]];

function draw() {
  if (!ready()) return first();
  document.documentElement.classList.remove("begin");
  const s = app.s, [, name, page] = TABS.find(t => t[0] === app.tab), keep = main.scrollTop;
  const was = document.querySelector("nav .on")?.getBoundingClientRect();
  const lists = [...document.querySelectorAll(".list ul, .one")].map(e => e.scrollTop);
  main.className = (app.tab === "repos" ? "split " : "") + (app.fresh ? "fresh" : "");
  const title = h("header", {}, h("h1", {}, name), h("div.grow"),
    app.busy ? [h("span.soft.cut", { id: "now" }), h("button.may", { onclick: () => app.call("stop") }, "Stop")] : h("button.do", { onclick: run }, "Back up now"));
  const nav = h("nav", {}, TABS.map(([id, n]) => h(`button${id === app.tab ? ".on" : ""}`, { onclick: () => go(id) }, icon({ home: "home", repos: "repos", mac: "mac", back: "back", settings: "settings" }[id]), n, id === "repos" ? h("em", {}, String(s.repos.length)) : "")));
  root.replaceChildren(h("div.frame", {},
    h("aside", {}, h("div.lights"), h("div.brand", {}, pic("logo", 28), "TwinGit"), nav,
      h("div.group", {}, h("h3", {}, "Accounts"), s.accounts.map(a => h("button.who", { onclick: () => { app.only = a.login; go("repos"); } }, face(a, 22), h("span.cut.grow", {}, a.login), dot(a.lost ? "off" : a.health?.error)))),
      h("div.group", {}, h("h3", {}, "Saved to"), kept().map(p => h("button.who", { onclick: () => go("settings") }, h("span", { style: "width:22px;display:grid;place-items:center" }, placePic(p, 24)), h("span.cut.grow", {}, placeName(p)), dot(p.health?.error)))),
      h("button.next", { onclick: () => go("settings") }, icon("clock", 20), h("span", {}, h("b", {}, s.daily ? soon(s.next) : "By hand only"), h("span.soft", {}, "Next backup")))),
    h("div.body", {}, title, main)));
  main.replaceChildren(...[page()].flat());
  main.scrollTop = keep;
  document.querySelectorAll(".list ul, .one").forEach((e, i) => { e.scrollTop = app.fresh ? 0 : lists[i] || 0; });
  const on = document.querySelector("nav .on"), to = on.getBoundingClientRect();
  if (app.fresh && was && !calm) on.animate([{ transform: `translateY(${was.y - to.y}px)` }, { transform: "none" }], { duration: 300, easing: "cubic-bezier(.2,.8,.2,1)", pseudoElement: "::before" });
  app.fresh = false;
  follow();
}
const dot = bad => h(`span.dot${bad === "off" ? ".off" : bad ? ".bad" : ""}`);
app.refresh = () => { app.fresh = true; draw(); };

/* A backup, while it runs */
function progress() {
  const b = app.busy, place = app.s.places.find(p => p.id === b.place);
  return {
    text: { asking: `Asking GitHub about ${b.account}`, repo: b.name, mac: "Reading your projects", twin: `Copying ${b.name} to ${b.account}`, saving: `Encrypting into ${place ? placeName(place) : "the vault"}`, proving: `Test restore: ${b.name}` }[b.step] || "Starting",
    small: ["repo", "twin"].includes(b.step) ? `${b.at} of ${b.of} repositories` : { asking: "Looking for changes", mac: ".env files and work not pushed", saving: "Only what is new", proving: "To be sure it can come back" }[b.step] || "",
    part: { asking: 2, repo: 4 + 76 * b.at / (b.of || 1), mac: 82, saving: 86, twin: 88 + 7 * b.at / (b.of || 1), proving: 96 }[b.step] || 1,
  };
}
/** Puts the progress where it is shown, without drawing the page again. */
function follow() {
  if (!app.busy) return;
  const p = progress(), set = (q, f) => document.querySelectorAll(q).forEach(f);
  set("#now", e => { e.textContent = p.text; });
  set(".hub h1", e => { e.textContent = p.text; });
  set(".hub p", e => { e.textContent = p.small; });
  set(".hub circle + circle", e => { e.style.strokeDashoffset = 100 - p.part; });
  set(".track i", e => { e.style.transform = `scaleX(${p.part / 100})`; });
  set(".flow", e => e.classList.toggle("back", app.busy.step === "proving"));
}
app.step = b => {
  const was = app.busy;
  app.busy = b;
  was ? follow() : draw();
};
async function run() {
  if (app.busy) return;
  app.busy = { step: "start" };
  draw();
  let wrong = null, s;
  try {
    s = await app.call("run");
  } catch (e) {
    wrong = e;
    s = await app.call("state");
  }
  app.busy = app.days = null;
  app.log = {};
  app.fresh = true;
  load(s);
  if (wrong && wrong !== "Stopped.") tell(wrong);
}

/* The flow: accounts on the left, the vault, places on the right. While the
   first steps are taken, the empty sides wait for what comes. */
function flow(wide, tall, start) {
  const s = app.s, mid = start ? 108 : 88, side = Math.min(216, wide * .235);
  const put = (n, i) => mid - (n - 1) * 33 + i * 66 - 27;
  const some = (list, n) => list.length > n ? [...list.slice(0, n - 1), list.length - n + 1] : list;
  const line = start ? 0 : 12;
  const node = (left, n, i, e) => {
    e.style.cssText += `top:${put(n, i) + line}px;width:${side}px;${left ? "left" : "right"}:${start ? 0 : 24}px`;
    return e;
  };
  const known = some(s.accounts, 3), to = some(kept(), 3);
  const left = known.length ? known.map((a, i) => node(1, known.length, i, typeof a === "number" ? h("button.node", { onclick: () => go("settings") }, h("b", {}, `${a} more`)) : h("button.node", { onclick: () => { app.only = a.login; go("repos"); } }, face(a, 30), h("span.cut.grow", {}, h("b.cut", {}, a.login), h("small", {}, a.lost ? "Frozen" : start ? "Connected" : many(s.repos.filter(r => r.account === a.login).length, "repository", "repositories"))), dot(a.lost ? "off" : a.health?.error))))
    : [node(1, 1, 0, h("div.node.hollow", {}, hub(28), h("span", {}, "Your GitHub")))];
  const right = to.length ? to.map((p, i) => node(0, to.length, i, typeof p === "number" ? h("button.node", { onclick: () => go("settings") }, h("b", {}, `${p} more`)) : h("button.node", { onclick: () => go("settings") }, placePic(p, 34), h("span.cut.grow", {}, h("b.cut", {}, placeName(p)), h("small.cut", {}, p.health?.good ? ago(p.health.good).replace(/^./, c => c.toUpperCase()) : "Ready")), dot(p.health?.error))))
    : [node(0, 1, 0, h("div.node.hollow", {}, pic("disk", 34), h("span", {}, "Your disk or Drive")))];
  const edge = side + (start ? 0 : 24), half = wide / 2, x = 78, gap = (half - x - edge) / 2;
  const beams = (n, on, isLeft) => Array.from({ length: n }, (_, i) => {
    const y = put(n, i) + 27 + line, to = mid + line;
    const d = isLeft ? `M${edge} ${y}C${edge + gap} ${y} ${half - x - gap} ${to} ${half - x} ${to}` : `M${half + x} ${to}C${half + x + gap} ${to} ${wide - edge - gap} ${y} ${wide - edge} ${y}`;
    return `<path class="beam" d="${d}"/>` + (on ? `<path class="ray" pathLength="100" style="animation-delay:-${(i * 1.7 + (isLeft ? 0 : 2.5)).toFixed(1)}s" d="${d}"/>` : "");
  }).join("");
  const bad = !start && needs().some(n => !n.mild);
  return h(`div.flow${start ? "" : ".card"}${app.busy ? ".busy" : ""}`, { style: `height:${tall}px` },
    drawn(`0 0 ${wide} ${tall}`, beams(left.length, s.accounts.length, true) + beams(right.length, kept().length, false), wide, tall), left, right,
    h(`div.hub${bad ? ".warn" : ""}`, { style: `top:${mid + line - 74}px` }, h("div.round", {}, drawn("0 0 148 148", `<circle cx="74" cy="74" r="70"/><circle cx="74" cy="74" r="70" pathLength="100" style="stroke-dashoffset:${start ? 100 - 25 * steps().filter(Boolean).length : 0}"/>`, 148), pic("vault", 104)),
      start ? "" : [h("h1.cut", {}, bad ? "Something needs you" : "Everything is safe"), h("p.cut", {}, `Last backup ${ago(s.last)}`)]));
}

/* Overview */
function home() {
  const s = app.s, all = needs(), wide = Math.min(1180, main.clientWidth - 48);
  return h("div.page", {}, flow(wide, 258),
    all.length ? h("div.card", {}, all.map(n => h(`div.need${n.mild ? ".mild" : ""}`, {}, icon(n.mild ? "tip" : "warn", 20), h("p.grow", {}, n.text), h("button.may", { onclick: n.act }, n.button)))) : "",
    map(wide), h("div.two", {}, busiest(), rescued()));
}

/** All commits of a day, over all repositories: { "2026-12-28": [n, [[repo, n], …]] }. */
function commits() {
  if (app.sum?.of === app.map && app.sum.whose === app.whose) return app.sum.days;
  const days = {}, names = new Map(app.s.repos.map(r => [String(r.id), r]));
  for (const [id, list] of Object.entries(app.map || {})) {
    const r = names.get(id);
    if (!r) continue;
    for (const [d, n] of Object.entries(list)) if (n[app.whose]) {
      const x = days[d] ||= [0, []];
      x[0] += n[app.whose];
      x[1].push([r, n[app.whose]]);
    }
  }
  app.sum = { of: app.map, whose: app.whose, days };
  return days;
}
const iso = d => d.toISOString().slice(0, 10);
function map(wide) {
  const days = commits(), now = +app.s.today.slice(0, 4);
  const years = [...new Set([now, ...Object.keys(days).map(d => +d.slice(0, 4))])].filter(y => y > 1990 && y <= now).sort((a, b) => b - a);
  const year = years.includes(app.year) ? app.year : now;
  const start = new Date(Date.UTC(year, 0, 1)), first = start.getUTCDay(), room = wide - 40 - 74 - 18 - 32, step = Math.min(16.5, room / 53.2), size = step - 3;
  const here = Object.entries(days).filter(([d]) => d.startsWith(year + "-")), total = here.reduce((n, [, x]) => n + x[0], 0);
  // Four greens, each for a quarter of the days with work, as GitHub does it.
  const sorted = here.map(([, x]) => x[0]).sort((a, b) => a - b), at = q => sorted[Math.floor(sorted.length * q)] || 1;
  const level = n => !n ? 0 : 1 + (n >= at(.25) && n > 1) + (n >= at(.55) && n > 2) + (n >= at(.82) && n > 3);
  const weeks = [], names = [];
  let month = -1;
  for (const d = new Date(start); d.getUTCFullYear() === year; d.setUTCDate(d.getUTCDate() + 1)) {
    const n = Math.round((d - start) / 864e5) + first, w = Math.floor(n / 7), id = iso(d);
    if (d.getUTCMonth() !== month) {
      month = d.getUTCMonth();
      names.push(`<text x="${32 + (w + (n % 7 ? 1 : 0)) * step}" y="11">${d.toLocaleDateString("en-GB", { month: "short", timeZone: "UTC" })}</text>`);
    }
    if (id <= app.s.today) (weeks[w] ||= []).push(`<rect class="l${level(days[id]?.[0])}" data-d="${id}" x="${32 + w * step}" y="${20 + n % 7 * step}" width="${size}" height="${size}"/>`);
  }
  const marks = [1, 3, 5].map(i => `<text x="0" y="${20 + i * step + size - 2}">${DAYS[i - 1].slice(0, 3)}</text>`).join("");
  const grid = drawn(`0 0 ${32 + 53.2 * step} ${20 + 7 * step}`, names.join("") + marks + weeks.map((w, i) => `<g style="--i:${i}">${w.join("")}</g>`).join(""), 32 + 53.2 * step, 20 + 7 * step);
  grid.addEventListener("mousemove", e => {
    const d = e.target.dataset?.d;
    if (!d) return tip();
    const [n, list] = days[d] || [0, []];
    tip(e, `${n ? many(n, "commit") : "No commits"} on ${new Date(d).toLocaleDateString("en-GB", { weekday: "short", day: "numeric", month: "long", timeZone: "UTC" })}`,
      list.sort((a, b) => b[1] - a[1]).slice(0, 3).map(([r, k]) => `${r.name}: ${k}`).concat(list.length > 3 ? `and ${list.length - 3} more` : []));
  });
  grid.addEventListener("mouseleave", () => tip());
  const pick = (on, name) => h(`button${app.whose === on ? ".on" : ""}`, { onclick: () => { app.whose = on; app.fresh = true; draw(); } }, name);
  return h("section.card.pad", {},
    h("div.head", {}, h("h2.grow", {}, !app.map ? "Reading your commits" : `${many(total, "commit")} in ${year}`), h("div.pick", {}, pick(0, "Mine"), pick(1, "Everyone"))),
    h("div.map", {}, h("div", {}, grid, h("div.legend", {}, h("span.grow", {}, app.s.accounts.length > 1 ? "All accounts together, from your own copies" : "From your own copies"), "Less", [0, 1, 2, 3, 4].map(i => h("i", { style: `background:var(--c${i})` })), "More")),
      h("div.years", {}, years.map(y => h(`button${y === year ? ".on" : ""}`, { onclick: () => { app.year = y; app.fresh = true; draw(); } }, String(y))))));
}
let bubble = null;
function tip(e, title, lines) {
  bubble?.remove();
  bubble = null;
  if (!e) return;
  bubble = h("div.tip", {}, title, lines.map(l => h("small", {}, l)));
  root.append(bubble);
  const b = bubble.getBoundingClientRect();
  bubble.style.left = Math.min(innerWidth - b.width - 8, Math.max(8, e.clientX - b.width / 2)) + "px";
  bubble.style.top = e.clientY - b.height - 14 + "px";
}
function busiest() {
  const year = String(app.year || app.s.today.slice(0, 4)), sum = new Map();
  for (const [d, [, list]] of Object.entries(commits())) if (d.startsWith(year)) for (const [r, n] of list) sum.set(r, (sum.get(r) || 0) + n);
  const top = [...sum].sort((a, b) => b[1] - a[1]).slice(0, 5);
  return h("section.card.pad", {}, h("div.head", {}, h("h2", {}, `Most active in ${year}`)),
    top.length ? h("ul.bars", {}, top.map(([r, n]) => h("li", {}, h("button.cut", { onclick: () => show(r) }, r.name), h("i", { style: `width:${Math.max(3, 100 * n / top[0][1])}%;background:${colour(r)}` }), h("span", {}, n.toLocaleString())))) : h("div.none", {}, "No commits in this year."));
}
function rescued() {
  const list = [...app.s.rescues].reverse().slice(0, 5), of = x => app.s.repos.find(r => r.id === x.repo);
  return h("section.card.pad", {}, h("div.head", {}, h("h2", {}, "Lost on GitHub, saved here")),
    list.length ? h("ul.saved", {}, list.map(x => h("li", {}, h("span.disc", {}, icon("shield", 17)), h("span.cut.grow", {}, h("b", { style: "font-weight:600" }, branch(x.what)), h("span.soft", {}, ` in ${x.name.split("/").pop()}`)), h("span.soft", {}, ago(x.time)), of(x) ? h("button.word", { onclick: () => show(of(x)) }, "Open") : "")))
      : h("div.none", {}, pic("buoy", 64), "Nothing was lost so far.", h("span", {}, "Deleted branches and overwritten commits will be kept here.")));
}

/* Repositories, like in a git client */
function show(r) {
  app.open = r.id;
  app.only = "all";
  app.find = "";
  go("repos");
}
function shown() {
  const f = app.find.toLowerCase(), o = app.only;
  return app.s.repos.filter(r => `${r.owner}/${r.name}`.toLowerCase().includes(f) && (o === "all" || (o === "gone" ? r.gone : o === "bad" ? r.error && active(r) : r.account === o)))
    .map(r => [r, Object.keys(r.days || {}).filter(d => r.days[d] !== "same").sort().pop() || ""])
    .sort((a, b) => active(b[0]) - active(a[0]) || b[1].localeCompare(a[1]) || a[0].name.localeCompare(b[0].name)).map(x => x[0]);
}
function repos() {
  const s = app.s, list = shown(), r = s.repos.find(r => r.id === app.open) || list[0];
  const find = h("input.field", { placeholder: "Find a repository", spellcheck: "false", oninput: e => {
    app.find = e.target.value;
    const p = e.target.selectionStart;
    draw();
    const i = main.querySelector(".field");
    i.focus();
    i.setSelectionRange(p, p);
  } });
  find.value = app.find;
  const only = h("select", { onchange: e => { app.only = e.target.value; app.open = 0; draw(); } },
    [["all", "All accounts"], ...s.accounts.map(a => [a.login, a.login]), ["gone", "Gone from GitHub"], ["bad", "Not copied"]].map(([v, n]) => h("option", { value: v, selected: v === app.only }, n)));
  return h("div.panes", {},
    h("div.list", {}, h("div.top", {}, find, only), h("ul", {}, list.map(x => h("li", {}, h(`button.rep${r && x.id === r.id ? ".on" : ""}`, { onclick: () => { app.open = x.id; draw(); } }, tile(x, 34),
      h("span.cut", {}, h("b.cut", {}, x.name), h("br"), h("small", {}, x.owner)), h("span.time", {}, x.gone ? "kept" : !active(x) ? "off" : x.error ? h("span.bad", {}, "failed") : lately(x))))),
    list.length ? "" : h("li.none", {}, "Nothing here."))),
    r ? one(r) : h("div"));
}
const lately = r => {
  const d = Object.keys(r.days || {}).filter(d => r.days[d] !== "same").sort().pop();
  if (!d) return "";
  const n = Math.round((new Date(app.s.today) - new Date(d)) / 864e5);
  return n < 1 ? "today" : n < 60 ? `${n} d` : `${Math.round(n / 30)} mo`;
};
function one(r) {
  const s = app.s, a = s.accounts.find(a => a.login === r.account), off = a && a.skip.includes(r.id), saved = s.rescues.filter(x => x.repo === r.id).reverse();
  if (!app.log[r.id]) {
    app.log[r.id] = "wait";
    app.call("commits", { repo: r.id }).then(l => l, () => ({ commits: [], branches: [] })).then(l => { app.log[r.id] = l; if (app.tab === "repos") draw(); });
  }
  const log = app.log[r.id], days = Array.from({ length: 60 }, (_, i) => iso(new Date(new Date(s.today) - (59 - i) * 864e5)));
  const words = { news: "new work saved", same: "no change", rescued: "something lost on GitHub was kept", missed: "could not be copied" };
  const strip = h("div.row", {}, days.map((d, i) => h(`i${r.days?.[d] ? "." + r.days[d] : ""}`, { style: `--i:${i}`, onmousemove: e => tip(e, new Date(d).toLocaleDateString("en-GB", { day: "numeric", month: "long", timeZone: "UTC" }), [words[r.days?.[d]] || "no backup"]), onmouseleave: () => tip() })));
  return h("div.one", {},
    h("div.title", {}, tile(r, 46), h("div.grow.cut", {}, h("h1.cut", {}, r.name), h("p.soft.cut", {}, r.about || r.owner)),
      !r.gone && a && !a.lost ? h("button.may", { onclick: () => change("skip", { login: a.login, repo: r.id, on: off }) }, off ? "Back it up again" : "Leave it out") : "",
      h("button.do", { onclick: () => back(r.path, true) }, "Restore")),
    h("div.tags", {},
      r.gone ? h("span.tag.save", {}, `Gone from GitHub since ${ago(r.gone)}. This copy stays.`) : off ? h("span.tag", {}, "Not backed up any more") : r.error ? h("span.tag.warn", {}, r.error) : r.good ? h("span.tag.good", {}, icon("check", 13), `Copied ${ago(r.good)}`) : h("span.tag", {}, "Not copied yet"),
      r.proved ? h("span.tag.good", {}, icon("shield", 13), `Test restore ${ago(r.proved)}`) : "",
      r.lang ? h("span.tag", {}, h("i", { style: `background:${colour(r)}` }), r.lang) : "", h("span.tag", {}, r.private ? "Private" : "Public"), r.archived ? h("span.tag", {}, "Archived") : "",
      h("span.tag", {}, r.size > 1e6 ? `${(r.size / 1e6).toFixed(1)} GB` : r.size > 1e3 ? `${Math.round(r.size / 1e3)} MB` : `${r.size} KB`), log.branches ? h("span.tag", {}, many(log.branches.length, "branch", "branches")) : ""),
    h("section.card.days", {}, h("h2", {}, "Backups of the last 60 days"), strip),
    saved.length ? h("section.card.pad", { style: "margin-bottom:18px" }, h("h2", {}, "Lost on GitHub, saved here"), h("ul.saved", {}, saved.slice(0, 6).map(x => h("li", {}, h("span.disc", {}, icon("shield", 17)), h("b.grow.cut", { style: "font-weight:600" }, branch(x.what)), h("span.soft", {}, ago(x.time)))))) : "",
    log === "wait" ? "" : log.commits.length ? h("ul.card.log", {}, graph(log.commits)) : h("div.card.none", {}, "No commits yet."));
}
const LANES = ["#3b82f6", "#22b45e", "#b15cf6", "#f59e0b", "#ef4f6b", "#06a5b8"];
/** The lines beside the commits: which one came from which. */
function graph(list) {
  const X = i => 16 + i * 13, H = 44, M = H / 2;
  let lanes = [], most = 1;
  const rows = list.map(c => {
    let at = lanes.indexOf(c.id);
    if (at < 0) at = lanes.indexOf(null) < 0 ? lanes.length : lanes.indexOf(null);
    const before = lanes.slice(), after = lanes.map(l => l === c.id ? null : l);
    while (after.length <= at) after.push(null);
    const to = c.from.map((p, i) => {
      let l = after.indexOf(p);
      if (l < 0) {
        l = i === 0 ? at : after.indexOf(null) < 0 ? after.length : after.indexOf(null);
        after[l] = p;
      }
      return l;
    });
    let svg = "";
    const curve = (x1, y1, x2, y2, i) => { svg += `<path d="M${X(x1)} ${y1}C${X(x1)} ${(y1 + y2) / 2} ${X(x2)} ${(y1 + y2) / 2} ${X(x2)} ${y2}" fill="none" stroke="${LANES[i % LANES.length]}" stroke-width="2"/>`; };
    before.forEach((l, i) => { if (l) l === c.id ? curve(i, 0, at, M, i) : curve(i, 0, i, H, i); });
    to.forEach(l => curve(at, M, l, H, l));
    while (after.length && after[after.length - 1] === null) after.pop();
    lanes = after;
    most = Math.max(most, before.length, after.length, at + 1);
    svg += `<circle cx="${X(at)}" cy="${M}" r="5" fill="${LANES[at % LANES.length]}" stroke="var(--card)" stroke-width="2"/>`;
    return [svg, h("div.cut", {}, h("p", {}, c.at.slice(0, 3).map(b => h("span.tag", {}, b.replace(/^tag: /, ""))), h("span.cut", {}, c.text)), h("small", {}, `${c.who}, ${ago(c.time)}`)), h("span.mono", {}, c.id)];
  });
  // All texts begin at one line, however many branches run beside them.
  const w = X(Math.min(most, 9)) + 4;
  return rows.map(([svg, ...text]) => h("li", {}, drawn(`0 0 ${w} ${H}`, svg, w, H), text));
}

/* This Mac */
function mac() {
  const s = app.s, n = s.found || {};
  return h("div.page", {},
    h("section.card.hero", {}, h("div", {}, h("h1", {}, "What GitHub never had"), h("p", {}, "Your .env files, changes you have not committed, and branches and stashes you never pushed. TwinGit reads them with every backup and saves them encrypted."),
      s.folders.length ? h("div.numbers", {}, h("span", {}, h("b", {}, String(n.secrets || 0)), "secret files"), h("span", {}, h("b", {}, String(n.unpushed || 0)), "projects with unpushed work")) : "",
      h("button.do", { onclick: () => change("project-folder") }, "Add a project folder")), pic("laptop", 180)),
    s.folders.length ? h("section.card.pad", {}, h("div.head", {}, h("h2", {}, "Folders it looks through")), s.folders.map(f => h("div.line", {}, h("span.mono.cut.grow", {}, f), h("button.quiet", { onclick: () => change("forget-folder", { path: f }) }, "Remove")))) : "");
}

/* Restore */
async function back(part, work) {
  try {
    if (await app.call("restore", { place: goodPlace(), part, work, day: app.tab === "back" ? app.back.day : "" })) tell("The folder is open in Finder.", "It is back", "repo");
  } catch (e) {
    tell(e);
  }
}
function restore() {
  const s = app.s, link = (name, url) => h("button.may", { onclick: () => app.call("open", { url }) }, name);
  const days = (app.days || []).filter(d => d.label === "github").sort((a, b) => b.time - a.time);
  const step = (n, title, text, ...acts) => h("li", {}, h("em", {}, String(n)), h("div", {}, h("h2", {}, title), h("small", {}, text)), h("div.sides", {}, acts));
  return h("div.page", {},
    h("section.card.hero", {}, h("div", {}, h("h1", {}, "Bring your work back"), h("p", {}, "Choose what and from which day. It goes into a new folder, and nothing on your Mac is changed."),
      h("div.say-when", {},
        h("select", { onchange: e => { app.back.repo = e.target.value; } }, h("option", { value: "" }, "All repositories"), s.repos.map(r => h("option", { value: r.path, selected: r.path === app.back.repo }, `${r.owner}/${r.name}`))), "from",
        h("select", { onchange: e => { app.back.day = e.target.value; } }, h("option", { value: "" }, "the newest backup"), days.slice(1).map(d => h("option", { value: d.id, selected: d.id === app.back.day }, new Date(d.time * 1000).toLocaleDateString("en-GB", { day: "numeric", month: "long", year: "numeric" }) + ", " + hour(new Date(d.time * 1000)))))),
      h("button.do", { style: "margin-top:4px", onclick: () => back(app.back.repo, !!app.back.repo) }, "Restore")), pic("vault", 176)),
    h("section.card.pad", {}, h("div.head", {}, pic("buoy", 40), h("h2.grow", {}, "If GitHub closes an account")),
      h("ul.guide", {},
        step(1, "Freeze it here", "TwinGit stops asking GitHub about it. Its copies stay as they are.", s.accounts.map(a => h("span.sub", {}, a.login, flip(a.lost, a.login, () => change("account", { login: a.login, what: "lost", on: !a.lost }))))),
        step(2, "Restore everything", "Use the card above. You get all history, issues and releases.", ""),
        step(3, "Ask GitHub to look again", "It can be a mistake. One calm request with the facts is better than several.", link("Appeal page", "https://support.github.com/contact/reinstatement"), link("The rules", "https://docs.github.com/en/site-policy/acceptable-use-policies/github-appeal-and-reinstatement")),
        step(4, "Move somewhere else", "In a restored code.git folder, this sends everything to GitLab, Codeberg or your own server.", h("code", {}, "git push --mirror <new address>")))));
}

/* Settings */
const flip = (on, name, act) => h(`button.switch${on ? ".on" : ""}`, { role: "switch", "aria-checked": String(on), "aria-label": name, onclick: act });
const state = x => x && x.error ? h("small.bad", {}, x.error) : h("small", {}, x && x.good ? `Good, ${ago(x.good)}` : "Not used yet");
function settings() {
  const s = app.s;
  return h("div.page", {}, h("div.two", {},
    h("section.card.pad", {}, h("div.head", {}, hub(20), h("h2.grow", {}, "GitHub accounts"), h("button.may", { onclick: signIn }, icon("add", 15), "Add")),
      s.accounts.map(a => h("div.line", { style: "align-items:flex-start" }, face(a, 34), h("div.grow", {}, h("b", { style: "font-weight:600" }, a.login), a.lost ? h("small", {}, "Frozen. Its copies stay.") : state(a.health),
        a.lost ? "" : h("div", { style: "display:grid;gap:8px;margin-top:10px" },
          h("div.sub", {}, flip(a.invited, "Shared repositories", () => change("account", { login: a.login, what: "invited", on: !a.invited })), "Repositories others share with me"),
          h("div.sub", {}, flip(a.forks, "Forks", () => change("account", { login: a.login, what: "forks", on: !a.forks })), "Forks"))),
        h("button.quiet", { onclick: () => sure(`Stop backing up ${a.login}?`, "Its copies stay where they are.", "Stop", () => change("forget-account", { login: a.login })) }, "Remove"))),
      s.accounts.filter(a => !a.lost).length > 1 ? h("p.sub", { style: "display:block;padding-top:12px;border-top:1px solid var(--line)" }, "GitHub allows one free account per person. Several free ones can lead to a ban. ", h("button.word", { onclick: () => app.call("open", { url: "https://docs.github.com/en/site-policy/github-terms/github-terms-of-service" }) }, "Read the rule")) : ""),
    h("div", { style: "display:grid;grid-template-columns:minmax(0,1fr);gap:16px;align-content:start;min-width:0" },
      h("section.card.pad", {}, h("div.head", {}, h("h2.grow", {}, "Where it is saved"), h("button.may", { onclick: addPlace }, icon("add", 15), "Add")),
        s.places.map(p => h("div.line", {}, h("span", { style: "width:38px;display:grid;place-items:center" }, placePic(p, 42)), h("div.grow.cut", {}, h("b", { style: "font-weight:600" }, placeName(p)), h("small.cut", {}, placeWhere(p)), state(p.health)),
          h("button.quiet", { onclick: () => sure(`Stop using ${placeName(p)}?`, "The backup that is there stays, and your key still opens it.", "Stop", () => change("forget-place", { place: p.id })) }, "Remove"))),
        s.twin ? h("div.line", {}, h("span", { style: "width:38px;display:grid;place-items:center" }, hub(32)), h("div.grow.cut", {}, h("b", { style: "font-weight:600" }, "Another GitHub"), h("small.cut", {}, `${s.twin.login}, private copies of your code`), state(s.twin.health)),
          h("button.quiet", { onclick: () => sure(`Stop copying to ${s.twin.login}?`, "The copies that are there stay.", "Stop", () => change("forget-twin")) }, "Remove")) : ""),
      h("section.card.pad", {}, h("div.head", { style: "margin:0" }, pic("clock", 40), h("h2", {}, "When it runs")), times()),
      h("section.card.pad", {}, h("div.line", { style: "padding-top:0" }, pic("key", 44), h("div.grow", {}, h("h2", {}, "Recovery key"), h("small", {}, "Opens your backup on any Mac, even without TwinGit.")), h("button.may", { onclick: showKey }, "Show")),
        h("div.line", { style: "padding-bottom:0" }, h("span", { style: "width:44px;display:grid;place-items:center" }, pic("disk", 40)), h("div.grow.cut", {}, h("h2", {}, "Working copies"), h("small.cut", { title: s.shelf }, s.shelf)), h("button.may", { onclick: moveShelf }, "Move"))))));
}
/** Hourly, daily, weekly, monthly or by hand, and at what time. */
function times() {
  const s = app.s, w = s.when, on = s.daily;
  const set = async more => {
    try {
      if (!on) await app.call("daily", { on: true });
      load(await app.call("when", { when: { ...w, ...more } }));
    } catch (e) {
      tell(e);
    }
  };
  const pick = (value, all, act) => h("select", { onchange: e => act(+e.target.value) }, all.map(([v, name]) => h("option", { value: v, selected: v === value }, name)));
  const two = n => String(n).padStart(2, "0");
  const time = h("input", { type: "time", value: `${two(w.hour)}:${two(w.minute)}`, onchange: () => {
    const [a, b] = time.value.split(":").map(Number);
    if (time.value) set({ hour: a, minute: b });
  } });
  const line = {
    hour: () => ["At", pick(w.minute, [...new Set([0, 10, 15, 20, 30, 40, 45, 50, w.minute])].sort((a, b) => a - b).map(m => [m, `:${two(m)}`]), v => set({ minute: v })), "of every hour"],
    day: () => ["Every day at", time],
    week: () => ["Every", pick(w.weekday, DAYS.map((d, i) => [i + 1, d]), v => set({ weekday: v })), "at", time],
    month: () => ["On the", pick(w.day, Array.from({ length: 31 }, (_, i) => [i + 1, nth(i + 1)]), v => set({ day: v })), "at", time],
  };
  return h("div", {}, h("div.pick", { role: "radiogroup", style: "margin-top:12px" }, [["hour", "Hourly"], ["day", "Daily"], ["week", "Weekly"], ["month", "Monthly"]].map(([id, name]) => h(`button${on && w.every === id ? ".on" : ""}`, { role: "radio", "aria-checked": String(on && w.every === id), onclick: () => set({ every: id }) }, name)),
    h(`button${on ? "" : ".on"}`, { role: "radio", "aria-checked": String(!on), onclick: () => on && change("daily", { on: false }) }, "By hand")),
  on ? h("div.say-when", {}, line[w.every]()) : "",
  h("p.sub", { style: on ? "" : "margin-top:12px" }, on ? "If your Mac is asleep then, it runs when it wakes." : "Only when you press Back up now."));
}

/* The first start: four steps on the left, the story of the app on the right. */
const steps = () => [!!app.s.accounts.length && !app.adding, !!app.s.places.length && !app.placing, app.s.keyNoted, !!app.s.last];
const grey = (name, size, cls) => h(`img${cls ? "." + cls : ""}`, { src: ART[name + "Grey"], width: size, height: size, alt: "", draggable: "false" });
function first() {
  const s = app.s, on = steps(), at = on.indexOf(false), was = app.at;
  app.at = at;
  document.documentElement.classList.add("begin");
  const names = [["Sign in to GitHub", s.accounts.map(a => a.login).join(", ")], ["Choose where the copy goes", [...s.places.map(placeName), ...(s.twin ? [`GitHub (${s.twin.login})`] : [])].join(", ")], ["Put your key on your phone", "Your key is safe"], ["Make the first copy", "First copy made"]];
  const open = () => [stepAccounts, stepPlace, stepKey, stepRun][at]().slice(app.busy ? 0 : 1);
  root.replaceChildren(h(`div.first${was === undefined ? ".fresh" : ""}`, {}, h("div.drag"),
    h("div.start", {}, h("div.brand", {}, pic("logo", 26), "TwinGit"), h("h1", {}, "If GitHub closes your account tonight, you lose nothing."),
      h("div.steps", {}, names.map(([title, done], i) => h(`section.step${on[i] ? ".done" : i > at ? ".later" : ""}${i === at && was !== at ? ".new" : ""}`, {},
        on[i] ? icon("check", 18) : h("em", {}, String(i + 1)), h("div.inner", {}, h("h2.cut", {}, on[i] ? done : title), i === at ? open() : "")))),
      h("p.note", {}, "Encrypted on this Mac. Nothing goes through a server of ours.")),
    stage()));
  follow();
}
/** The story of the app, played over and over beside the first steps. */
const ACTS = [
  ["work", 5200, "Your work comes over, piece by piece."],
  ["cut", 4200, "A branch is deleted on GitHub. Here it stays."],
  ["shut", 3800, "GitHub closes the account."],
  ["home", 5200, "You bring everything back."],
];
function stage() {
  if (!app.stage) {
    const line = h("p.line-say");
    const e = app.stage = h("div.stage", { "aria-hidden": "true" },
      h("div.cloud", {}, h("span.mark", {}, hub(74)), h("i.strike")),
      h("div.road", {}, [0, 1, 2, 3].map(i => grey("repo", 62, "q" + i)), grey("repo", 62, "saved")),
      h("div.floor", {}, h("div.glow"), grey("vault", 236), grey("laptop", 190)), line);
    let i = -1;
    const next = () => {
      // Out of sight it rests.
      if (!e.isConnected && i >= 0) return app.stage = null;
      if (!document.hidden) {
        i = (i + 1) % ACTS.length;
        e.dataset.act = ACTS[i][0];
        line.textContent = ACTS[i][2];
        if (!calm) line.animate([{ opacity: 0, translate: "0 8px" }, { opacity: 1, translate: "0 0" }], { duration: 420, easing: "ease-out" });
      }
      if (!calm) setTimeout(next, ACTS[Math.max(i, 0)][1]);
    };
    next();
  }
  return app.stage;
}

function stepAccounts() {
  const g = app.gh, on = app.chosen;
  const other = [h("button.word", { onclick: signIn }, g?.accounts.length ? "Another account" : "Sign in"), h("button.word", { onclick: token }, "Use a token")];
  if (!g) return [h("h2", {}, "Connect GitHub"), h("p", {}, "Looking for accounts on this Mac.")];
  if (!g.accounts.length) return [h("h2", {}, "Connect GitHub"), h("p", {}, "GitHub shows a page where you type a short code. TwinGit only reads from it and never changes anything there."),
    h("div.foot", {}, h("button.do.large", { onclick: signIn }, hub(18), "Sign in with GitHub"), other[1])];
  const names = [...on];
  return [h("h2", {}, "Which accounts?"), h("p", {}, "Found on this Mac. TwinGit only reads, it never changes anything."),
    h("div.people", {}, g.accounts.map(l => h(`button.person${on.has(l) ? ".on" : ""}`, { role: "checkbox", "aria-checked": String(on.has(l)), title: l, onclick: () => { on.has(l) ? on.delete(l) : on.add(l); draw(); } }, h("span.photo", {}, face({ login: l, face: app.faces?.[l] }, 60), h("span.tick", {}, icon("check", 13))), h("span.cut", {}, l)))),
    h("div.foot", {}, h("button.do.large", { disabled: !names.length, onclick: async e => {
      e.target.textContent = "Connecting";
      try {
        load(await app.call("gh-use", { logins: names }));
      } catch (x) {
        draw();
        tell(x);
      }
    } }, names.length ? "Continue" : "Choose one"), other)];
}
/** All that may hold a copy. At the start more than one can be chosen. */
function placeChoices() {
  const s = app.s, drive = s.places.find(p => p.kind === "drive"), disk = s.places.find(p => p.kind !== "drive"), t = s.twin;
  const one = (on, art, name, text, act) => h(`button.choice${on ? ".on" : ""}`, { onclick: act }, h("span.art", {}, art), h("span.cut", {}, h("b.cut", {}, name), h("small", {}, text)), on ? h("span.tick", {}, icon("check", 13)) : "");
  return h("div.choices", {},
    one(disk, pic("disk", 50), disk ? placeName(disk) : "A disk or folder", disk ? "The full backup, encrypted." : "An external disk is best.", addFolder),
    one(drive, gdrive(38), "Google Drive", drive ? "The full backup, encrypted." : s.google ? "TwinGit sees only its own files." : "Not in this build yet", s.google ? addDrive : () => tell("This build has no Google sign-in yet. Until then, a disk or folder works.", "Google Drive is not ready", null)),
    one(t, hub(38), t ? t.login : "Another GitHub", t ? "Private copies of your code." : "Private copies of your code.", addTwin));
}
/** Another account of theirs: the only one that TwinGit writes to. */
async function addTwin() {
  const g = await app.call("gh").catch(() => ({ accounts: [] })), have = app.s.accounts.map(a => a.login.toLowerCase());
  const free = g.accounts.filter(l => l !== app.s.twin?.login && !(have.length === 1 && have[0] === l.toLowerCase()));
  const use = l => app.call("twin", { login: l }).then(twinned, tell);
  box(hub(38), h("h2", {}, "A second copy on GitHub"),
    h("p", {}, "Every repository you own also goes into another account of yours, as a private copy with all branches and tags. This is the only account TwinGit writes to."),
    h("p", { style: "margin-top:8px" }, "It is not encrypted there, and issues stay in the full backup. GitHub allows one free account per person and may close both together, so keep a disk or Drive as well."),
    free.length ? h("div.choices", {}, free.map(l => h("button.choice", { onclick: () => use(l) }, face({ login: l, face: app.faces?.[l] }, 32), h("b", {}, l)))) : "",
    buttons(h("button.word", { onclick: twinPage }, free.length ? "Another account" : "Sign in on GitHub"), h("div.grow"), no()));
}
function twinned(r) {
  if (r?.needsRights) return box(hub(38), h("h2", {}, `Let TwinGit write to ${r.needsRights}`), h("p", {}, "The sign-in on this Mac may not save every file. GitHub asks you once more. In your browser, be signed in to that account first."), buttons(h("div.grow"), no(), h("button.do", { onclick: twinPage }, "Go on")));
  close();
  load(r);
}
function twinPage() {
  box(hub(38), h("h2", {}, "Sign in to the second account"), h("p", {}, "Asking GitHub for a code."), buttons(h("div.grow"), no()));
  const mine = app.box;
  app.codeFor = "twin";
  app.call("twin-signin").then(r => app.box === mine ? twinned(r) : load(), e => app.box === mine && tell(e));
}
function stepPlace() {
  // Stays open until Continue, so that a second one can be chosen.
  app.placing = true;
  const s = app.s, full = s.places.length;
  return [h("h2", {}, ""), h("p", {}, "Choose one, or several. Each gets its own copy."), placeChoices(),
    h("div.foot", {}, h("button.do.large", { disabled: !full, onclick: () => { app.placing = false; draw(); } }, "Continue"),
      s.twin && !full ? h("span.soft", {}, "Also choose a disk or Drive. Only they keep everything.") : s.accounts.length ? h("button.word", { onclick: signIn }, "Add another GitHub account") : "")];
}
const stepKey = () => [h("h2", {}, ""), phoneParts(), h("div.foot", {}, h("span.soft", {}, "No authenticator?"), h("button.word", { onclick: keyFile }, "Download a file"), h("button.word", { onclick: showKey }, "Show the key"))];
/** The picture to scan, and the digits that prove it arrived. */
function phoneParts() {
  const pic = h("div.qr"), say = h("p.say");
  app.call("key-picture").then(q => pic.append(drawn(`-3 -3 ${q.size + 6} ${q.size + 6}`, `<path fill="#000" shape-rendering="crispEdges" d="${q.path}"/>`, 138)), e => { say.textContent = e; });
  const field = h("input.field.digits", { placeholder: "000 000", inputmode: "numeric", maxlength: 7, spellcheck: "false", autocomplete: "off", "aria-label": "The six digits from the phone", oninput: async () => {
    const digits = field.value.replace(/\D/g, "");
    say.textContent = "";
    if (digits.length !== 6) return;
    try {
      const s = await app.call("key-digits", { digits });
      if (app.box) close();
      load(s);
    } catch (e) {
      say.textContent = e;
      field.select();
    }
  } });
  return h("div.phone", {}, pic, h("div", {}, h("p", {}, "Scan this with Google Authenticator on your phone, then type the six digits it shows."), field, say, h("p.hint", {}, "If this Mac is lost, your phone opens the backup.")));
}
const keyFile = () => app.call("key-file").then(s => { if (app.box) close(); load(s); }, e => tell(String(e), "Not saved here", null));
const keyPhone = () => box(null, h("h2", { style: "margin:0 0 14px" }, "Your key on your phone"), phoneParts(), buttons(h("div.grow"), no("Close")));
function keyParts(k) {
  const w = (k || "").split("-");
  const copy = e => { navigator.clipboard.writeText(k); e.target.textContent = "Copied"; };
  return [h("div.key", {}, w.slice(0, 4).join("-"), h("br"), w.slice(4).join("-")), h("div.foot", {}, h("button.do", { onclick: keyPhone }, "To my phone"), h("button.may", { onclick: keyFile }, "Download"), h("button.may", { onclick: copy }, "Copy"), h("div.grow"),
    app.s.keyNoted ? h("button.word", { onclick: close }, "Close") : h("button.word", { onclick: check }, "I have noted it"))];
}
const check = () => ask("One check", "Type the last four letters of the key, from where you saved it.", "XXXX", "Done", async t => { const s = await app.call("key-noted", { last: t }); close(); load(s); });
const gb = n => `${(n / 1e9).toFixed(1)} GB`;
function stepRun() {
  if (app.busy) return [h("h2.cut", { id: "now" }), h("p", {}, "The first copy takes longest. Later only changes are fetched."), h("div.track", {}, h("i")), h("div.foot", {}, h("button.may", { onclick: () => app.call("stop") }, "Stop"))];
  // Looked at before the start: half a copy because of a full disk helps nobody.
  if (app.room === undefined) {
    app.room = null;
    app.call("need").then(r => { app.room = r; draw(); }, () => {});
  }
  const r = app.room, tight = r && r.need > r.free;
  return [h("h2", {}, ""), h("p", {}, "It starts by itself, does its work and closes."), times(),
    r ? h(`p.room${tight ? ".tight" : ""}`, {}, tight ? `Your repositories need about ${gb(r.need)} for the working copies, and there is room for ${gb(r.free)}. Choose another disk for them.` : `The working copies need about ${gb(r.need)}. There is room for them.`) : "",
    h("div.foot", {}, tight ? [h("button.do.large", { onclick: moveShelf }, "Choose a disk"), h("button.word", { onclick: run }, "Start anyway")] : h("button.do.large", { onclick: run }, "Make the first copy"))];
}
function moveShelf() {
  app.call("shelf").then(s => { app.room = undefined; load(s); }, tell);
}

/* Dialogs */
function box(picture, ...kids) {
  close();
  app.box = h("div.veil", { onmousedown: e => e.target === app.box && close() }, h("div.box", { role: "dialog", "aria-modal": "true" }, picture, kids));
  document.documentElement.append(app.box);
  const f = app.box.querySelector("input, .do");
  if (f) f.focus();
}
function close() {
  if (!app.box) return;
  app.box.remove();
  app.box = null;
  app.call("leave").catch(() => {});
}
const buttons = (...b) => h("div.foot", {}, b);
const no = (name = "Cancel") => h("button.may", { onclick: close }, name);
function tell(text, title, picture) {
  box(picture ? pic(picture, 76) : h("span", { style: "color:var(--warn)" }, icon("warn", 30)), h("h2", {}, title || "That did not work"), h("p", {}, String(text)), buttons(h("div.grow"), h("button.do", { onclick: close }, "OK")));
}
function sure(title, text, word, act) {
  box(null, h("h2", { style: "margin:0" }, title), h("p", {}, text), buttons(h("div.grow"), no(), h("button.do", { onclick: () => { close(); act(); } }, word)));
}
/** A dialog with one field. */
function ask(title, text, hint, word, act, more, picture = pic("key", 60)) {
  const field = h("input.field", { placeholder: hint, spellcheck: "false", autocomplete: "off" }), say = h("p.say");
  const send = async () => {
    say.textContent = "";
    try {
      await act(field.value);
    } catch (e) {
      say.textContent = e;
    }
  };
  field.addEventListener("keydown", e => e.key === "Enter" && send());
  box(picture, h("h2", {}, title), h("p", {}, text), field, say, buttons(more, h("div.grow"), no(), h("button.do", { onclick: send }, word)));
}

/** Adding an account later: those of gh first, then GitHub's page. */
async function signIn() {
  const g = await app.call("gh").catch(() => ({ accounts: [] }));
  const have = new Set(app.s.accounts.filter(a => !a.lost && !a.health?.error).map(a => a.login)), free = ready() ? g.accounts.filter(l => !have.has(l)) : [];
  if (!free.length) return page();
  box(hub(38), h("h2", {}, "Add a GitHub account"), h("p", {}, "Signed in on this Mac through gh:"),
    h("div.choices", {}, free.map(l => h("button.choice", { onclick: () => app.call("gh-use", { logins: [l] }).then(s => { close(); load(s); }, tell) }, face({ login: l }, 32), h("b", {}, l)))),
    buttons(h("button.word", { onclick: page }, "Another account"), h("div.grow"), no()));
}
function page() {
  box(hub(38), h("h2", {}, "Sign in to GitHub"), h("p", {}, "Asking GitHub for a code. The first time, its official tool is fetched too."), buttons(h("button.word", { onclick: token }, "Use a token"), h("div.grow"), no()));
  const mine = app.box;
  app.codeFor = "";
  app.call("signin").then(s => { if (app.box === mine) close(); load(s?.repos ? s : null); }, e => app.box === mine && tell(e));
}
app.code = c => {
  // The dialog may have been closed in the meantime.
  if (!app.box) return;
  app.box.firstChild.replaceChildren(hub(38), h("h2", {}, "Type this code on GitHub"),
    h("p", {}, app.codeFor === "twin" ? "Your browser must be signed in to the second account, not to the one that is backed up." : "To add a second account, sign in to that account in your browser first."), h("div.key.big", {}, c.code),
    buttons(app.codeFor === "twin" ? "" : h("button.word", { onclick: token }, "Use a token"), h("div.grow"), no(), h("button.do", { onclick: () => app.call("open", { url: c.page }) }, "Open GitHub")));
};
function token() {
  ask("Sign in with a token", "Make one on GitHub for all your repositories, with the right to read Contents, Issues, Pull requests and Metadata. It stays in your Keychain.", "github_pat_…", "Sign in",
    async t => { const s = await app.call("token", { token: t }); close(); load(s?.repos ? s : null); },
    h("button.word", { onclick: () => app.call("open", { url: "https://github.com/settings/personal-access-tokens/new" }) }, "Make a token"), hub(38));
}
function addPlace() {
  box(null, h("h2", { style: "margin:0" }, "Add a place"), h("p", {}, "A disk and Drive get the full backup, encrypted with the same key."), placeChoices(), buttons(h("div.grow"), no()));
}
function placed(r) {
  if (r && r.needsKey) {
    return ask("There is already a vault here", "Type its recovery key to go on with it.", "XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX", "Open",
      async k => { await app.call("join", { key: k }); close(); load(); }, h("button.word", { onclick: joinPhone }, "It is on my phone"));
  }
  close();
  if (r) load();
}
function joinPhone() {
  const eye = h("div.eye"), say = h("p.say");
  const photo = () => { say.textContent = ""; app.call("join-photo").then(r => r && placed(r), e => { say.textContent = e; }); };
  box(null, h("h2", { style: "margin:0" }, "Show your phone to the Mac"), h("p", {}, "In Google Authenticator open the menu, then Transfer accounts, Export accounts, and choose TwinGit."), eye, say, buttons(h("button.word", { onclick: photo }, "Choose a photo instead"), h("div.grow"), no()));
  // The live picture is laid over this spot when the box stands still.
  setTimeout(() => {
    if (!eye.isConnected) return;
    const { x, y, width: w, height: tall } = eye.getBoundingClientRect();
    app.call("join-phone", { x, y, w, h: tall }).then(placed, e => { if (eye.isConnected) { say.textContent = e; eye.remove(); } });
  }, 320);
}
function addFolder() {
  app.call("folder").then(placed, tell);
}
function addDrive() {
  box(gdrive(38), h("h2", {}, "Sign in to Google"), h("p", {}, "Your browser is open. TwinGit will only see the files it makes itself, never the rest of your Drive."), buttons(h("div.grow"), no()));
  app.call("drive").then(placed, e => app.box && tell(e));
}
async function showKey() {
  const k = await app.call("key");
  if (!k) return tell("Choose a place first. The key is made with it.");
  box(pic("key", 60), h("h2", {}, "Your recovery key"), h("p", {}, "Whoever has it can read your backup. Without it nobody can."), keyParts(k));
}

/* Keys */
function keys(e) {
  if (e.key === "Escape") return app.box ? close() : document.activeElement.blur();
  if (app.box || !ready()) return;
  if (e.metaKey && e.key >= "1" && e.key <= "5") return e.preventDefault(), go(TABS[e.key - 1][0]);
  if (e.metaKey && e.key === "f") {
    e.preventDefault();
    if (app.tab !== "repos") go("repos");
    return main.querySelector(".field").focus();
  }
  const move = { ArrowDown: 1, ArrowUp: -1 }[e.key];
  if (app.tab === "repos" && move && e.target.tagName !== "SELECT") {
    const list = shown(), i = list.findIndex(r => r.id === app.open);
    app.open = list[Math.max(0, Math.min(list.length - 1, Math.max(i, 0) + move))]?.id;
    e.preventDefault();
    draw();
    main.querySelector(".rep.on")?.scrollIntoView({ block: "nearest" });
  }
}
