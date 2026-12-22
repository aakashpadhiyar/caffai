// caffai site: the menu replica, the terminal examples, copy buttons. No dependencies.
const $ = (s, r = document) => r.querySelector(s);
const $$ = (s, r = document) => [...r.querySelectorAll(s)];
const reduce = matchMedia("(prefers-reduced-motion: reduce)").matches;

/* ---- menu replica: same rules as the app (Views.swift / Model.swift) ---- */
const st = {
  on: true, dur: "1h", display: true, lid: false, focus: false, others: "slow",
  keep: new Set(["Terminal"]), started: Date.now(),
};
const APPS = [
  ["Terminal", "#2b2b2b", ">_"], ["Xcode", "#2a74d6", "X"], ["Mail", "#3b8ef0", "M"],
  ["Music", "#f2475e", "♪"], ["Photos", "#e9a21c", "P"], ["Dropbox", "#2f6fe4", "D"],
];
const pad = (n) => String(n).padStart(2, "0");
const hhmm = (d) => `${pad(d.getHours())}:${pad(d.getMinutes())}`;
const left = (ms) => { const m = Math.max(0, Math.round(ms / 60000)); return `${Math.floor(m / 60)}h ${m % 60}m`; };
const MINUTES = { "30m": 30, "1h": 60, "2h": 120, "4h": 240 };

function untilText() {
  if (st.dur === "quiet" && st.focus && st.keep.size) return "until kept apps are quiet for 10 min";
  const m = MINUTES[st.dur];
  if (!m) return "until you stop it";
  const end = st.started + m * 60000;
  return `until ${hhmm(new Date(end))} (${left(end - Date.now())} left)`;
}
function appState(name) {
  if (!st.on || !st.focus || !st.keep.size) return st.focus && st.keep.has(name) ? "keep" : "run";
  if (st.keep.has(name)) return "keep";
  if (st.others === "leave") return "run";
  if (st.others === "freeze" && name !== "Music") return "freeze"; // audio apps are only slowed
  return "slow";
}
function render() {
  const pop = $("#pop"), desk = $(".desk");
  const quietOK = st.focus && st.keep.size > 0;
  const shown = st.dur === "quiet" && !quietOK ? "forever" : st.dur;
  for (const el of [pop, $("#mbIcon")]) {
    el.classList.toggle("awake", st.on);
    el.classList.toggle("lidded", st.on && st.lid);
    el.classList.toggle("focused", st.on && st.focus);
  }
  $("#pTitle").textContent = st.on ? "Awake" : "Off";
  let sub = "Sleeps normally";
  if (st.on) {
    sub = untilText();
    if (st.focus && st.keep.size) {
      const touched = APPS.filter(([n]) => !["keep", "run"].includes(appState(n))).length;
      sub += ` · ${st.keep.size} kept, ${touched} ${st.others === "freeze" ? "paused" : "slowed"}`;
    }
    sub = sub[0].toUpperCase() + sub.slice(1);
  }
  $("#pSub").textContent = sub;
  $$(".sw", pop).forEach((b) => b.setAttribute("aria-checked", String(!!st[b.dataset.k])));
  $$(".chips button", pop).forEach((b) => {
    b.setAttribute("aria-pressed", String(b.dataset.d === shown));
    b.disabled = b.dataset.d === "quiet" && !quietOK;
  });
  $$(".seg button", pop).forEach((b) => b.setAttribute("aria-checked", String(b.dataset.o === st.others)));
  $("#pFocus").classList.toggle("open", st.focus);
  $("#pNote").textContent = !st.keep.size
    ? "Choose the apps to keep working. Nothing is slowed until you do."
    : st.others === "freeze" ? "Frozen apps stop completely and resume when you open them. Apps playing audio are only slowed." : "";
  const words = { keep: "kept awake", slow: "slowed", freeze: "paused", run: "running" };
  $("#pApps").innerHTML = APPS.map(([n, c, g]) => {
    const s = appState(n);
    return `<li class="${s}"><i style="background:${c}">${g}</i><span>${n}<small>${words[s]}</small></span>` +
      `<button class="${s === "keep" ? "kept" : ""}" data-app="${n}">${s === "keep" ? "Kept" : "Keep"}</button></li>`;
  }).join("");
  desk.dataset.on = st.on;
}
function initReplica() {
  // the cup from the app icon: fill rises when awake, steam is the prompt, a line for the lid, a dot for Focus Run
  const body = "M4 9h10v4c0 2.2-1.8 4-4 4H8c-2.2 0-4-1.8-4-4z";
  $$("svg.cup").forEach((svg, i) => {
    svg.innerHTML = `<clipPath id="cc${i}"><path d="${body}"/></clipPath>` +
      `<rect class="fill" x="3" y="9" width="12" height="9" clip-path="url(#cc${i})"/>` +
      `<path class="line" d="${body}"/><path class="line" d="M14 11h1c.94 0 1.7.76 1.7 1.7s-.76 1.7-1.7 1.7h-1.2"/>` +
      `<path class="steam" d="M7.5 7.6l2.2-1.9-2.2-1.9M11 7.6h2.5"/><path class="lidline" d="M2.5 9.2h13"/>` +
      `<circle class="dot" cx="17" cy="4" r="2.2"/>`;
  });
  const pop = $("#pop");
  pop.addEventListener("click", (e) => {
    const b = e.target.closest("button");
    if (!b) return;
    if (b.dataset.k) {
      st[b.dataset.k] = !st[b.dataset.k];
      if (b.dataset.k === "on" && st.on) st.started = Date.now();
    } else if (b.dataset.d) {
      st.dur = b.dataset.d; st.started = Date.now(); st.on = true;   // picking a duration starts it, as in the app
    } else if (b.dataset.o) st.others = b.dataset.o;
    else if (b.dataset.app) st.keep.has(b.dataset.app) ? st.keep.delete(b.dataset.app) : st.keep.add(b.dataset.app);
    render();
  });
  $("#mbIcon").addEventListener("click", (e) => {
    const closed = pop.classList.toggle("closed");
    e.currentTarget.setAttribute("aria-expanded", String(!closed));
  });
  const tick = () => { $("#clock").textContent = hhmm(new Date()); render(); };
  tick(); setInterval(tick, 15000);
}

