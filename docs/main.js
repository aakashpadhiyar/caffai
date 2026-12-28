// caffai site: how sessions end, one session shared by the menu and the terminal, the lid, copy buttons.
const $ = (s, r = document) => r.querySelector(s);
const $$ = (s, r = document) => [...r.querySelectorAll(s)];
const reduce = matchMedia("(prefers-reduced-motion: reduce)").matches;

/* ---- how a session ends: work on top, the Mac below, in percent of the strip ---- */
const JOBS = {
  "A build": { name: "Your build", work: [[0, 58]], awake: 58.5, cmd: "caffai run -- cargo build --release", why: "The build finished, so your Mac can sleep." },
  "A download": { name: "Your download", work: [[0, 52]], awake: 62, cmd: "caffai watch file ~/Downloads/macOS.ipsw", why: "The file stopped growing for 30 seconds." },
  "A coding agent": { name: "Your agent’s tool calls", work: [[0, 7], [9, 13], [17, 29], [31, 38], [42, 45], [48, 66]], awake: 66.5, cmd: "caffai signal agent --ttl 3m", why: "The agent stopped, so your Mac can sleep." },
  "Just a timer": { name: "Your build", work: [[0, 40]], lost: [40, 58], awake: 40, cmd: "caffai on 30m", why: "The timer ran out before the build did." },
};
let frame = 0;
function play(key) {
  const j = JOBS[key], lanes = $("#lanes");
  $$("#pick button").forEach((b) => b.setAttribute("aria-pressed", b.textContent === key));
  $("#workName").textContent = j.name; $("#cmd").textContent = j.cmd; $("#why").textContent = "";
  $("#work").innerHTML = j.work.map(() => "<i></i>").join("") + (j.lost ? '<i class="lost"></i>' : "");
  const bars = $$("#work i"), spans = [...j.work, ...(j.lost ? [j.lost] : [])], mac = $("#mac i"), end = $("#mac b");
  bars.forEach((b, i) => { b.style.left = spans[i][0] + "%"; b.style.width = spans[i][1] - spans[i][0] + "%"; });
  mac.style.width = j.awake + "%"; end.style.left = j.awake + "%"; end.textContent = "Asleep";
  lanes.classList.remove("asleep");
  cancelAnimationFrame(frame);
  const t0 = performance.now(), last = Math.max(j.awake, ...spans.map((s) => s[1]));
  const step = (now) => {
    const at = reduce ? last : Math.min(last, (now - t0) / 60); // about four seconds
    bars.forEach((b, i) => { const [a, z] = spans[i]; b.style.transform = `scaleX(${Math.min(1, Math.max(0, (at - a) / (z - a)))})`; });
    mac.style.transform = `scaleX(${Math.min(1, at / j.awake)})`;
    if (at >= j.awake && !lanes.classList.contains("asleep")) { lanes.classList.add("asleep"); $("#why").textContent = j.why; }
    if (at < last) frame = requestAnimationFrame(step);
  };
  step(t0);
}
$("#pick").innerHTML = Object.keys(JOBS).map((k) => `<button type="button">${k}</button>`).join("");
$("#pick").addEventListener("click", (e) => { const b = e.target.closest("button"); if (b) play(b.textContent); });
// start when it scrolls into view
new IntersectionObserver((e, o) => { if (e[0].isIntersecting) { o.disconnect(); play("A build"); } }, { threshold: 0.4 }).observe($("#lanes"));
$("#workName").textContent = "Your build"; $$("#pick button")[0].setAttribute("aria-pressed", true);

/* ---- one session, same rules as the app (Views.swift / Model.swift) ---- */
const st = { on: true, dur: "1h", display: true, lid: false, focus: false, others: "slow", keep: new Set(["Terminal"]), started: Date.now() };
const AGENTS = [["Claude Code", 72, 41], ["Codex", 12, 80]]; // sample figures
const APPS = ["Terminal", "Xcode", "Mail", "Music", "Photos"];
const MINUTES = { "30m": 30, "1h": 60, "90m": 90, "2h": 120, "4h": 240 };
const pad = (n) => String(n).padStart(2, "0");
const hhmm = (d) => `${pad(d.getHours())}:${pad(d.getMinutes())}`;
const left = (ms) => { const m = Math.max(0, Math.round(ms / 60000)); return `${Math.floor(m / 60)}h ${m % 60}m`; };
const focusing = () => st.focus && st.keep.size > 0;

