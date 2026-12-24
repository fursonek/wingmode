// The flight, the wingman and the small things you can press. No libraries, nothing is sent
// anywhere; the only request beyond this site asks GitHub which release is the latest.

const root = document.documentElement;
const fly = root.classList.contains("fly");
const $ = (id) => document.getElementById(id);

const clamp = (x, a = 0, b = 1) => Math.min(b, Math.max(a, x));
const span = (t, a, b) => clamp((t - a) / (b - a));
const mix = (a, b, p) => a + (b - a) * p;
const glide = (p) => (p < 0.5 ? 4 * p * p * p : 1 - (-2 * p + 2) ** 3 / 2);
const settle = (p) => 1 - (1 - p) ** 3;

const small = matchMedia("(max-width: 860px)");
const mouse = matchMedia("(hover: hover) and (pointer: fine)");

// ---------- your flight log ----------

const clock = () => new Date().toLocaleTimeString("en-GB");
const entries = new Map();

/** One line per kind of event; when it happens again, the line says the newest. */
function note(kind, text, who) {
  let li = entries.get(kind);
  if (!li) {
    li = document.createElement("li");
    li.append(document.createElement("time"), document.createElement("span"), document.createElement("b"));
    entries.set(kind, li);
  }
  li.className = who === "Wingmode" ? "wm" : "";
  li.children[0].textContent = clock();
  li.children[1].textContent = text;
  li.children[2].textContent = who;
  $("entries").append(li);
}
$("entries").querySelector("time").textContent = clock();

// ---------- the Island ----------

const island = $("island");
let shown = "idle";
let overrule = null; // a state that wins for a moment, and until when

function show(state) {
  if (overrule && performance.now() < overrule.until) state = overrule.state;
  else overrule = null;
  if (state === shown) return;
  shown = state;
  island.dataset.state = state;
}

function insist(state, ms) {
  overrule = { state, until: performance.now() + ms };
  show(state);
  setTimeout(() => { wake(); if (!fly) stand(); }, ms + 20);
}

// ---------- the question ----------

let answer = null; // null, "yes" or "no"
let answeredAt = 0;

function reply(yes, event) {
  // As in the app: a press that a program made up does not count.
  if (!event.isTrusted || shown !== "hold" || answer) return;
  answer = yes ? "yes" : "no";
  answeredAt = performance.now();
  $("cap-you").querySelector("h2").textContent = yes ? "Sent." : "Not sent.";
  $("cap-you").querySelector("p").textContent = yes ? "Because you pressed it, and nobody else could." : "Nothing leaves without your click.";
  $("done-lead").textContent = yes ? "Done" : "Stopped";
  $("done-meta").textContent = yes ? "4 steps" : "you said not now";
  $("done-text").textContent = yes ? "Ana has the March report." : "The email was not sent.";
  island.classList.toggle("held", !yes);
  note("answer", yes ? "Pressed Send" : "Said not now, so nothing was sent", "You");
  if (yes && fly) launch();
  if (!fly) insist("done", 5000);
  wake();
}

$("yes").addEventListener("click", (e) => reply(true, e));
$("no").addEventListener("click", (e) => reply(false, e));

function forget() {
  answer = null;
  parcel?.cancel();
  parcel = null;
  $("mail").classList.remove("packed");
  $("cap-you").querySelector("h2").textContent = "You decide.";
  $("cap-you").querySelector("p").textContent = "Sending waits for your own click. The question is at the top of this page.";
}

let parcel = null;

/** The email leaves: up, away and through the clouds. */
function launch() {
  $("mail").classList.add("packed");
  parcel = $("mail").animate(
    [
      { transform: "none", opacity: 1, easing: "cubic-bezier(.3,0,.6,1)" },
      { transform: "scale(.96)", opacity: 1, offset: 0.22, easing: "cubic-bezier(.6,0,.9,.6)" },
      { transform: `translate(${view.w * 0.75}px, ${-view.h * 0.95}px) scale(.12) rotate(8deg)`, opacity: 1 },
    ],
    { duration: 950, delay: 260, fill: "forwards" },
  );
}

// ---------- Esc twice ----------

const keys = [...$("keys").children];
let presses = 0;
let lastPress = 0;
let awayUntil = 0;