/* ---- terminal examples: real output of caffai 0.1.1 ---- */
function at(min) { return hhmm(new Date(Date.now() + min * 60000)); }
const SCRIPTS = [
  () => [
    ["caffai on 90m --display awake", [`awake · until ${at(90)} (1h 30m left)`, "display stays awake"]],
    ["caffai", [`awake · until ${at(90)} (1h 29m left)`, "display stays awake"]],
    ["caffai off", ["off · sleeps normally again"]],
    ["caffai onn 2h", ["caffai: no command or profile named 'onn'. Did you mean 'caffai on'?", "<span class=\"p\">(exit 2)</span>"]],
  ],
  () => [
    ["caffai run -- cargo build --release", ["awake while cargo runs · pid 48213",
      "   Compiling caffai v0.1.1 (/Users/you/code/caffai/core)", "    Finished `release` profile [optimized] target(s) in 41.07s",
      "done · back to normal sleep"]],
    ["caffai watch file ~/Downloads/macOS.ipsw", ["awake · while macOS.ipsw is growing"]],
  ],
  () => [
    ["caffai why", ["these are keeping the Mac awake:", '  caffai holds the system awake · "caffai"', '  caffai holds the display awake · "caffai display"']],
    ["caffai doctor", ["caffai 0.1.1 · developer Aakash Padhiyar", "background process: running",
      "session: awake · until you stop it", "ledger: 0 processes slowed or paused", "lid: ready",
      "limits: closed lid ends above 45°C battery temperature, after 4h 0m, below 30% battery or at thermal \"fair\"; signals any name",
      "battery: 84% on battery · floor 20%"]],
  ],
];
let runId = 0;
async function play(i) {
  const id = ++runId, body = $("#termBody");
  const wait = (ms) => new Promise((r) => setTimeout(r, reduce ? 0 : ms));
  const esc = (t) => t.replace(/&/g, "&amp;").replace(/</g, "&lt;");
  let html = "";
  const show = (extra = "") => { body.innerHTML = html + extra; };
  for (const [cmd, out] of SCRIPTS[i]()) {
    let typed = "";
    for (const ch of cmd) {
      if (id !== runId) return;
      typed += ch; show(`<span class="p">$ </span><span class="k">${esc(typed)}</span><span class="cursor"></span>`);
      await wait(28 + Math.random() * 40);
    }
    html += `<span class="p">$ </span><span class="k">${esc(cmd)}</span>\n`;
    await wait(260);
    for (const line of out) { if (id !== runId) return; html += (line.startsWith("<span") ? line : esc(line)) + "\n"; show(); await wait(90); }
    html += "\n"; await wait(650);
  }
  show(`<span class="p">$ </span><span class="cursor"></span>`);
}
function initTerminal() {
  const tabs = $$(".tabs button");
  const pick = (b) => { tabs.forEach((t) => t.setAttribute("aria-selected", String(t === b))); play(+b.dataset.t); };
  tabs.forEach((b) => b.addEventListener("click", () => pick(b)));
  // start when scrolled into view, once
  new IntersectionObserver((es, o) => { if (es.some((e) => e.isIntersecting)) { o.disconnect(); play(0); } }, { threshold: .3 }).observe($("#term"));
}

/* ---- copy buttons ---- */
function initCopy() {
  document.addEventListener("click", async (e) => {
    const b = e.target.closest("[data-copy]");
    if (!b) return;
    try { await navigator.clipboard.writeText(b.dataset.copy); } catch { return; }
    const label = b.querySelector(".cp") || b, before = label.textContent;
    label.textContent = "copied";
    setTimeout(() => { label.textContent = before; }, 1400);
  });
}

initReplica();
initTerminal();
initCopy();