function until() {
  if (st.dur === "quiet" && focusing()) return "until kept apps are quiet for 10 min";
  const m = MINUTES[st.dur];
  if (!m) return "until you stop it";
  const end = st.started + m * 60000;
  return `until ${hhmm(new Date(end))} (${left(end - Date.now())} left)`;
}
function appState(name) {
  if (st.focus && st.keep.has(name)) return "kept awake";
  if (!st.on || !focusing() || st.others === "leave") return "running";
  return st.others === "freeze" && name !== "Music" ? "paused" : "slowed"; // apps playing audio are only slowed
}
const count = (s) => APPS.filter((n) => appState(n) === s).length;
function status() {
  if (!st.on) return ["off · sleeps normally"];
  const l = [`awake · ${until()}`, st.display ? "display stays awake" : "display may sleep"];
  if (focusing()) l.push(`focus run: keeping ${[...st.keep].join(", ")} · ${{ leave: "leaving others alone", slow: "slowing others", freeze: "pausing others" }[st.others]} · slowed ${count("slowed")}, paused ${count("paused")}`);
  if (st.lid) l.push("lid: can close (helper ready)");
  return l;
}
function render() {
  const pop = $("#pop"), sub = st.on ? until() : "sleeps normally";
  for (const el of [pop, $("#mbIcon")]) {
    el.classList.toggle("awake", st.on); el.classList.toggle("lidded", st.on && st.lid); el.classList.toggle("focused", st.on && st.focus);
  }
  $("#pTitle").textContent = st.on ? "Awake" : "Off";
  $("#pSub").textContent = sub[0].toUpperCase() + sub.slice(1);
  $$(".sw", pop).forEach((b) => b.setAttribute("aria-checked", !!st[b.dataset.k]));
  $$(".chips button").forEach((b) => {
    b.disabled = b.dataset.d === "quiet" && !focusing();
    b.setAttribute("aria-pressed", b.dataset.d === (st.dur === "quiet" && !focusing() ? "forever" : st.dur));
  });
  $$("#pFocus .seg button").forEach((b) => b.setAttribute("aria-pressed", b.dataset.o === st.others));
  $("#pFocus").hidden = !st.focus;
  $("#pNote").textContent = !st.keep.size ? "Click Keep on the apps you need." : st.others === "freeze" ? "Frozen apps resume when you open them." : "";
  APPS.forEach((n, i) => {
    const li = $("#pApps").children[i], kept = st.keep.has(n);
    $("small", li).textContent = appState(n); $("button", li).textContent = kept ? "Kept" : "Keep"; $("button", li).setAttribute("aria-pressed", kept);
  });
}

const term = $("#term");
let lastCmd = "";
function print(cmd, lines) {
  if (cmd === lastCmd && cmd === "caffai") term.lastElementChild.remove(); // repeated status checks replace the last one
  lastCmd = cmd;
  const block = document.createElement("div"), k = Object.assign(document.createElement("span"), { className: "k", textContent: "$ " + cmd });
  block.append(k, "\n" + lines.join("\n") + "\n\n");
  term.append(block);
  while (term.children.length > 12) term.firstElementChild.remove();
  term.scrollTop = term.scrollHeight;
}
/* wording is what caffai 0.2.0 prints */
const COMMANDS = {
  "caffai": status,
  "caffai on 90m": () => { Object.assign(st, { on: true, dur: "90m", started: Date.now() }); return status(); },
  "caffai why": () => st.on ? ["these are keeping the Mac awake:", '  caffai holds the system awake · "caffai"', ...(st.display ? ['  caffai holds the display awake · "caffai display"'] : [])] : ["nothing is keeping this Mac awake. It will sleep when idle."],
  "caffai off": () => { const was = st.on; st.on = false; return [was ? "off · sleeps normally again" : "already off"]; },
  "caffai onn 2h": () => ["caffai: no command or profile named 'onn'. Did you mean 'caffai on'?"],
};
$("#cmds").innerHTML = Object.keys(COMMANDS).map((c) => `<button type="button">${c}</button>`).join("");
$("#cmds").addEventListener("click", (e) => { const b = e.target.closest("button"); if (b) { print(b.textContent, COMMANDS[b.textContent]()); render(); } });