function esc() {
  const now = performance.now();
  if (now - lastPress > 1100) {
    presses = 0;
    keys.forEach((k) => k.classList.remove("lit"));
  }
  lastPress = now;
  const key = keys[Math.min(presses, 1)];
  key.classList.add("down", "lit");
  setTimeout(() => key.classList.remove("down"), 130);
  if (++presses < 2) return;
  presses = 0;
  awayUntil = now + 2600;
  insist("you", 2600);
  note("esc", "Took the controls back with Esc", "You");
  setTimeout(() => { if (!presses) keys.forEach((k) => k.classList.remove("lit")); }, 1400);
  wake();
}
keys.forEach((k) => k.addEventListener("click", esc));
addEventListener("keydown", (e) => {
  if (e.repeat) return;
  const free = e.target === document.body;
  if (e.key === "Escape") shown === "hold" && !answer ? reply(false, e) : esc();
  else if (e.key === "Enter" && free && shown === "hold") reply(true, e);
});

// ---------- what you see, what the model gets ----------

{
  const figure = $("wipe");
  const range = $("wipe-range");
  const [you, model] = figure.querySelectorAll(".tag");
  let at = 0.5;
  const cut = (part) => {
    at = clamp(part);
    const { clientWidth: w, clientHeight: h } = figure;
    const x = 600 + ((at - 0.5) * w) / Math.max(w / 1200, h / 720);
    $("cut").setAttribute("x", x);
    $("edge").setAttribute("d", `M${x} 0V720`);
    you.style.opacity = at < 0.24 ? 0 : 1;
    model.style.opacity = at > 0.7 ? 0 : 1;
  };
  let sweep = 0;
  const follow = (e) => {
    if (e.pointerType !== "mouse" && !e.buttons) return;
    cancelAnimationFrame(sweep);
    const box = figure.getBoundingClientRect();
    cut((e.clientX - box.left) / box.width);
    range.value = at * 100;
  };
  figure.addEventListener("pointermove", follow);
  figure.addEventListener("pointerdown", follow);
  range.addEventListener("input", () => { cancelAnimationFrame(sweep); cut(range.value / 100); });
  addEventListener("resize", () => cut(at));
  cut(0.5);
  // Once, when it comes into view, the line draws itself in from the side.
  if (fly) {
    cut(1);
    new IntersectionObserver((seen, me) => {
      if (!seen[0].isIntersecting) return;
      me.disconnect();
      const start = performance.now();
      const step = (now) => {
        const t = span(now, start, start + 1300);
        cut(mix(1, 0.5, settle(t)));
        if (t < 1) sweep = requestAnimationFrame(step);
      };
      sweep = requestAnimationFrame(step);
    }, { threshold: 0.45 }).observe(figure);
  }
}

// ---------- the model and the way to it ----------

const SERVICES = {
  claude: ["Claude", "Haiku 5.5, Sonnet 5.6 or Opus 5.6, from $0.10 per million tokens in and $0.50 out."],
  openai: ["OpenAI", "GPT-6 Luna, GPT-6.1 Terra or GPT-6.2 Sol, from $0.10 per million tokens in and $0.50 out."],
  gemini: ["Gemini", "3.5 Flash-Lite, 3.8 Flash or 4 Hydrogen, from $0.30 per million tokens in and $2.50 out."],
  openrouter: ["OpenRouter", "Any model that can see pictures, at the price OpenRouter asks."],
  local: ["Local", "Ollama, LM Studio or any server that speaks the OpenAI API. It costs nothing."],
};

