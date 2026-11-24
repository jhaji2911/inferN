// inferN site: a live mesh behind the hero, scroll-driven scenes, a mesh
// simulation you can break, rotating use cases and a few tactile touches.
// No dependencies.
(() => {
  const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const pick = (list) => list[(Math.random() * list.length) | 0];

  // ---- hero: devices passing work, one occasionally dropping out ----------
  const canvas = document.getElementById("mesh");
  const ctx = canvas.getContext("2d");
  let W = 0, H = 0, dpr = 1, nodes = [], pulses = [], mouse = { x: -999, y: -999 };
  const LABELS = ["workstation · qwen3 14B", "laptop · llama3.1 8B", "phone · gemma3 1B", "tablet", "mini pc · mistral 7B", "ward tablet", "plant server", "gpu box · qwen3 32B"];

  function setup() {
    dpr = Math.min(devicePixelRatio || 1, 2);
    W = canvas.clientWidth; H = canvas.clientHeight;
    canvas.width = W * dpr; canvas.height = H * dpr;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    const count = Math.round(Math.min(70, (W * H) / 22000));
    nodes = Array.from({ length: count }, (_, i) => ({
      x: Math.random() * W, y: Math.random() * H,
      vx: (Math.random() - 0.5) * 0.25, vy: (Math.random() - 0.5) * 0.25,
      r: i < 8 ? 3.2 : 1.4 + Math.random() * 1.4,
      label: i < 8 ? LABELS[i] : null,
      hue: Math.random() < 0.5 ? "143,179,255" : "94,240,200",
      down: 0,
    }));
    pulses = [];
  }

  const near = (a, b) => Math.hypot(a.x - b.x, a.y - b.y) < 170;
  const neighbours = (a) => nodes.filter((b) => b !== a && !b.down && near(a, b));

  function frame(now) {
    ctx.clearRect(0, 0, W, H);
    for (const n of nodes) {
      n.x += n.vx; n.y += n.vy;
      if (n.x < 0 || n.x > W) n.vx *= -1;
      if (n.y < 0 || n.y > H) n.vy *= -1;
      // The cursor gently pulls nearby devices.
      const dx = mouse.x - n.x, dy = mouse.y - n.y, d = Math.hypot(dx, dy);
      if (d < 220) { n.x += dx * 0.004; n.y += dy * 0.004; }
      if (n.down && now > n.down) n.down = 0;
    }
    // Now and then a labelled device drops out for a few seconds.
    if (Math.random() < 0.004) {
      const n = nodes[(Math.random() * Math.min(8, nodes.length)) | 0];
      if (n && !n.down) n.down = now + 3200;
    }
    for (let i = 0; i < nodes.length; i++) {
      for (let j = i + 1; j < nodes.length; j++) {
        const a = nodes[i], b = nodes[j], d = Math.hypot(a.x - b.x, a.y - b.y);
        if (d < 170) {
          const dead = a.down || b.down;
          ctx.strokeStyle = dead ? `rgba(255,93,108,${(1 - d / 170) * 0.1})` : `rgba(143,179,255,${(1 - d / 170) * 0.22})`;
          ctx.lineWidth = 1;
          ctx.beginPath(); ctx.moveTo(a.x, a.y); ctx.lineTo(b.x, b.y); ctx.stroke();
        }
      }
    }
    // Pulses: a question travelling to a neighbour. If that neighbour drops
    // out mid-flight, the pulse turns amber and heads somewhere else.
    if (Math.random() < 0.18 && pulses.length < 40) {
      const a = pick(nodes);
      const ns = a.down ? [] : neighbours(a);
      if (ns.length) pulses.push({ x: a.x, y: a.y, sx: a.x, sy: a.y, b: pick(ns), t: 0, re: false });
    }
    pulses = pulses.filter((p) => {
      if (p.b.down) {
        const ns = nodes.filter((n) => n !== p.b && !n.down && Math.hypot(n.x - p.x, n.y - p.y) < 200);
        if (!ns.length) return false;
        p.sx = p.x; p.sy = p.y; p.b = pick(ns); p.t = 0; p.re = true;
      }
      p.t += 0.018;
      p.x = p.sx + (p.b.x - p.sx) * p.t; p.y = p.sy + (p.b.y - p.sy) * p.t;
      return p.t < 1;
    });
    for (const p of pulses) {
      const color = p.re ? "255,198,109" : "94,240,200";
      const g = ctx.createRadialGradient(p.x, p.y, 0, p.x, p.y, 12);
      g.addColorStop(0, `rgba(${color},.95)`); g.addColorStop(1, `rgba(${color},0)`);
      ctx.fillStyle = g; ctx.beginPath(); ctx.arc(p.x, p.y, 12, 0, Math.PI * 2); ctx.fill();
    }
    for (const n of nodes) {
      const hue = n.down ? "255,93,108" : n.hue;
      ctx.fillStyle = `rgba(${hue},${n.down ? 0.5 : n.label ? 1 : 0.7})`;
      ctx.shadowColor = `rgba(${hue},.9)`; ctx.shadowBlur = n.label ? 16 : 6;
      ctx.beginPath(); ctx.arc(n.x, n.y, n.r, 0, Math.PI * 2); ctx.fill();
      ctx.shadowBlur = 0;
      if (n.label) {
        ctx.fillStyle = n.down ? "rgba(255,93,108,.6)" : "rgba(200,208,226,.55)";
        ctx.font = "500 11px JetBrains Mono, monospace";
        ctx.fillText(n.down ? `${n.label.split(" · ")[0]} · offline` : n.label, n.x + 8, n.y - 8);
      }
    }
    if (!reduced) requestAnimationFrame(frame);
  }
  setup(); frame(performance.now());
  addEventListener("resize", setup);
  addEventListener("pointermove", (e) => {
    const r = canvas.getBoundingClientRect();
    mouse = { x: e.clientX - r.left, y: e.clientY - r.top };
    document.documentElement.style.setProperty("--mx", `${e.clientX}px`);
    document.documentElement.style.setProperty("--my", `${e.clientY}px`);
  });

  // ---- reveal on scroll -------------------------------------------------------
  const io = new IntersectionObserver((entries) => {
    for (const e of entries) if (e.isIntersecting) { e.target.classList.add("in"); io.unobserve(e.target); }
  }, { threshold: 0.15 });
  document.querySelectorAll(".reveal").forEach((el) => io.observe(el));

  // ---- story: the step in view drives the stage -------------------------------
  const steps = [...document.querySelectorAll(".step")];
  const scenes = [...document.querySelectorAll(".scene")];
  const dots = [...document.querySelectorAll(".stage-dots span")];
  const download = document.querySelector(".bring-card.dl");
  let current = -1, downloadTimer = null;
  function show(i) {
    if (i === current) return;
    current = i;
    steps.forEach((s, k) => s.classList.toggle("active", k === i));
    scenes.forEach((s, k) => s.classList.toggle("on", k === i));
    dots.forEach((d, k) => d.classList.toggle("on", k === i));
    // The tablet with no model finishes its download and joins as a server.
    clearTimeout(downloadTimer);
    download.classList.remove("done");
    if (i === 1) downloadTimer = setTimeout(() => download.classList.add("done"), reduced ? 0 : 3500);
  }
  const stepIo = new IntersectionObserver((entries) => {
    for (const e of entries) if (e.isIntersecting) show(Number(e.target.dataset.scene));
  }, { rootMargin: "-45% 0px -45% 0px" });
  steps.forEach((s) => stepIo.observe(s));
  show(0);

  // ---- playground: a mesh you can break ---------------------------------------
  const svg = document.getElementById("pg");
  const NS = "http://www.w3.org/2000/svg";
  const gLinks = document.getElementById("pg-links");
  const gPackets = document.getElementById("pg-packets");
  const gNodes = document.getElementById("pg-nodes");
  const logEl = document.getElementById("pg-log");
  const addBtn = document.getElementById("pg-add");
  const hint = document.querySelector(".pg-hint");
  const stat = { ok: document.getElementById("st-ok"), re: document.getElementById("st-re"), local: document.getElementById("st-local") };

  const BASE = [
    { name: "Workstation", ico: "🖥️", model: "qwen3 14B", tier: 3, at: [400, 96], tall: [200, 70] },
    { name: "Laptop", ico: "💻", model: "llama3.1 8B", tier: 2, at: [170, 186], tall: [76, 200] },
    { name: "Mini PC", ico: "📦", model: "mistral 7B", tier: 2, at: [630, 196], tall: [324, 200] },
    { name: "Phone", ico: "📱", model: "gemma3 1B", tier: 1, at: [260, 372], tall: [96, 440], asks: true },
    { name: "Ward tablet", ico: "📟", model: null, tier: 0, at: [540, 380], tall: [304, 440], asks: true },
    { name: "Floor kiosk", ico: "🏭", model: null, tier: 0, at: [84, 336], tall: [200, 556], asks: true },
  ];
  const EXTRA = [
    { name: "GPU box", ico: "⚡", model: "qwen3 32B", tier: 4, at: [706, 78], tall: [336, 66] },
    { name: "Nurse station", ico: "🩺", model: "llama3.1 8B", tier: 2, at: [404, 262], tall: [200, 318] },
    { name: "Laptop 2", ico: "💻", model: "phi4 mini", tier: 1, at: [90, 76], tall: [64, 66], asks: true },
  ];

  // Narrow screens get a portrait layout so labels stay readable.
  let sim, tall = false;
  function makeNode(spec, joining) {
    const [x, y] = tall ? spec.tall : spec.at;
    const n = { ...spec, x, y, online: true, load: 0, el: document.createElementNS(NS, "g") };
    n.el.setAttribute("class", `pn${n.model ? " server" : ""}${joining ? " joining" : ""}`);
    n.el.setAttribute("tabindex", "0");
    n.el.setAttribute("role", "button");
    n.el.setAttribute("aria-label", `${n.name}, online. Activate to take it offline.`);
    n.el.innerHTML =
      `<circle class="halo" cx="${n.x}" cy="${n.y}" r="30"/>` +
      `<circle class="body" cx="${n.x}" cy="${n.y}" r="30"/>` +
      `<text class="ico" x="${n.x}" y="${n.y + 1}">${n.ico}</text>` +
      `<text class="name" x="${n.x}" y="${n.y + 50}">${n.name}</text>` +
      `<text class="model" x="${n.x}" y="${n.y + 66}">${n.model || "no model · asks"}</text>`;
    const toggle = () => { sim.touched = true; hint.classList.add("gone"); setOnline(n, !n.online); };
    n.el.addEventListener("click", toggle);
    n.el.addEventListener("keydown", (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); toggle(); } });
    gNodes.appendChild(n.el);
    return n;
  }

  function relink(freshNode) {
    // Each device links to its two nearest neighbours.
    const seen = new Set(), pairs = [];
    for (const a of sim.nodes) {
      const close = sim.nodes.filter((b) => b !== a).sort((p, q) => dist(a, p) - dist(a, q)).slice(0, 2);
      for (const b of close) {
        const key = [a.name, b.name].sort().join("|");
        if (!seen.has(key)) { seen.add(key); pairs.push([a, b]); }
      }
    }
    gLinks.innerHTML = "";
    sim.links = pairs.map(([a, b]) => {
      const l = document.createElementNS(NS, "line");
      l.setAttribute("x1", a.x); l.setAttribute("y1", a.y); l.setAttribute("x2", b.x); l.setAttribute("y2", b.y);
      if (freshNode && (a === freshNode || b === freshNode)) l.classList.add("fresh");
      gLinks.appendChild(l);
      return { a, b, el: l };
    });
    paintLinks();
  }
  const paintLinks = () => sim.links.forEach((l) => l.el.classList.toggle("dead", !l.a.online || !l.b.online));
  const dist = (a, b) => Math.hypot(a.x - b.x, a.y - b.y);

  function reset() {
    tall = svg.clientWidth < 600;
    svg.setAttribute("viewBox", tall ? "0 0 400 630" : "0 0 800 480");
    gNodes.innerHTML = ""; gPackets.innerHTML = ""; logEl.innerHTML = "";
    sim = { nodes: [], links: [], packets: [], jobs: [], waiting: [], clock: 0, nextAsk: 600, nextChaos: 5000, touched: sim ? sim.touched : false, extra: 0, n: { ok: 0, re: 0, local: 0 } };
    sim.nodes = BASE.map((s) => makeNode(s));
    relink();
    addBtn.disabled = false;
    renderStats();
    log("Mesh ready · 3 models across 6 devices", "join");
  }

  function log(text, kind = "") {
    const li = document.createElement("li");
    if (kind) li.className = kind;
    li.textContent = text;
    logEl.prepend(li);
    while (logEl.children.length > 14) logEl.lastChild.remove();
  }
  const renderStats = () => { stat.ok.textContent = sim.n.ok; stat.re.textContent = sim.n.re; stat.local.textContent = sim.n.local; };

  // Most capable first, then least busy, then nearest.
  function bestFor(src, except) {
    return sim.nodes
      .filter((n) => n.online && n.model && n !== src && n !== except)
      .map((n) => ({ n, score: n.tier * 10 - n.load * 6 - dist(src, n) / 120 }))
      .sort((a, b) => b.score - a.score)[0]?.n;
  }

  function send(req, from, to, kind) {
    const el = document.createElementNS(NS, "circle");
    el.setAttribute("r", kind === "a" ? 5 : 6);
    el.setAttribute("class", `pk ${kind}`);
    el.setAttribute("fill", kind === "a" ? "#5ef0c8" : kind === "r" ? "#ffc66d" : "#8fb3ff");
    el.setAttribute("filter", "url(#pg-glow)");
    gPackets.appendChild(el);
    sim.packets.push({ req, x0: from.x, y0: from.y, to, kind, t: 0, len: Math.max(60, Math.hypot(to.x - from.x, to.y - from.y)), el });
  }

  function ask(src) {
    const req = { src, born: sim.clock };
    dispatch(req);
  }

  function dispatch(req, fromPoint, rerouted) {
    const target = bestFor(req.src, req.failed);
    if (target) {
      if (rerouted) log(`↻ rerouting ${req.src.name}'s question to ${target.name}`, "warn");
      send(req, fromPoint || req.src, target, rerouted ? "r" : "q");
      return;
    }
    if (req.src.model) {
      // Nothing else is left: answer with the device's own model.
      if (rerouted) log(`${req.src.name} falls back to its own ${req.src.model}`, "warn");
      serve(req, req.src, true);
      return;
    }
    if (!sim.waiting.includes(req)) {
      sim.waiting.push(req);
      log(`${req.src.name} is waiting for a model to come back`, "warn");
    }
  }

  function serve(req, node, local) {
    node.load++;
    node.el.classList.add("busy");
    sim.jobs.push({ req, node, local, done: sim.clock + 500 + Math.random() * 700 + (4 - Math.min(node.tier, 3)) * 120 });
  }

  function setOnline(n, online) {
    if (n.online === online) return;
    n.online = online;
    n.el.classList.toggle("off", !online);
    n.el.setAttribute("aria-label", `${n.name}, ${online ? "online" : "offline"}. Activate to ${online ? "take it offline" : "bring it back"}.`);
    paintLinks();
    if (!online) {
      log(`✕ ${n.name} went offline${n.model ? " · no new work sent to it" : ""}`, "bad");
      n.load = 0; n.el.classList.remove("busy");
      // Questions on their way to it, or being answered by it, move on.
      for (const p of [...sim.packets]) {
        if (p.to === n && p.kind !== "a") {
          const pos = packetPos(p);
          dropPacket(p);
          p.req.failed = n; sim.n.re++;
          dispatch(p.req, pos, true);
        } else if (p.kind === "a" && p.to === n) dropPacket(p);
      }
      for (const j of [...sim.jobs]) {
        if (j.node !== n) continue;
        sim.jobs.splice(sim.jobs.indexOf(j), 1);
        if (j.req.src === n) continue;
        j.req.failed = n; sim.n.re++;
        dispatch(j.req, n, true);
      }
      sim.waiting = sim.waiting.filter((r) => r.src !== n);
      renderStats();
    } else {
      log(`✓ ${n.name} is back${n.model ? ", taking work again" : ""}`, "good");
    }
  }

  const packetPos = (p) => {
    const k = Math.min(1, p.t);
    return { x: p.x0 + (p.to.x - p.x0) * k, y: p.y0 + (p.to.y - p.y0) * k };
  };
  function dropPacket(p) { p.el.remove(); sim.packets.splice(sim.packets.indexOf(p), 1); }

  function step(dt) {
    sim.clock += dt;

    // New questions from devices that ask.
    if (sim.clock > sim.nextAsk) {
      sim.nextAsk = sim.clock + 650 + Math.random() * 600;
      const askers = sim.nodes.filter((n) => n.online && n.asks);
      const inFlight = sim.packets.filter((p) => p.kind !== "a").length + sim.jobs.length;
      if (askers.length && inFlight < 6) ask(pick(askers));
    }

    // Until someone clicks, the simulation breaks itself now and then.
    if (!sim.touched && sim.clock > sim.nextChaos) {
      sim.nextChaos = sim.clock + 9000;
      const servers = sim.nodes.filter((n) => n.online && n.model && !n.asks);
      if (servers.length > 1) {
        const victim = servers.sort((a, b) => b.tier - a.tier)[Math.random() < 0.6 ? 0 : 1];
        setOnline(victim, false);
        sim.revive = { node: victim, at: sim.clock + 4500 };
      }
    }
    if (sim.revive && sim.clock > sim.revive.at) { setOnline(sim.revive.node, true); sim.revive = null; }

    // Anyone waiting gets another try.
    if (sim.waiting.length && bestFor(sim.waiting[0].src)) {
      const ready = sim.waiting.splice(0);
      for (const r of ready) { r.failed = null; dispatch(r); }
    }

    for (const p of [...sim.packets]) {
      p.t += (dt * 0.42) / p.len;
      const pos = packetPos(p);
      p.el.setAttribute("cx", pos.x); p.el.setAttribute("cy", pos.y);
      if (p.t < 1) continue;
      dropPacket(p);
      if (p.kind === "a") {
        sim.n.ok++;
        log(`${p.req.src.name} ← ${p.req.by.name} · ${p.req.by.model} · ${((sim.clock - p.req.born) / 1000).toFixed(1)} s`, "good");
        renderStats();
      } else {
        serve(p.req, p.to, false);
      }
    }

    for (const j of [...sim.jobs]) {
      if (sim.clock < j.done) continue;
      sim.jobs.splice(sim.jobs.indexOf(j), 1);
      j.node.load = Math.max(0, j.node.load - 1);
      if (!sim.jobs.some((o) => o.node === j.node)) j.node.el.classList.remove("busy");
      if (j.local) {
        sim.n.local++;
        log(`${j.node.name} answered on its own · ${j.node.model}`, "good");
        renderStats();
      } else if (j.req.src.online) {
        j.req.by = j.node;
        send(j.req, j.node, j.req.src, "a");
      }
    }
  }

  addBtn.addEventListener("click", () => {
    const spec = EXTRA[sim.extra++];
    if (!spec) return;
    const n = makeNode(spec, true);
    sim.nodes.push(n);
    relink(n);
    log(`+ ${n.name} joined · ${n.model}`, "join");
    if (sim.extra >= EXTRA.length) addBtn.disabled = true;
  });
  document.getElementById("pg-reset").addEventListener("click", reset);
  addEventListener("resize", () => { if ((svg.clientWidth < 600) !== tall) reset(); });

  const defs = document.createElementNS(NS, "defs");
  defs.innerHTML = '<filter id="pg-glow" x="-200%" y="-200%" width="500%" height="500%"><feGaussianBlur stdDeviation="3.5" result="b"/><feMerge><feMergeNode in="b"/><feMergeNode in="SourceGraphic"/></feMerge></filter>';
  svg.prepend(defs);
  reset();

  // The simulation runs only while it's on screen.
  let pgVisible = false, pgLast = 0;
  function pgFrame(now) {
    if (!pgVisible) return;
    step(Math.min(64, now - (pgLast || now)));
    pgLast = now;
    requestAnimationFrame(pgFrame);
  }
  new IntersectionObserver(([e]) => {
    const was = pgVisible;
    pgVisible = e.isIntersecting;
    if (pgVisible && !was) { pgLast = 0; requestAnimationFrame(pgFrame); }
  }, { threshold: 0.1 }).observe(svg);

  // ---- use cases: tabs that rotate until someone picks one -------------------
  const tabs = [...document.querySelectorAll(".tabs button")];
  const panels = [...document.querySelectorAll(".panel")];
  const temp = document.getElementById("temp");
  const TAB_MS = 9000;
  let tab = 0, tabStart = 0, tabAuto = !reduced, tabsVisible = false, hoverPause = false, tempTimer = null;
  function selectTab(i) {
    tab = i; tabStart = performance.now();
    tabs.forEach((t, k) => { t.setAttribute("aria-selected", String(k === i)); t.style.setProperty("--p", "0%"); });
    panels.forEach((p) => p.classList.remove("on"));
    void panels[i].offsetWidth; // restart the panel's animations
    panels[i].classList.add("on");
    clearInterval(tempTimer);
    if (i === 2 && temp) {
      // Press 4's oil climbs past the manual's limit as the alert goes out.
      let v = 41;
      temp.textContent = v.toFixed(1); temp.style.color = "";
      tempTimer = setInterval(() => {
        v = Math.min(68, v + 1.2);
        temp.textContent = v.toFixed(1);
        temp.style.color = v > 60 ? "var(--red)" : "";
        if (v >= 68) clearInterval(tempTimer);
      }, reduced ? 1 : 85);
    }
  }
  tabs.forEach((t, i) => t.addEventListener("click", () => { tabAuto = false; tabs.forEach((b) => b.style.setProperty("--p", "0%")); selectTab(i); }));
  const panelsEl = document.querySelector(".panels");
  panelsEl.addEventListener("pointerenter", () => { hoverPause = true; });
  panelsEl.addEventListener("pointerleave", () => { hoverPause = false; });
  let lastTabFrame = performance.now();
  function tabFrame(now) {
    const dt = now - lastTabFrame; lastTabFrame = now;
    if (tabAuto && tabsVisible) {
      if (hoverPause) tabStart += dt;
      const p = (now - tabStart) / TAB_MS;
      if (p >= 1) selectTab((tab + 1) % tabs.length);
      else tabs[tab].style.setProperty("--p", `${p * 100}%`);
    }
    requestAnimationFrame(tabFrame);
  }
  new IntersectionObserver(([e]) => {
    const was = tabsVisible;
    tabsVisible = e.isIntersecting;
    if (tabsVisible && !was) selectTab(tab);
  }, { threshold: 0.35 }).observe(panelsEl);
  requestAnimationFrame(tabFrame);

  // ---- automations: chips orbit the hub, staying upright ------------------
  const chips = [...document.querySelectorAll(".chip")];
  function spinChips(now) {
    const t = reduced ? 0 : now / 1000;
    for (const c of chips) {
      const a = ((Number(c.dataset.a) + t * 14 * Number(c.dataset.s)) * Math.PI) / 180;
      const r = Number(c.dataset.r);
      c.style.transform = `translate(calc(-50% + ${Math.cos(a) * r}px), calc(-50% + ${Math.sin(a) * r}px))`;
    }
    if (!reduced) requestAnimationFrame(spinChips);
  }
  requestAnimationFrame(spinChips);

  // ---- count-ups --------------------------------------------------------------
  const countIo = new IntersectionObserver((entries) => {
    for (const e of entries) {
      if (!e.isIntersecting) continue;
      const el = e.target, to = Number(el.dataset.count), suffix = el.dataset.suffix || "";
      const start = performance.now(), dur = reduced ? 1 : 1600;
      const tick = (now) => {
        const p = Math.min(1, (now - start) / dur), eased = 1 - Math.pow(1 - p, 4);
        el.textContent = Math.round(to * eased) + suffix;
        if (p < 1) requestAnimationFrame(tick);
      };
      requestAnimationFrame(tick);
      countIo.unobserve(el);
    }
  }, { threshold: 0.6 });
  document.querySelectorAll("[data-count]").forEach((el) => countIo.observe(el));

  // ---- tilt and spotlight on cards ----------------------------------------
  if (!reduced && matchMedia("(pointer: fine)").matches) {
    document.querySelectorAll(".tilt").forEach((el) => {
      el.addEventListener("pointermove", (e) => {
        const r = el.getBoundingClientRect();
        const px = (e.clientX - r.left) / r.width, py = (e.clientY - r.top) / r.height;
        el.style.transform = `perspective(900px) rotateX(${(0.5 - py) * 6}deg) rotateY(${(px - 0.5) * 8}deg)`;
        el.style.setProperty("--px", `${px * 100}%`);
        el.style.setProperty("--py", `${py * 100}%`);
      });
      el.addEventListener("pointerleave", () => { el.style.transform = ""; });
    });
    // Buttons lean towards the pointer.
    document.querySelectorAll(".magnetic").forEach((el) => {
      el.addEventListener("pointermove", (e) => {
        const r = el.getBoundingClientRect();
        el.style.transform = `translate(${(e.clientX - r.left - r.width / 2) * 0.18}px, ${(e.clientY - r.top - r.height / 2) * 0.3}px)`;
      });
      el.addEventListener("pointerleave", () => { el.style.transform = ""; });
    });
  }
})();