$("#pApps").innerHTML = APPS.map((n) => `<li><span>${n}<small></small></span><button type="button" data-app="${n}" aria-label="Keep ${n}"></button></li>`).join("");
$("#pAgents").innerHTML = AGENTS.map(([n, ...left]) => `<tr><th scope="row"><button type="button" data-agent aria-pressed="false" aria-label="Working on ${n}"><i></i>${n}</button></th>${left.map((v) => `<td${v <= 20 ? ' class="low"' : ""}>${v}%<u style="--v:${v}%"></u></td>`).join("")}</tr>`).join("");
$("#pAgents").addEventListener("click", (e) => { const b = e.target.closest("button"); if (b) { b.setAttribute("aria-pressed", b.getAttribute("aria-pressed") !== "true"); e.stopPropagation(); } });
$("#pop").addEventListener("click", (e) => {
  const b = e.target.closest("button");
  if (!b) return;
  const { k, d, o, app } = b.dataset;
  if (k) { st[k] = !st[k]; if (k === "on" && st.on) st.started = Date.now(); }
  else if (d) Object.assign(st, { dur: d, started: Date.now(), on: true }); // picking a duration starts it, as in the app
  else if (o) st.others = o;
  else if (app) st.keep.has(app) ? st.keep.delete(app) : st.keep.add(app);
  render(); print("caffai", status());
});
const showMenu = (on) => { $("#pop").hidden = !on; $("#mbIcon").setAttribute("aria-expanded", on); };
$("#mbIcon").addEventListener("click", () => showMenu($("#pop").hidden));
$("#quit").addEventListener("click", (e) => { e.stopPropagation(); st.on = false; render(); print("caffai off", ["off · sleeps normally again"]); showMenu(false); $("#mbIcon").focus(); });
$("#tryFocus").addEventListener("click", () => { Object.assign(st, { on: true, focus: true }); showMenu(true); render(); print("caffai", status()); $("#top").scrollIntoView(); $('[data-k="focus"]').focus({ preventScroll: true }); });
// the cup from the app icon: full when awake, a line for the lid, a dot for Focus Run
const body = "M4 9h10v4c0 2.2-1.8 4-4 4H8c-2.2 0-4-1.8-4-4z";
$$("svg.cup").forEach((svg, i) => {
  svg.innerHTML = `<clipPath id="cc${i}"><path d="${body}"/></clipPath><g clip-path="url(#cc${i})"><rect class="fill" x="3" y="9" width="12" height="9"/></g>` +
    `<path class="line" d="${body}"/><path class="line" d="M14 11h1c.94 0 1.7.76 1.7 1.7s-.76 1.7-1.7 1.7h-1.2"/><path class="steam" d="M7.5 7.6l2.2-1.9-2.2-1.9M11 7.6h2.5"/><path class="lidline" d="M2.5 9.2h13"/><circle class="dot" cx="17" cy="4" r="2.2"/>`;
});
const tick = () => { $("#clock").textContent = hhmm(new Date()); render(); };
tick(); setInterval(tick, 15000);
print("caffai", status());

/* ---- tabs: Settings and Install ---- */
$$('[role="tablist"]').forEach((list) => {
  const tabs = $$('[role="tab"]', list);
  const pick = (t) => {
    tabs.forEach((x) => { const on = x === t; x.setAttribute("aria-selected", on); x.tabIndex = on ? 0 : -1; $("#" + x.getAttribute("aria-controls")).hidden = !on; });
    if (list.closest("#settings")) $("#winTitle").textContent = t.textContent;
  };
  list.addEventListener("click", (e) => { const t = e.target.closest('[role="tab"]'); if (t) pick(t); });
  list.addEventListener("keydown", (e) => {
    const step = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
    if (step) { const t = tabs[(tabs.indexOf(document.activeElement) + step + tabs.length) % tabs.length]; pick(t); t.focus(); }
  });
});

/* ---- when it stops: the app's rules (core/src/safety.rs) ---- */
function rules() {
  const [floor, open, shut] = ["#floor", "#openTemp", "#maxTemp"].map((s) => +$(s).value);
  const say = (...parts) => { const p = parts.filter(Boolean); return p.length ? "Stops " + (p.length > 1 ? p.slice(0, -1).join(", ") + " or " + p.at(-1) : p[0]) + "." : "No temperature or battery limit."; };
  $("#ruleClosed").textContent = say(shut && `above ${shut}°C`, floor && `below ${Math.max(30, floor)}% on battery`, "after 4 hours");
  $("#ruleOpen").textContent = say(open && `above ${open}°C`, floor && `below ${floor}% on battery`);
}
["#floor", "#openTemp", "#maxTemp"].forEach((s) => $(s).addEventListener("change", rules));
$("#onLimit").addEventListener("click", (e) => { const b = e.currentTarget; b.setAttribute("aria-checked", b.getAttribute("aria-checked") !== "true"); });
rules();

/* ---- copy ---- */
if (navigator.clipboard) $$(".code").forEach((c) => {
  const b = Object.assign(document.createElement("button"), { className: "copy", type: "button", textContent: "Copy" });
  b.onclick = async () => { try { await navigator.clipboard.writeText($("code", c).textContent); b.textContent = "Copied"; } catch { b.textContent = "Select to copy"; } setTimeout(() => (b.textContent = "Copy"), 1600); };
  c.append(b);
});