{
  const route = $("route");
  const line = $("line");
  const [mask, dots] = line.querySelectorAll("path");
  const sheets = ["Your request", "Controls", "Screenshot"].map((words) => {
    const el = document.createElement("span");
    el.className = "sheet";
    el.textContent = words;
    el.setAttribute("aria-hidden", "true");
    route.append(el);
    return el;
  });
  let picked = "claude";

  const draw = () => {
    const at = route.getBoundingClientRect();
    const box = (el) => {
      const r = el.getBoundingClientRect();
      return { l: r.left - at.left, t: r.top - at.top, r: r.right - at.left, b: r.bottom - at.top, w: r.width, h: r.height };
    };
    const pc = box($("pc"));
    const to = box($("service"));
    const sx = pc.r + 22;
    const sy = pc.t + pc.h * 0.5;
    let d;
    if (picked === "local") {
      const reach = Math.min(230, at.width - pc.r - 10);
      d = `M${sx} ${sy}C${sx + reach} ${sy - 10} ${sx + reach * 0.55} ${pc.t - 170} ${pc.l + pc.w * 0.6} ${pc.t - 24}`;
    } else if (small.matches) {
      d = `M${sx} ${sy}C${sx + 90} ${sy} ${sx + 40} ${to.t - 70} ${to.l + to.w * 0.55} ${to.t - 16}`;
    } else {
      const ex = to.l + to.w * 0.5;
      const ey = to.t - 30;
      const lift = Math.min(pc.t, ey) - 130;
      d = `M${sx} ${sy}C${mix(sx, ex, 0.3)} ${lift + 40} ${mix(sx, ex, 0.72)} ${lift - 10} ${ex} ${ey}`;
    }
    mask.setAttribute("d", d);
    dots.setAttribute("d", d);
    return d;
  };

  const send = () => {
    const d = draw();
    if (!fly) return;
    mask.animate([{ strokeDashoffset: 1 }, { strokeDashoffset: 0 }], { duration: 900, easing: "cubic-bezier(.5,0,.2,1)" });
    sheets.forEach((el, i) => {
      el.style.offsetPath = `path("${d}")`;
      el.style.offsetRotate = "0deg";
      el.getAnimations().forEach((a) => a.cancel());
      el.animate(
        [
          { offsetDistance: "0%", opacity: 0, transform: "scale(.6)" },
          { offsetDistance: "14%", opacity: 1, transform: "none", offset: 0.16 },
          { offsetDistance: "86%", opacity: 1, transform: "none", offset: 0.84 },
          { offsetDistance: "100%", opacity: 0, transform: "scale(.6)" },
        ],
        { duration: 1700, delay: 240 + i * 330, easing: "cubic-bezier(.45,0,.4,1)" },
      );
    });
  };

  const pick = (key) => {
    picked = key;
    const [name, price] = SERVICES[key];
    const local = key === "local";
    $("service").textContent = name;
    $("service").classList.toggle("small", name.length > 8);
    $("stays").textContent = local ? "Everything." : "Your voice, history, settings and keys.";
    $("goes-lead").textContent = local ? "Goes nowhere" : `Goes to ${name}, while a task runs`;
    $("goes").textContent = local ? "The model runs on your own computer or network." : "Your request, the controls of the window in front, and screenshots.";
    $("price").textContent = price;
    send();
  };
  document.querySelector(".picker").addEventListener("change", (e) => {
    pick(e.target.value);
    note("model", `Picked ${SERVICES[e.target.value][0]}`, "You");
  });
  addEventListener("resize", draw);
  document.fonts.ready.then(draw);
  if (fly) new IntersectionObserver((seen, me) => { if (seen[0].isIntersecting) { me.disconnect(); send(); } }, { threshold: 0.6 }).observe(route);
}

// ---------- the latest installer, in one click ----------

if (/Windows/.test(navigator.userAgent)) {
  addEventListener("load", async () => {
    try {
      const got = await fetch("https://api.github.com/repos/fursonek/wingmode/releases/latest");
      const msi = (await got.json()).assets.find((a) => a.name.endsWith(".msi"));
      document.querySelectorAll("[data-download]").forEach((a) => { a.href = msi.browser_download_url; });
    } catch { /* The links keep pointing at the release page. */ }
  });
}

// ---------- the flight ----------

const flight = $("flight");
const stage = $("stage");
const view = { w: 0, h: 0 };
const pointer = { x: 0, y: 0, known: false };

// When each thing happens, as a part of the way through the flight.
const AT = { grab: 0.375, drop: 0.5, to: 0.555, typedTo: 0.6, subject: 0.635, typed: 0.7, body: 0.75, send: 0.79, hold: 0.805 };
const DEEP = 3.2; // how much higher than the desktop the flight starts
const TASK = 0.62; // the wingman's size at work, and at your side
const SIDE = 0.4655;

const wing = { x: 0, y: 0, k: 1, vx: 0, vy: 0, mode: "hero", from: null, since: 0, seen: true };
const lead = { x: 0, y: 0, k: 1 };
let place = {}; // where things are on the screen once the camera is down
let legs = [];
let p = 0;
let aim = 0;
let last = 0;
let running = false;
let restless = 0;

const air = $("air");
const ink = air.getContext("2d");

function measure() {
  const el = $("view");
  view.w = el.clientWidth;
  view.h = el.clientHeight;
  const ratio = Math.min(devicePixelRatio || 1, 2);
  air.width = view.w * ratio;
  air.height = view.h * ratio;
  ink.setTransform(ratio, 0, 0, ratio, 0, 0);

  const w = stage.offsetWidth;
  const h = stage.offsetHeight;
  const top = small.matches ? 160 : 172;
  const bottom = small.matches ? 14 : 40;
  const s = Math.min(1.35, (view.w - (small.matches ? 20 : 96)) / w, (view.h - top - bottom) / h);
  const cx = view.w / 2;
  const cy = top + (view.h - top - bottom) / 2;
  const spot = (node, fx, fy) => {
    let x = node.offsetWidth * fx;
    let y = node.offsetHeight * fy;
    for (let n = node; n !== stage; n = n.offsetParent) { x += n.offsetLeft; y += n.offsetTop; }
    return { x, y };
  };
  const onScreen = ({ x, y }) => ({ x: cx + (x - w / 2) * s, y: cy + (y - h / 2) * s });

  const row = spot($("report"), 0, 0.5);
  const slot = spot($("slot"), 0, 0);
  const chip = $("chip");
  place = {
    s, cx, cy,
    row: { x: row.x + 8, y: row.y - chip.offsetHeight / 2 },
    slot,
    grip: { x: chip.offsetWidth * 0.82, y: chip.offsetHeight * 0.62 },
    park: onScreen({ x: w - 26, y: h - 44 }),
  };
  const add = (a, b) => ({ x: a.x + b.x, y: a.y + b.y });
  const report = onScreen(add(place.row, place.grip));
  const drop = onScreen(add(slot, place.grip));
  const to = onScreen(spot($("to"), 0.46, 0.55));
  const subject = onScreen(spot($("subject"), 0.62, 0.6));
  const send = onScreen(spot($("send"), 0.72, 0.6));
  legs = [
    { a: report, b: drop, from: AT.grab + 0.012, till: AT.drop - 0.012, bend: 60 },
    { a: drop, b: to, from: AT.drop + 0.006, till: AT.to - 0.006, bend: 60 },
    { a: to, b: subject, from: AT.typedTo + 0.004, till: AT.subject - 0.002, bend: -14 },
    { a: subject, b: send, from: AT.body - 0.004, till: AT.send, bend: -80 },
  ];
  place.report = report;
  place.send = send;

  // The formation at the start, over the end of the headline.
  const title = $("title");
  const intro = $("intro");
  title.style.transform = intro.style.transform = "none";
  const dot = $("period").getBoundingClientRect();
  const box = el.getBoundingClientRect();
  if (small.matches) {
    // Between the headline and the text, whatever room a phone leaves there.
    const above = title.getBoundingClientRect().bottom - box.top;
    const below = intro.getBoundingClientRect().top - box.top;
    const big = clamp(below - above - 8, 96, view.w * 0.62);
    place.mark = { size: big, x: view.w * 0.63 - big / 2, y: (above + below - big) / 2 };
  } else {
    const big = Math.min(view.w * 0.3, view.h * 0.5);
    place.mark = { size: big, x: view.w - parseFloat(getComputedStyle(intro).left) - big * 0.97, y: view.h * 0.645 - big / 2 };
  }
  const size = parseFloat(getComputedStyle(title).fontSize);
  // The square of the full stop stands on the baseline, at the bottom of its box.
  place.stop = { x: dot.right - box.left - size * 0.03, y: title.getBoundingClientRect().bottom - box.top - size * 0.13, size };
}

function along(leg, t) {
  const dx = leg.b.x - leg.a.x;
  const dy = leg.b.y - leg.a.y;
  const d = Math.hypot(dx, dy) || 1;
  const mx = (leg.a.x + leg.b.x) / 2 - (dy / d) * leg.bend;
  const my = (leg.a.y + leg.b.y) / 2 + (dx / d) * leg.bend;
  const q = 1 - t;
  return { x: q * q * leg.a.x + 2 * q * t * mx + t * t * leg.b.x, y: q * q * leg.a.y + 2 * q * t * my + t * t * leg.b.y };
}

/** Where the wingman is while it works, for a point of the flight. */
function working(at) {
  let spot = place.report;
  for (const leg of legs) if (at >= leg.from) spot = along(leg, glide(span(at, leg.from, leg.till)));
  return spot;
}

function put(el, dart, outline) {
  el.style.transform = `translate3d(${dart.x - 6}px, ${dart.y - 6}px, 0) scale(${dart.k})`;
  el.firstElementChild.style.strokeWidth = outline;
}

let lean = { x: 0, y: 0 };

function formation(now) {
  const m = place.mark;
  const k = m.size / 100;
  const t = now / 1000;
  const rise = m.size * 0.014;
  return {
    k,
    lead: { x: m.x + 7 * k + lean.x * 0.7, y: m.y + 7 * k + Math.sin(t * 0.9) * rise + lean.y * 0.7 },
    wing: { x: m.x + 35 * k + lean.x, y: m.y + 35 * k + Math.sin(t * 0.9 - 0.7) * rise * 1.3 + lean.y },
  };
}

function type(el, words, part) {
  const n = Math.round(words.length * part);
  if (el.textContent.length !== n) el.textContent = words.slice(0, n);
}

/** Everything the camera sees at `p`. */
function pose(now) {
  const x = span(p, 0, 0.32);
  const fall = (DEEP - 1) * (1 - (1 - x) ** 1.8);
  const near = (d) => d / Math.max(0.02, d - fall);
  const layer = (el, d, dx, dy, alpha) => {
    const gone = alpha <= 0.002;
    el.style.visibility = gone ? "hidden" : "visible";
    if (gone) return;
    el.style.opacity = alpha;
    el.style.transform = `translate3d(${dx}px, ${dy}px, 0) scale(${near(d)})`;
  };
  const px = pointer.known ? (pointer.x / view.w - 0.5) * 2 : 0;
  const py = pointer.known ? (pointer.y / view.h - 0.5) * 2 : 0;
  lean.x += (px * 22 - lean.x) * 0.06;
  lean.y += (py * 22 - lean.y) * 0.06;

  layer($("title"), 1.05, lean.x * -0.25, lean.y * -0.25, 1 - span(fall, 0.42, 0.86));
  layer($("intro"), 1.05, 0, 0, 1 - span(fall, 0.03, 0.26));
  layer($("high"), 0.85, lean.x * -0.8, lean.y * -0.8, 1 - span(fall, 0.5, 0.8));
  layer($("low"), 1.75, lean.x * -0.12, lean.y * -0.12, 1 - span(fall, 1.2, 1.7));
  $("veil").style.opacity = 0.62 * span(fall, 0.35, 0.85) * (1 - span(fall, 0.85, 1.35)) + 0.35 * span(fall, 1.35, 1.6) * (1 - span(fall, 1.6, 1.85));

  const far = $("far");
  far.style.transformOrigin = `${place.cx}px ${place.cy}px`;
  far.style.transform = `scale(${near(DEEP)})`;
  // The air between is hazy: what is far down is pale, and clears on the way.
  far.style.opacity = mix(0.36, 0.8, span(fall, 0, 1.1)) * mix(1, 0.4, span(fall, 1.5, 2.2)) * (1 - span(p, 0.9, 0.99));
  stage.style.opacity = mix(0.45, 1, span(fall, 0, 1.1));
  // Once down, the browser may draw the windows again at their real size, and sharp.
  stage.style.willChange = x < 1 ? "transform" : "auto";
  stage.style.transform = `translate3d(0, ${place.cy - view.h / 2}px, 0) scale(${(place.s * near(DEEP)) / DEEP})`;

  // The task.
  $("report").classList.toggle("on", p >= AT.grab);
  const chip = $("chip");
  const lift = glide(span(p, AT.grab + 0.012, AT.grab + 0.05));
  const land = glide(span(p, AT.drop - 0.04, AT.drop - 0.008));
  const hand = working(p);
  const held = {
    x: (hand.x - place.cx) / place.s + stage.offsetWidth / 2 - place.grip.x,
    y: (hand.y - place.cy) / place.s + stage.offsetHeight / 2 - place.grip.y,
  };
  chip.style.visibility = p >= AT.grab + 0.012 && !(parcel && answer === "yes") ? "visible" : "hidden";
  chip.style.transform = `translate(${mix(mix(place.row.x, held.x, lift), place.slot.x, land)}px, ${mix(mix(place.row.y, held.y, lift), place.slot.y, land)}px)`;
  chip.classList.toggle("up", lift > 0 && land < 1);

  type($("to-text"), "Ana", span(p, AT.to + 0.01, AT.typedTo - 0.012));
  $("to-text").classList.toggle("whole", p >= AT.typedTo);
  $("to").classList.toggle("typing", p >= AT.to && p < AT.typedTo);
  type($("subject-text"), "March report", span(p, AT.subject + 0.005, AT.typed));
  $("subject").classList.toggle("typing", p >= AT.subject && p < AT.typed + 0.006);
  [...$("lines").children].forEach((el, i) => { el.style.transform = `scaleX(${glide(span(p, AT.typed + 0.004 + i * 0.016, AT.typed + 0.03 + i * 0.016))})`; });

  $("cap-flies").classList.toggle("on", p > 0.335 && p < AT.hold - 0.012);
  $("cap-you").classList.toggle("on", p >= AT.hold - 0.006);
  const control = (p > 0.325 && p < AT.hold) || (answer === "yes" && now - answeredAt < 1000);
  $("brackets").classList.toggle("on", control);
  sky(now);
}

/** Dots behind the wingman, rings where it clicks. */
function sky(now) {
  ink.clearRect(0, 0, view.w, view.h);
  if (p < 0.06) {
    // From the full stop of the headline to the wingman, as on the brand's own cover.
    const f = formation(now);
    const { stop, mark } = place;
    const end = { x: f.wing.x + 45 * f.k, y: f.wing.y + 45 * f.k };
    const a = { x: stop.x + stop.size * 0.05, y: stop.y };
    const c1 = { x: mix(a.x, end.x, 0.34), y: a.y + mark.size * 0.44 };
    const c2 = { x: end.x + mark.size * 0.3, y: end.y + mark.size * 0.4 };
    if (small.matches) {
      // No room below on a phone: the path comes round the other side.
      Object.assign(end, { x: f.wing.x + 57 * f.k, y: f.wing.y + 26 * f.k });
      Object.assign(c1, { x: a.x + mark.size * 0.42, y: a.y });
      Object.assign(c2, { x: end.x + mark.size * 0.16, y: end.y - mark.size * 0.22 });
    }
    const far = Math.hypot(end.x - a.x, end.y - a.y) * (small.matches ? 1.15 : 1.5);
    const n = Math.round(far / (small.matches ? 12 : 19));
    ink.fillStyle = "#07090d";
    ink.globalAlpha = 1 - span(p, 0.012, 0.05);
    for (let i = 0; i <= n; i++) {
      const t = i / n;
      const q = 1 - t;
      const x = q ** 3 * a.x + 3 * q * q * t * c1.x + 3 * q * t * t * c2.x + t ** 3 * end.x;
      const y = q ** 3 * a.y + 3 * q * q * t * c1.y + 3 * q * t * t * c2.y + t ** 3 * end.y;
      const r = (small.matches ? 1.8 : 2.8) + stop.size * 0.022 * Math.exp(-i / 1.7);
      ink.beginPath();
      ink.arc(x, y, r, 0, 7);
      ink.fill();
    }
  }
  ink.fillStyle = "#1d5aa6";
  const hand = working(p);
  for (const leg of legs) {
    if (p < leg.from || p > leg.till + 0.05) continue;
    // Nothing over the file it carries.
    const clear = leg === legs[0] ? 200 * place.s : 0;
    const n = Math.round(Math.hypot(leg.b.x - leg.a.x, leg.b.y - leg.a.y) / 15);
    for (let i = 1; i < n; i++) {
      let lo = 0;
      let hi = 1;
      for (let j = 0; j < 10; j++) { const m = (lo + hi) / 2; if (glide(m) < i / n) lo = m; else hi = m; }
      const passed = mix(leg.from, leg.till, lo);
      if (p < passed + 0.002) break;
      const dot = along(leg, i / n);
      if (Math.hypot(dot.x - hand.x, dot.y - hand.y) < clear) break;
      ink.globalAlpha = 1 - span(p, passed + 0.02, passed + 0.045);
      ink.beginPath();
      ink.arc(dot.x + 12, dot.y + 12, 2.6, 0, 7);
      ink.fill();
    }
  }
  const ring = (at, t) => {
    if (t <= 0 || t >= 1) return;
    for (const [color, wide] of [["#07090d", 6], ["#c8ff3d", 3.2]]) {
      ink.globalAlpha = 1 - t * t;
      ink.strokeStyle = color;
      ink.lineWidth = mix(wide, wide * 0.3, t);
      ink.beginPath();
      ink.arc(at.x, at.y, mix(6, 40, settle(t)), 0, 7);
      ink.stroke();
    }
  };
  ring(place.report, span(p, AT.grab - 0.006, AT.grab + 0.03));
  ring(legs[1].b, span(p, AT.to - 0.002, AT.to + 0.034));
  if (answer === "yes") ring(place.send, span(now, answeredAt + 160, answeredAt + 620));
  ink.globalAlpha = 1;
}

/** What the Island says at `p`. */
function tell() {
  const words = [0.05, 0.075, 0.1, 0.13, 0.165];
  document.querySelectorAll(".said span").forEach((el, i) => el.classList.toggle("on", p >= words[i]));
  const hearing = p < 0.2;
  island.classList.toggle("hearing", hearing);
  $("ear").textContent = hearing ? "Listening until you stop talking" : "Planning";
  if (answer) {
    const sending = answer === "yes" && performance.now() - answeredAt < 1250;
    if (sending) { $("step").textContent = "Sending"; $("count").textContent = "4"; }
    return show(sending ? "fly" : "done");
  }
  if (p < 0.03) return show("idle");
  if (p < 0.31) return show("listen");
  if (p >= AT.hold) return show("hold");
  const finding = p < AT.grab + 0.012;
  $("step").textContent = finding ? "Finding the report" : "Writing to Ana";
  $("count").textContent = finding ? "1" : p < AT.to ? "2" : "3";
  show("fly");
}

/** The wingman: in the formation, at work, at your side, or home in the icon. */
function wingman(now, dt, inside) {
  const tile = $("tile").getBoundingClientRect();
  const home = tile.top + tile.height / 2;
  let mode;
  if (inside && p < 0.985 && !(answer && now - answeredAt > (answer === "yes" ? 700 : 0))) mode = "flight";
  else if (now < awayUntil) mode = "away";
  else if (home > view.h * 0.08 && home < view.h * 0.92) mode = "dock";
  else mode = "side";
  if (mode !== wing.mode) {
    wing.mode = mode;
    wing.from = { x: wing.x, y: wing.y, k: wing.k };
    wing.since = now;
    wing.vx = wing.vy = 0;
    $("landing").classList.remove("home");
  }

  let outline = 6;
  let visible = 1;
  if (mode === "flight") {
    const f = formation(now);
    const q = glide(span(p, 0.07, 0.345));
    const to = working(p);
    const pose = p < AT.grab ? { x: mix(f.wing.x, place.report.x, q), y: mix(f.wing.y, place.report.y, q), k: f.k ** (1 - q) * TASK ** q } : { ...to, k: TASK };
    for (const at of [AT.grab, AT.to]) if (Math.abs(p - at) < 0.008) pose.k *= 1 - 0.16 * Math.cos(((p - at) / 0.008) * (Math.PI / 2));
    const b = wing.from ? settle(span(now, wing.since, wing.since + 500)) : 1;
    wing.x = mix(wing.from?.x ?? 0, pose.x, b);
    wing.y = mix(wing.from?.y ?? 0, pose.y, b);
    wing.k = mix(wing.from?.k ?? 0, pose.k, b);
    outline = mix(3, 6, q);
  } else {
    let to;
    if (mode === "dock") {
      const unit = tile.width / 256;
      to = { x: tile.left + (48 + 35 * 1.6) * unit, y: tile.top + (48 + 35 * 1.6) * unit, k: 1.6 * unit };
    } else if (mode === "away" || !(pointer.known && mouse.matches)) {
      to = { x: view.w / 2, y: 30, k: 0.3 };
      visible = 1 - span(now, wing.since + 200, wing.since + 480);
    } else {
      to = { x: pointer.x + 28 * SIDE + 2, y: pointer.y + 28 * SIDE + 2, k: SIDE };
    }
    const steps = Math.max(1, Math.round(dt / 0.008));
    for (let i = 0; i < steps; i++) {
      const h = dt / steps;
      wing.vx += ((to.x - wing.x) * 150 - wing.vx * 21) * h;
      wing.vy += ((to.y - wing.y) * 150 - wing.vy * 21) * h;
      wing.x += wing.vx * h;
      wing.y += wing.vy * h;
    }
    wing.k = mix(wing.k, to.k, 1 - Math.exp(-dt * 9));
    const off = Math.hypot(to.x - wing.x, to.y - wing.y) + Math.hypot(wing.vx, wing.vy) * 0.05;
    if (off > 0.4 || Math.abs(wing.k - to.k) > 0.004 || (visible > 0 && visible < 1)) restless = now + 200;
    if (mode === "dock" && off < 2.5 && Math.abs(wing.k - to.k) < 0.02) {
      $("landing").classList.add("home");
      visible = 0;
    }
  }
  $("wing").style.opacity = visible;
  put($("wing"), wing, outline);
}

function you(now, inside) {
  const el = $("lead");
  const q = glide(span(p, 0.05, 0.28));
  const joined = pointer.known && mouse.matches;
  const f = formation(now);
  const to = joined ? { x: pointer.x, y: pointer.y, k: SIDE } : { ...place.park, k: TASK };
  lead.x = mix(f.lead.x, to.x, q);
  lead.y = mix(f.lead.y, to.y, q);
  lead.k = f.k ** (1 - q) * to.k ** q;
  // On a computer it becomes your own pointer; on a phone it makes room.
  el.style.opacity = !inside || (joined && q >= 1) ? 0 : joined ? 1 : 1 - (small.matches ? span(p, 0.2, 0.27) : span(p, AT.send, AT.hold));
  put(el, lead, mix(3, 6, q));
}

function frame(now) {
  const dt = Math.min(0.05, (now - last) / 1000 || 0.016);
  last = now;
  const box = flight.getBoundingClientRect();
  aim = clamp(-box.top / (box.height - view.h));
  p += (aim - p) * (1 - Math.exp(-dt * 11));
  if (Math.abs(aim - p) < 0.00004) p = aim; else restless = now + 200;
  const inside = box.bottom > view.h * 0.98;

  if (box.bottom > 0) pose(now);
  if (inside) tell(); else show(answer && now - answeredAt < 3200 ? "done" : "nav");
  if (answer && p < AT.send) forget();
  if (p > AT.body) entries.has("task") || note("task", "Put March report.pdf in an email to Ana", "Wingmode");
  if (!inside && p > 0.98 && !answer && !entries.has("answer")) note("answer", "Nobody said yes, so nothing was sent", "Wingmode");
  you(now, inside);
  wingman(now, dt, inside);

  // Rest when nothing moves. The formation at the start never quite does.
  if (p < 0.345 && box.bottom > 0) restless = now + 200;
  if (answer && now - answeredAt < 3400) restless = now + 200;
  if (now < awayUntil) restless = now + 200;
  if (now < restless && !document.hidden) requestAnimationFrame(frame);
  else running = false;
}

function wake() {
  if (!fly || running) return;
  running = true;
  restless = performance.now() + 300;
  last = performance.now();
  requestAnimationFrame(frame);
}

/** Without motion: the question comes up when its email is in view, everything else stands still. */
function stand() {
  const box = stage.getBoundingClientRect();
  const there = box.top < innerHeight * 0.6 && box.bottom > innerHeight * 0.35;
  show(there && !answer ? "hold" : scrollY < 80 ? "idle" : "nav");
}

if (fly) {
  $("slot").append(...$("chip").cloneNode(true).childNodes);
  const start = () => { measure(); wake(); };
  addEventListener("resize", () => { measure(); wake(); });
  addEventListener("scroll", wake, { passive: true });
  document.addEventListener("visibilitychange", wake);
  addEventListener("pointermove", (e) => {
    if (e.pointerType !== "mouse") return;
    pointer.x = e.clientX;
    pointer.y = e.clientY;
    pointer.known = true;
    wake();
  }, { passive: true });
  start();
  document.fonts.ready.then(start);

  // Watch it fly: the page scrolls itself to the question. Touch anything and it is yours again.
  $("watch").addEventListener("click", (e) => {
    e.preventDefault();
    const from = scrollY;
    const till = flight.offsetTop + (flight.offsetHeight - view.h) * (AT.hold + 0.03);
    const begun = performance.now();
    const secs = 13;
    const stop = new AbortController();
    for (const kind of ["wheel", "touchstart", "keydown", "pointerdown"]) addEventListener(kind, () => stop.abort(), { signal: stop.signal, passive: true });
    const step = (now) => {
      if (stop.signal.aborted) return;
      const t = span(now, begun, begun + secs * 1000);
      scrollTo({ top: mix(from, till, t < 0.1 ? t * t * 5 : t - 0.05 + 0.05 * span(t, 0.9, 1)), behavior: "instant" });
      if (t < 1) requestAnimationFrame(step); else stop.abort();
    };
    requestAnimationFrame(step);
  });
} else {
  addEventListener("scroll", stand, { passive: true });
  stand();
}
