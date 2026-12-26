/* OctopAI v2.0.0 — Interactive Documentation SPA Controller
 * Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) | License: Apache-2.0
 * Strict CSP: zero inline scripts, zero raw HTML sinks, zero external CDNs.
 * All dynamic DOM and SVG nodes use createElement / createElementNS / textContent.
 */
(() => {
  "use strict";

  const DATA = window.OCTOPAI_DOCS_DATA;
  if (!DATA) return;

  const SVG_NS = "http://www.w3.org/2000/svg";
  const THEME_KEY = "octopai_docs_theme";
  const motionQuery = window.matchMedia ? window.matchMedia("(prefers-reduced-motion: reduce)") : null;
  let REDUCED_MOTION = Boolean(motionQuery && motionQuery.matches);
  const utf8 = new TextEncoder();

  // ---------- Offline file:// handling for "Open Studio" ----------
  const openStudioLink = document.getElementById("open-studio-link");
  if (openStudioLink && window.location && window.location.protocol === "file:") {
    openStudioLink.setAttribute("href", "http://127.0.0.1:8080/");
    openStudioLink.setAttribute("title", "Start octopai-node locally to open Studio at http://127.0.0.1:8080/");
  }

  // ---------- Safe DOM & SVG helpers ----------
  function el(tag, attrs, children) {
    const node = document.createElement(tag);
    if (attrs) {
      for (const [k, v] of Object.entries(attrs)) {
        if (v === null || v === undefined || v === false) continue;
        if (k === "class") node.className = v;
        else if (k === "text") node.textContent = String(v);
        else if (v === true) node.setAttribute(k, "");
        else node.setAttribute(k, String(v));
      }
    }
    if (children) {
      for (const ch of children) {
        if (ch === null || ch === undefined) continue;
        node.appendChild(typeof ch === "string" ? document.createTextNode(ch) : ch);
      }
    }
    return node;
  }

  function svgEl(tag, attrs, children) {
    const node = document.createElementNS(SVG_NS, tag);
    if (attrs) {
      for (const [k, v] of Object.entries(attrs)) {
        if (v === null || v === undefined) continue;
        if (k === "text") node.textContent = String(v);
        else node.setAttribute(k, String(v));
      }
    }
    if (children) {
      for (const ch of children) {
        if (ch) node.appendChild(ch);
      }
    }
    return node;
  }

  function fmtInt(n) {
    return Number(n).toLocaleString("en-US");
  }

  function fmtKex(ukex) {
    const whole = Math.floor(ukex / 1000000);
    const frac = String(Math.abs(ukex % 1000000)).padStart(6, "0");
    return `${fmtInt(whole)}.${frac} KEX`;
  }

  function copyText(text, btn) {
    const prev = btn.textContent;
    const done = (msg) => {
      btn.textContent = msg;
      window.setTimeout(() => {
        btn.textContent = prev;
      }, 1400);
    };
    if (navigator.clipboard && navigator.clipboard.writeText) {
      navigator.clipboard.writeText(text).then(() => done("Copied ✓"), () => done("Select manually"));
    } else {
      done("Select manually");
    }
  }

  function makeCodeBlock(label, codeStr) {
    const codeNode = el("code", { text: codeStr });
    const btn = el("button", { type: "button", class: "copy-btn", text: "Copy" });
    btn.addEventListener("click", () => copyText(codeStr, btn));
    return el("div", { class: "code-wrap" }, [
      el("div", { class: "code-head" }, [el("span", { text: label }), btn]),
      el("pre", null, [codeNode])
    ]);
  }

  function makeReadout(label, displayText) {
    return el("div", { class: "readout" }, [
      el("span", { text: label }),
      el("strong", { text: displayText })
    ]);
  }

  // ---------- Initialize range inputs from data-init ----------
  document.querySelectorAll("input[data-init]").forEach((inp) => {
    inp.value = inp.dataset.init;
  });

  // ---------- Theme (Pelagic Twilight / Alabaster Reef) ----------
  const themeBtn = document.getElementById("theme-toggle");
  const themeIcon = document.getElementById("theme-icon");
  const themeLabel = document.getElementById("theme-label");

  function applyTheme(mode) {
    const next = mode === "light" ? "light" : "dark";
    document.documentElement.setAttribute("data-theme", next);
    if (themeBtn) themeBtn.setAttribute("aria-pressed", String(next === "light"));
    if (themeIcon) themeIcon.textContent = next === "dark" ? "☀️" : "🌙";
    if (themeLabel) themeLabel.textContent = next === "dark" ? "Alabaster Reef" : "Pelagic Twilight";
    try {
      window.localStorage.setItem(THEME_KEY, next);
    } catch (_) {
      // Ignore storage errors in restricted browsing modes.
    }
  }

  (() => {
    let saved = null;
    try {
      saved = window.localStorage.getItem(THEME_KEY);
    } catch (_) {
      saved = null;
    }
    if (saved === "light" || saved === "dark") {
      applyTheme(saved);
    } else if (window.matchMedia && window.matchMedia("(prefers-color-scheme: light)").matches) {
      applyTheme("light");
    } else {
      applyTheme("dark");
    }
  })();

  if (themeBtn) {
    themeBtn.addEventListener("click", () => {
      const cur = document.documentElement.getAttribute("data-theme");
      applyTheme(cur === "dark" ? "light" : "dark");
    });
  }

  // ---------- Reading progress & mobile nav ----------
  const progressFill = document.getElementById("reading-progress");
  function updateProgress() {
    if (!progressFill) return;
    const doc = document.documentElement;
    const maxScroll = doc.scrollHeight - window.innerHeight;
    const frac = maxScroll > 0 ? Math.min(1, Math.max(0, window.scrollY / maxScroll)) : 0;
    progressFill.style.transform = `scaleX(${frac.toFixed(4)})`;
  }
  window.addEventListener("scroll", updateProgress, { passive: true });
  window.addEventListener("resize", updateProgress, { passive: true });
  updateProgress();

  const navToggle = document.getElementById("nav-toggle");
  const rail = document.getElementById("doc-rail");
  if (navToggle && rail) {
    navToggle.addEventListener("click", () => {
      const open = rail.classList.toggle("is-open");
      navToggle.setAttribute("aria-expanded", String(open));
    });
  }

  // ---------- Accordions & global expand/collapse ----------
  function getSecTrigger(sec) {
    return sec?.querySelector(":scope > .sec-heading > .sec-trigger") || sec?.querySelector(":scope > .sec-trigger");
  }

  function setAccOpen(container, trigger, open) {
    container.classList.toggle("is-open", open);
    if (trigger) trigger.setAttribute("aria-expanded", String(open));
  }

  document.querySelectorAll(".doc-section .sec-trigger").forEach((btn) => {
    btn.addEventListener("click", () => {
      const sec = btn.closest(".doc-section");
      if (sec) setAccOpen(sec, btn, !sec.classList.contains("is-open"));
    });
  });

  document.querySelectorAll(".sub-acc > .sub-trigger").forEach((btn) => {
    btn.addEventListener("click", () => {
      const box = btn.parentElement;
      setAccOpen(box, btn, !box.classList.contains("is-open"));
    });
  });

  document.getElementById("expand-all-btn")?.addEventListener("click", () => {
    document.querySelectorAll(".doc-section").forEach((s) => setAccOpen(s, getSecTrigger(s), true));
    document.querySelectorAll(".sub-acc").forEach((s) => setAccOpen(s, s.querySelector(":scope > .sub-trigger"), true));
  });

  document.getElementById("collapse-all-btn")?.addEventListener("click", () => {
    document.querySelectorAll(".doc-section").forEach((s) => setAccOpen(s, getSecTrigger(s), false));
    document.querySelectorAll(".sub-acc").forEach((s) => setAccOpen(s, s.querySelector(":scope > .sub-trigger"), false));
  });

  // Static copy buttons
  document.querySelectorAll(".copy-btn[data-copy-target]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const target = document.getElementById(btn.dataset.copyTarget);
      if (target) copyText(target.textContent || "", btn);
    });
  });

  // ---------- Scroll-spy ----------
  const railLinks = Array.from(document.querySelectorAll(".rail-link[data-nav]"));
  const spyTargets = railLinks.map((a) => document.getElementById(a.dataset.nav)).filter(Boolean);
  if ("IntersectionObserver" in window) {
    const obs = new IntersectionObserver((entries) => {
      for (const entry of entries) {
        if (entry.isIntersecting) {
          railLinks.forEach((a) => a.classList.toggle("is-active", a.dataset.nav === entry.target.id));
        }
      }
    }, { rootMargin: "-20% 0px -65% 0px", threshold: 0.01 });
    spyTargets.forEach((t) => obs.observe(t));
  }

  railLinks.forEach((a) => {
    a.addEventListener("click", () => {
      const sec = document.getElementById(a.dataset.nav);
      if (sec && sec.classList.contains("doc-section") && !sec.classList.contains("is-open")) {
        setAccOpen(sec, getSecTrigger(sec), true);
      }
      if (rail && rail.classList.contains("is-open")) {
        rail.classList.remove("is-open");
        navToggle?.setAttribute("aria-expanded", "false");
      }
    });
  });

  // ---------- Live Node Status (/api/v1/status) ----------
  const liveDot = document.getElementById("live-dot");
  const liveHeadline = document.getElementById("live-headline");
  const liveOffline = document.getElementById("live-offline-note");
  const liveGrid = document.getElementById("live-grid");

  function showOffline(reason) {
    if (!liveDot || !liveHeadline || !liveOffline || !liveGrid) return;
    liveDot.className = "live-dot";
    liveHeadline.textContent = "Live Node Telemetry · Standalone";
    liveOffline.textContent = reason || "Offline — open from a running OctopAI node for live metrics";
    liveOffline.hidden = false;
    liveGrid.hidden = true;
  }

  async function refreshLiveNode() {
    const proto = window.location.protocol;
    if (proto !== "http:" && proto !== "https:") {
      showOffline("Offline — open from a running OctopAI node for live metrics");
      return;
    }
    if (liveHeadline) liveHeadline.textContent = "Checking /api/v1/status…";
    try {
      const ctrl = typeof AbortController !== "undefined" ? new AbortController() : null;
      const timer = ctrl ? window.setTimeout(() => ctrl.abort(), 3500) : null;
      const resp = await fetch("/api/v1/status", {
        headers: { Accept: "application/json" },
        cache: "no-store",
        signal: ctrl ? ctrl.signal : undefined
      });
      if (timer) window.clearTimeout(timer);
      if (!resp.ok) {
        showOffline("Offline — open from a running OctopAI node for live metrics");
        return;
      }
      const d = await resp.json();
      if (!d || typeof d.node_id !== "string") {
        showOffline("Offline — open from a running OctopAI node for live metrics");
        return;
      }
      liveOffline.hidden = true;
      liveGrid.hidden = false;
      const healthy = Number(d.arms_healthy ?? 0);
      const armsAll = Number(d.arms_total ?? 0);
      const quorumReq = Number(d.bft_quorum_size ?? 6);
      const okQuorum = healthy >= quorumReq && d.ledger_balanced === true;
      liveDot.className = okQuorum ? "live-dot is-online" : "live-dot is-warn";
      liveHeadline.textContent = `Connected to ${d.node_id} (${d.fabric_name || "fabric"}) · v${d.version || "2.0.0"} · ${d.tls_enabled ? "TLS 1.3 / 1.2" : "HTTP"}`;

      const nId = document.getElementById("live-node-id");
      const nArms = document.getElementById("live-arms");
      const nBft = document.getElementById("live-bft");
      const nLed = document.getElementById("live-ledger");
      const nTasks = document.getElementById("live-tasks");
      const nLat = document.getElementById("live-latency");

      if (nId) nId.textContent = d.node_id;
      if (nArms) {
        nArms.textContent = `${healthy} / ${armsAll}`;
        nArms.className = "live-num " + (healthy >= quorumReq ? "tone-good" : "tone-bad");
      }
      if (nBft) nBft.textContent = `#${fmtInt(d.bft_height ?? 0)}`;
      if (nLed) {
        nLed.textContent = d.ledger_balanced ? `Balanced (${fmtInt(d.ledger_entries ?? 0)})` : "Mismatch";
        nLed.className = "live-num " + (d.ledger_balanced ? "tone-good" : "tone-bad");
      }
      if (nTasks) nTasks.textContent = fmtInt(d.tasks_total ?? 0);
      if (nLat) {
        const lat = d.latency_ms;
        if (!lat || !lat.samples || lat.p50 === null || lat.p50 === undefined) {
          nLat.textContent = "No runs yet";
          nLat.className = "live-num";
        } else {
          const med = Number(lat.p50);
          const bud = Number(lat.budget_ms || 300);
          nLat.textContent = `${med.toFixed(1)} ms`;
          nLat.className = "live-num " + (med <= bud ? "tone-good" : "tone-warn");
        }
      }
    } catch (_) {
      showOffline("Offline — open from a running OctopAI node for live metrics");
    }
  }

  document.getElementById("live-refresh-btn")?.addEventListener("click", refreshLiveNode);
  refreshLiveNode();

  // ---------- Quickstart & Install tabs ----------
  const qsCode = document.getElementById("qs-code");
  const qsLang = document.getElementById("qs-lang");
  function setQuickstart(key) {
    if (qsCode) qsCode.textContent = DATA.QUICKSTART[key] || "";
    if (qsLang) qsLang.textContent = `bash · ${key}`;
    document.querySelectorAll("[data-qs]").forEach((b) => {
      const on = b.dataset.qs === key;
      b.classList.toggle("is-active", on);
      b.setAttribute("aria-selected", String(on));
    });
  }
  document.querySelectorAll("[data-qs]").forEach((b) => b.addEventListener("click", () => setQuickstart(b.dataset.qs)));
  setQuickstart("cargo");

  const instTitle = document.getElementById("inst-title");
  const instNote = document.getElementById("inst-note");
  const instCode = document.getElementById("inst-code");
  function setInstallTab(key) {
    const item = DATA.INSTALL_TABS[key];
    if (!item) return;
    if (instTitle) instTitle.textContent = item.title;
    if (instNote) instNote.textContent = item.note;
    if (instCode) instCode.textContent = item.code;
    document.querySelectorAll("[data-inst]").forEach((b) => {
      const on = b.dataset.inst === key;
      b.classList.toggle("is-active", on);
      b.setAttribute("aria-selected", String(on));
    });
  }
  document.querySelectorAll("[data-inst]").forEach((b) => b.addEventListener("click", () => setInstallTab(b.dataset.inst)));
  setInstallTab("source");

  // ---------- 8-Arm Showcase & Studio Views ----------
  const armGrid = document.getElementById("arm-grid");
  const armDetail = document.getElementById("arm-detail");

  function selectArm(armId) {
    const arm = DATA.ARMS.find((a) => a.id === armId) || DATA.ARMS[0];
    armGrid?.querySelectorAll(".arm-btn").forEach((b) => {
      const on = b.dataset.armId === arm.id;
      b.classList.toggle("is-active", on);
      b.setAttribute("aria-selected", String(on));
    });
    if (!armDetail) return;
    const capTags = arm.caps.map((c) => el("span", { class: "tag", text: c }));
    const metaTags = [
      el("span", { class: "tag tag-indigo", text: `tier: ${arm.tier}` }),
      el("span", { class: "tag tag-get", text: `role: ${arm.role}` }),
      el("span", { class: "tag tag-impl", text: `${fmtInt(arm.baseCostUkex)} ukex base` }),
      el("span", { class: "tag", text: `${arm.wallet} · 25 KEX / 10 KEX stake` })
    ];
    armDetail.replaceChildren(
      el("img", { class: "arm-detail-img", src: arm.svg, alt: `${arm.name} arm icon` }),
      el("div", null, [
        el("h4", { text: `${arm.emoji} ${arm.name} (${arm.id}) — ${arm.specialty}` }),
        el("p", { class: "panel-sub", text: arm.summary }),
        el("div", { class: "tag-row" }, metaTags),
        el("div", { class: "tag-row" }, capTags)
      ])
    );
  }

  if (armGrid) {
    DATA.ARMS.forEach((arm) => {
      const btn = el("button", {
        type: "button",
        class: "arm-btn",
        role: "tab",
        "aria-selected": "false",
        "data-arm-id": arm.id
      }, [
        el("img", { class: "arm-avatar", src: arm.svg, alt: "" }),
        el("div", null, [
          el("strong", { text: `${arm.emoji} ${arm.name}` }),
          el("span", { text: arm.specialty })
        ])
      ]);
      btn.addEventListener("click", () => selectArm(arm.id));
      armGrid.appendChild(btn);
    });
    selectArm("arm-coral");
  }

  const studioGrid = document.getElementById("studio-views-grid");
  if (studioGrid) {
    DATA.STUDIO_VIEWS.forEach((v) => {
      studioGrid.appendChild(el("div", { class: "mini-card" }, [
        el("h4", null, [
          el("span", { text: `${v.num} · ${v.name}` }),
          el("span", { class: "tag", text: v.role })
        ]),
        el("p", { text: v.desc })
      ]));
    });
  }

  const crateMini = document.getElementById("crate-mini-grid");
  if (crateMini) {
    DATA.CRATES.forEach((c) => {
      crateMini.appendChild(el("div", { class: "mini-card" }, [
        el("h4", null, [
          el("span", { class: "mono", text: c.name }),
          el("span", { class: "tag", text: c.tier })
        ]),
        el("p", { text: c.summary })
      ]));
    });
  }

  // ---------- 4A: Animated 5-Tier Isometric Stack ----------
  const tierSvg = document.getElementById("tier-svg");
  const tierInspector = document.getElementById("tier-inspector");
  let activeTier = 5;

  function renderTierInspector(num) {
    const t = DATA.TIERS.find((x) => x.num === num) || DATA.TIERS[0];
    if (!tierInspector) return;
    tierInspector.replaceChildren(
      el("div", { class: "tag-row" }, [
        el("span", { class: "tag tag-indigo", text: `Tier ${t.num}` }),
        el("span", { class: "tag tag-impl", text: t.state })
      ]),
      el("h4", { text: t.title }),
      el("div", { class: "kv-line" }, [el("strong", { text: "Blueprint v1 (Mar 2026)" }), t.blueprint]),
      el("div", { class: "kv-line" }, [el("strong", { text: "OctopAI v2.0.0 (Dec 2026)" }), t.current]),
      el("div", { class: "kv-line" }, [el("strong", { text: "Workspace Scope" }), t.crates.join(" · ")]),
      el("div", { class: "callout", text: t.note })
    );
  }

  function buildTierSvg() {
    if (!tierSvg) return;
    tierSvg.replaceChildren();
    // Vertical flowing signal rails linking all 5 isometric slabs
    const rails = [
      { x: 112, y1: 88, y2: 364, dir: "down", col: "#22D3EE" },
      { x: 428, y1: 364, y2: 88, dir: "up", col: "#F06449" },
      { x: 270, y1: 120, y2: 392, dir: "down", col: "#F59E0B" }
    ];
    rails.forEach((r, idx) => {
      const pathD = `M ${r.x} ${r.y1} L ${r.x} ${r.y2}`;
      tierSvg.appendChild(svgEl("path", {
        d: pathD,
        stroke: r.col,
        "stroke-width": "1.6",
        "stroke-opacity": "0.45",
        fill: "none",
        class: "flow-dash"
      }));
      if (!REDUCED_MOTION) {
        const bead = svgEl("circle", { r: "4", fill: r.col });
        bead.appendChild(svgEl("animateMotion", {
          dur: `${2.6 + idx * 0.5}s`,
          repeatCount: "indefinite",
          path: pathD
        }));
        tierSvg.appendChild(bead);
      }
    });

    // Draw bottom-to-top (Tier 1 -> Tier 5) for crisp isometric overlap
    const ordered = [...DATA.TIERS].sort((a, b) => a.num - b.num);
    ordered.forEach((t) => {
      const idxFromTop = 5 - t.num;
      const cy = 78 + idxFromTop * 68;
      const hw = 196;
      const hh = 36;
      const depth = 13;
      const isAct = t.num === activeTier;
      const topPts = `${270},${cy - hh} ${270 + hw},${cy} ${270},${cy + hh} ${270 - hw},${cy}`;
      const leftPts = `${270 - hw},${cy} ${270},${cy + hh} ${270},${cy + hh + depth} ${270 - hw},${cy + depth}`;
      const rightPts = `${270 + hw},${cy} ${270},${cy + hh} ${270},${cy + hh + depth} ${270 + hw},${cy + depth}`;

      const g = svgEl("g", {
        class: isAct ? "tier-plate is-active" : "tier-plate",
        tabindex: "0",
        role: "button",
        "aria-pressed": String(isAct),
        "data-tier": String(t.num),
        "aria-label": `Inspect Tier ${t.num}: ${t.title}`,
        opacity: isAct ? "1" : "0.82"
      }, [
        svgEl("polygon", { points: leftPts, fill: t.color, "fill-opacity": isAct ? "0.42" : "0.2" }),
        svgEl("polygon", { points: rightPts, fill: t.color, "fill-opacity": isAct ? "0.28" : "0.12" }),
        svgEl("polygon", {
          class: "tier-top",
          points: topPts,
          fill: isAct ? t.color : "var(--bg-elev)",
          "fill-opacity": isAct ? "0.26" : "0.92",
          stroke: t.color,
          "stroke-width": isAct ? "2.6" : "1.4"
        }),
        svgEl("text", {
          x: "270",
          y: String(cy - 3),
          "text-anchor": "middle",
          fill: "var(--ink)",
          "font-size": "13.5",
          "font-weight": "700",
          text: `Tier ${t.num} · ${t.title}`
        }),
        svgEl("text", {
          x: "270",
          y: String(cy + 14),
          "text-anchor": "middle",
          fill: "var(--ink-muted)",
          "font-size": "10.5",
          "font-family": "JetBrains Mono, ui-monospace, monospace",
          text: t.short
        })
      ]);

      const activate = () => {
        activeTier = t.num;
        buildTierSvg();
        renderTierInspector(t.num);
        tierSvg.querySelector(`[data-tier="${t.num}"]`)?.focus();
      };
      g.addEventListener("click", activate);
      g.addEventListener("keydown", (e) => {
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          activate();
        }
      });
      tierSvg.appendChild(g);
    });
  }

  buildTierSvg();
  renderTierInspector(activeTier);

  // ---------- 4B: 8-Arm BFT Consensus Stepper ----------
  const bftSvg = document.getElementById("bft-svg");
  const bftInspector = document.getElementById("bft-inspector");
  const BFT_PHASES = ["propose", "prevote", "precommit", "finalized"];
  let bftPhase = "propose";
  let bftFaults = 0;
  let bftMode = "equivocate";
  let bftTimer = null;

  // Deterministic fault indices (avoid leader 0 first so users see clean quorum, except 3 faults)
  const FAULT_ORDER = [3, 5, 2];

  function renderBft() {
    if (!bftSvg || !bftInspector) return;
    bftSvg.replaceChildren();
    const faultySet = new Set(FAULT_ORDER.slice(0, bftFaults));
    const n = 8;
    const f = 2;
    const q = 6;
    const honest = n - bftFaults;
    const canCommit = honest >= q;
    const cx = 250;
    const cy = 216;

    // Outer orbit ring
    bftSvg.appendChild(svgEl("circle", {
      cx, cy, r: "150",
      fill: "none",
      stroke: "var(--line-strong)",
      "stroke-dasharray": "3 5"
    }));

    // Center pulse ring
    const centerColor = bftPhase === "finalized" ? (canCommit ? "#10B981" : "var(--rose)") : "#22D3EE";
    bftSvg.appendChild(svgEl("circle", {
      cx, cy, r: "48",
      fill: centerColor,
      "fill-opacity": "0.12",
      stroke: centerColor,
      "stroke-width": "1.6",
      class: "pulse-ring"
    }));

    // Rays from center to each arm
    DATA.ARMS.forEach((arm, idx) => {
      const isFaulty = faultySet.has(idx);
      const isLeader = idx === 0;
      let stroke = "var(--line-strong)";
      let dash = "";
      if (bftPhase === "propose") {
        stroke = isLeader ? "#F06449" : "#22D3EE";
        dash = "flow-dash";
      } else if (isFaulty) {
        stroke = bftMode === "silent" ? "var(--ink-faint)" : "var(--rose)";
        dash = bftMode === "silent" ? "" : "flow-dash";
      } else {
        stroke = bftPhase === "finalized" && canCommit ? "#10B981" : "#22D3EE";
        dash = "flow-dash";
      }
      const pathD = bftPhase === "propose"
        ? `M ${cx} ${cy} L ${arm.x} ${arm.y}`
        : `M ${arm.x} ${arm.y} L ${cx} ${cy}`;

      bftSvg.appendChild(svgEl("path", {
        d: pathD,
        stroke,
        "stroke-width": isFaulty && bftMode === "silent" ? "1" : "2.1",
        "stroke-opacity": isFaulty && bftMode === "silent" ? "0.28" : "0.8",
        "stroke-dasharray": isFaulty && bftMode === "silent" ? "2 6" : null,
        class: dash,
        fill: "none"
      }));

      if (!REDUCED_MOTION && !(isFaulty && bftMode === "silent" && bftPhase !== "propose")) {
        const bead = svgEl("circle", { r: "3.5", fill: stroke });
        bead.appendChild(svgEl("animateMotion", { dur: "1.5s", repeatCount: "indefinite", path: pathD }));
        bftSvg.appendChild(bead);
      }
    });

    // Center hub (Otti mark + phase label)
    bftSvg.appendChild(svgEl("circle", { cx, cy, r: "38", fill: "var(--bg-elev)", stroke: centerColor, "stroke-width": "2" }));
    bftSvg.appendChild(svgEl("image", {
      href: "./assets/brand/svg/logo-mark.svg",
      x: String(cx - 22),
      y: String(cy - 28),
      width: "44",
      height: "44"
    }));
    bftSvg.appendChild(svgEl("text", {
      x: cx,
      y: cy + 28,
      "text-anchor": "middle",
      fill: "var(--ink)",
      "font-size": "9.5",
      "font-weight": "700",
      "font-family": "JetBrains Mono, ui-monospace, monospace",
      text: bftPhase
    }));

    // 8 Arm nodes
    DATA.ARMS.forEach((arm, idx) => {
      const isFaulty = faultySet.has(idx);
      const isLeader = idx === 0;
      const ringCol = isFaulty ? "var(--rose)" : (bftPhase === "finalized" && canCommit ? "#10B981" : arm.accent);
      let badgeTxt = isLeader ? "leader" : "honest";
      if (bftPhase !== "propose" && isFaulty) {
        badgeTxt = bftMode === "equivocate" ? "slashed" : bftMode;
      } else if (bftPhase === "prevote") {
        badgeTxt = "prevote ✓";
      } else if (bftPhase === "precommit") {
        badgeTxt = canCommit ? "precommit ✓" : "no quorum";
      } else if (bftPhase === "finalized") {
        badgeTxt = canCommit ? "QC signed" : "waiting";
      }

      bftSvg.appendChild(svgEl("g", null, [
        svgEl("circle", {
          cx: arm.x,
          cy: arm.y,
          r: "26",
          fill: "var(--bg-elev)",
          stroke: ringCol,
          "stroke-width": isFaulty || isLeader ? "3" : "2"
        }),
        svgEl("text", {
          x: arm.x,
          y: arm.y - 2,
          "text-anchor": "middle",
          "font-size": "15",
          text: arm.emoji
        }),
        svgEl("text", {
          x: arm.x,
          y: arm.y + 13,
          "text-anchor": "middle",
          fill: "var(--ink)",
          "font-size": "9.5",
          "font-weight": "700",
          text: arm.name
        }),
        svgEl("text", {
          x: arm.x,
          y: arm.y + 39,
          "text-anchor": "middle",
          fill: isFaulty ? "var(--rose)" : "var(--ink-muted)",
          "font-size": "9",
          "font-family": "JetBrains Mono, ui-monospace, monospace",
          text: badgeTxt
        })
      ]));
    });

    // Inspector text
    const phaseNotes = {
      propose: "Leader (Coral) broadcasts a BLAKE3-hashed proposal to all 8 validator arms. If a leader is silent or corrupt, OctopAI-BFT rotates view to the next arm.",
      prevote: "Each honest arm verifies the proposal and signs octopai-bft:v1:{height}:{view}:prevote:{block_hash} with its own Ed25519 key.",
      precommit: canCommit
        ? "Once at least 6 valid prevotes arrive, honest arms sign the precommit phase. Conflicting signed votes immediately create an equivocation proof."
        : `Only ${honest} of ${q} required valid prevotes arrived, so honest arms cannot enter precommit (prevote quorum missed).`,
      finalized: canCommit
        ? `Quorum met (${honest} >= ${q}). Block commits with an Ed25519 Quorum Certificate plus a FIPS 204 ML-DSA-65 checkpoint signature.`
        : `Only ${honest} of ${q} required honest signatures received. Round halts safely (quorum_failed) — zero untrusted state is committed.`
    };

    const slashedUkex = bftMode === "equivocate" ? bftFaults * 2000000 : 0;
    const verdict = el("div", {
      class: `verdict-line ${canCommit ? "verdict-ok" : "verdict-bad"}`,
      text: canCommit
        ? `Safe to finalize: ${honest} / ${n} honest (need ${q})`
        : `Halted safely (quorum_failed): ${honest} / ${n} honest (need ${q})`
    });

    bftInspector.replaceChildren(
      el("h4", { text: `Phase: ${bftPhase.charAt(0).toUpperCase() + bftPhase.slice(1)}` }),
      el("p", { class: "panel-sub", text: phaseNotes[bftPhase] }),
      verdict,
      el("div", { class: "readout-row" }, [
        makeReadout("Validators (n)", String(n)),
        makeReadout("Max faults (f)", String(f)),
        makeReadout("Quorum (q)", String(q)),
        makeReadout("Slashed (KEX)", slashedUkex > 0 ? `${(slashedUkex / 1000000).toFixed(2)} KEX` : "0.00 KEX")
      ]),
      el("p", {
        class: "formula-note",
        text: bftMode === "equivocate" && bftFaults > 0
          ? `${bftFaults} equivocating arm(s) quarantined; 2.00 KEX each sent to acct:slash-pool.`
          : "Min overlap of any two quorums of 6: 6 + 6 − 8 = 4 (at least 2 honest)."
      })
    );
  }

  document.querySelectorAll("[data-bft-phase]").forEach((b) => {
    b.addEventListener("click", () => {
      bftPhase = b.dataset.bftPhase;
      document.querySelectorAll("[data-bft-phase]").forEach((x) => x.classList.toggle("is-active", x === b));
      renderBft();
    });
  });

  document.querySelectorAll("[data-bft-faults]").forEach((b) => {
    b.addEventListener("click", () => {
      bftFaults = Number(b.dataset.bftFaults);
      document.querySelectorAll("[data-bft-faults]").forEach((x) => x.classList.toggle("is-active", x === b));
      renderBft();
    });
  });

  document.querySelectorAll("[data-bft-mode]").forEach((b) => {
    b.addEventListener("click", () => {
      bftMode = b.dataset.bftMode;
      document.querySelectorAll("[data-bft-mode]").forEach((x) => x.classList.toggle("is-active", x === b));
      renderBft();
    });
  });

  const bftAutoBtn = document.getElementById("bft-auto-btn");
  bftAutoBtn?.addEventListener("click", () => {
    if (bftTimer) {
      window.clearInterval(bftTimer);
      bftTimer = null;
      bftAutoBtn.textContent = "▶ Auto-Step";
      return;
    }
    bftAutoBtn.textContent = "⏸ Pause";
    bftTimer = window.setInterval(() => {
      const nextIdx = (BFT_PHASES.indexOf(bftPhase) + 1) % BFT_PHASES.length;
      bftPhase = BFT_PHASES[nextIdx];
      document.querySelectorAll("[data-bft-phase]").forEach((x) => x.classList.toggle("is-active", x.dataset.bftPhase === bftPhase));
      renderBft();
    }, 1500);
  });

  renderBft();

  // ---------- 4C: 300 ms Voice-Loop Stopwatch ----------
  const voiceSvg = document.getElementById("voice-svg");
  const vStt = document.getElementById("v-stt");
  const vRsn = document.getElementById("v-rsn");
  const vTts = document.getElementById("v-tts");
  const vVerdict = document.getElementById("voice-verdict");
  let voiceSweep = 1;
  let voiceRaf = null;

  function renderVoice() {
    if (!voiceSvg || !vStt || !vRsn || !vTts) return;
    const stt = Number(vStt.value);
    const rsn = Number(vRsn.value);
    const tts = Number(vTts.value);
    const sumMs = stt + rsn + tts;
    const budgetMs = 300;
    const dialMax = Math.max(budgetMs, sumMs);

    document.getElementById("v-stt-out").textContent = `${stt} ms`;
    document.getElementById("v-rsn-out").textContent = `${rsn} ms`;
    document.getElementById("v-tts-out").textContent = `${tts} ms`;

    const within = sumMs <= budgetMs;
    if (vVerdict) {
      vVerdict.className = `verdict-line ${within ? "verdict-ok" : "verdict-bad"}`;
      vVerdict.textContent = within
        ? `${sumMs} ms combined · ${budgetMs - sumMs} ms headroom inside 300 ms design budget`
        : `${sumMs} ms combined · ${sumMs - budgetMs} ms over the 300 ms design budget`;
    }

    voiceSvg.replaceChildren();
    const cx = 122;
    const cy = 128;
    const r = 78;
    const circ = 2 * Math.PI * r; // 490.09

    // Stopwatch crown
    voiceSvg.appendChild(svgEl("rect", { x: cx - 10, y: 24, width: 20, height: 12, rx: 3, fill: "var(--ink-faint)" }));
    voiceSvg.appendChild(svgEl("circle", { cx, cy, r: r + 14, fill: "var(--bg-elev)", stroke: "var(--line-strong)", "stroke-width": "2" }));
    voiceSvg.appendChild(svgEl("circle", { cx, cy, r, fill: "none", stroke: "var(--line)", "stroke-width": "14" }));

    // 3 arcs via stroke-dasharray + rotate(-90) (zero trig calls)
    const segs = [
      { label: "STT", ms: stt, col: "#06B6D4" },
      { label: "Reason", ms: rsn, col: "#10B981" },
      { label: "TTS", ms: tts, col: "#F06449" }
    ];
    let offsetFrac = 0;
    segs.forEach((s) => {
      const frac = (s.ms / dialMax) * voiceSweep;
      const len = Math.max(0, frac * circ);
      const rot = -90 + offsetFrac * 360;
      voiceSvg.appendChild(svgEl("circle", {
        cx, cy, r,
        fill: "none",
        stroke: s.col,
        "stroke-width": "14",
        "stroke-dasharray": `${len.toFixed(2)} ${circ.toFixed(2)}`,
        transform: `rotate(${rot.toFixed(2)} ${cx} ${cy})`
      }));
      offsetFrac += frac;
    });

    // Rotating needle
    const needleDeg = (sumMs / dialMax) * 360 * voiceSweep;
    voiceSvg.appendChild(svgEl("line", {
      x1: cx, y1: cy, x2: cx, y2: cy - 60,
      stroke: "var(--ink)",
      "stroke-width": "2.4",
      "stroke-linecap": "round",
      transform: `rotate(${needleDeg.toFixed(2)} ${cx} ${cy})`
    }));
    voiceSvg.appendChild(svgEl("circle", { cx, cy, r: "5", fill: "#F06449" }));
    voiceSvg.appendChild(svgEl("text", {
      x: cx, y: cy + 28,
      "text-anchor": "middle",
      fill: "var(--ink)",
      "font-size": "16",
      "font-weight": "800",
      "font-family": "JetBrains Mono, ui-monospace, monospace",
      text: `${Math.round(sumMs * voiceSweep)} ms`
    }));
    voiceSvg.appendChild(svgEl("text", {
      x: cx, y: cy + 43,
      "text-anchor": "middle",
      fill: "var(--ink-faint)",
      "font-size": "9.5",
      text: "design budget"
    }));

    // Stacked timeline on right
    const bx = 240;
    const bw = 252;
    const barScale = Math.max(360, sumMs);
    voiceSvg.appendChild(svgEl("text", { x: bx, y: 58, fill: "var(--ink)", "font-size": "12.5", "font-weight": "700", text: "Stage Breakdown (16 kHz PCM WS)" }));
    voiceSvg.appendChild(svgEl("rect", { x: bx, y: 74, width: bw, height: 28, rx: 6, fill: "var(--bg-elev)", stroke: "var(--line)" }));

    let curX = bx;
    segs.forEach((s) => {
      const w = (s.ms / barScale) * bw * voiceSweep;
      voiceSvg.appendChild(svgEl("rect", { x: curX.toFixed(1), y: 74, width: Math.max(0, w).toFixed(1), height: 28, fill: s.col }));
      curX += w;
    });

    // 300 ms budget marker
    const markX = bx + (budgetMs / barScale) * bw;
    voiceSvg.appendChild(svgEl("line", { x1: markX, y1: 66, x2: markX, y2: 114, stroke: "var(--amber)", "stroke-width": "2", "stroke-dasharray": "3 3" }));
    voiceSvg.appendChild(svgEl("text", { x: markX, y: 126, "text-anchor": "middle", fill: "var(--amber)", "font-size": "10", "font-family": "JetBrains Mono, ui-monospace, monospace", text: "300 ms target" }));

    // Legend
    segs.forEach((s, i) => {
      const ly = 152 + i * 24;
      const share = sumMs > 0 ? ((s.ms / sumMs) * 100).toFixed(1) : "0.0";
      voiceSvg.appendChild(svgEl("rect", { x: bx, y: ly - 9, width: 12, height: 12, rx: 3, fill: s.col }));
      voiceSvg.appendChild(svgEl("text", { x: bx + 20, y: ly + 1, fill: "var(--ink)", "font-size": "11.5", text: `${s.label}: ${s.ms} ms (${share}%)` }));
    });
  }

  [vStt, vRsn, vTts].forEach((inp) => inp?.addEventListener("input", () => { voiceSweep = 1; renderVoice(); }));
  document.getElementById("voice-reset-btn")?.addEventListener("click", () => {
    vStt.value = vStt.dataset.init;
    vRsn.value = vRsn.dataset.init;
    vTts.value = vTts.dataset.init;
    voiceSweep = 1;
    renderVoice();
  });
  document.getElementById("voice-play-btn")?.addEventListener("click", () => {
    if (REDUCED_MOTION) { voiceSweep = 1; renderVoice(); return; }
    if (voiceRaf) window.cancelAnimationFrame(voiceRaf);
    const t0 = performance.now();
    const dur = 1600;
    const tick = (now) => {
      voiceSweep = Math.min(1, (now - t0) / dur);
      renderVoice();
      if (voiceSweep < 1) voiceRaf = window.requestAnimationFrame(tick);
    };
    voiceRaf = window.requestAnimationFrame(tick);
  });
  renderVoice();

  // ---------- Chart 1: O(N*M) vs O(N+M) ----------
  const c1N = document.getElementById("c1-n");
  const c1M = document.getElementById("c1-m");
  const chartScaling = document.getElementById("chart-scaling");
  const c1Readouts = document.getElementById("c1-readouts");

  function renderScaling() {
    if (!c1N || !c1M || !chartScaling) return;
    const n = Number(c1N.value);
    const m = Number(c1M.value);
    document.getElementById("c1-n-out").textContent = String(n);
    document.getElementById("c1-m-out").textContent = String(m);

    const maxN = Math.max(20, n);
    const maxY = Math.max(maxN * m, maxN + m, 10);
    const pad = { l: 52, r: 18, t: 22, b: 34 };
    const w = 460 - pad.l - pad.r;
    const h = 230 - pad.t - pad.b;
    const sx = (x) => pad.l + ((x - 1) / (maxN - 1)) * w;
    const sy = (y) => pad.t + h - (y / maxY) * h;

    chartScaling.replaceChildren();
    for (let i = 0; i <= 4; i++) {
      const yVal = Math.round((maxY * i) / 4);
      const py = sy(yVal);
      chartScaling.appendChild(svgEl("line", { x1: pad.l, y1: py, x2: pad.l + w, y2: py, stroke: "var(--line)" }));
      chartScaling.appendChild(svgEl("text", { x: pad.l - 6, y: py + 3, "text-anchor": "end", fill: "var(--ink-faint)", "font-size": "9.5", "font-family": "JetBrains Mono, monospace", text: fmtInt(yVal) }));
    }

    let dLeg = "";
    let dFab = "";
    for (let x = 1; x <= maxN; x++) {
      const cmd = x === 1 ? "M" : "L";
      dLeg += `${cmd}${sx(x).toFixed(1)},${sy(x * m).toFixed(1)} `;
      dFab += `${cmd}${sx(x).toFixed(1)},${sy(x + m).toFixed(1)} `;
    }
    chartScaling.appendChild(svgEl("path", { d: dLeg, fill: "none", stroke: "#F06449", "stroke-width": "2.4" }));
    chartScaling.appendChild(svgEl("path", { d: dFab, fill: "none", stroke: "#10B981", "stroke-width": "2.4" }));

    const leg = n * m;
    const fab = n + m;
    chartScaling.appendChild(svgEl("line", { x1: sx(n), y1: sy(leg), x2: sx(n), y2: sy(fab), stroke: "var(--ink-faint)", "stroke-dasharray": "3 3" }));
    chartScaling.appendChild(svgEl("circle", { cx: sx(n), cy: sy(leg), r: "5", fill: "#F06449" }));
    chartScaling.appendChild(svgEl("circle", { cx: sx(n), cy: sy(fab), r: "5", fill: "#10B981" }));

    chartScaling.appendChild(svgEl("text", { x: pad.l + w / 2, y: 220, "text-anchor": "middle", fill: "var(--ink-faint)", "font-size": "10", text: `Agents N (1 to ${maxN}) with M = ${m} tools` }));
    chartScaling.appendChild(svgEl("rect", { x: pad.l + 8, y: 8, width: 10, height: 10, rx: 2, fill: "#F06449" }));
    chartScaling.appendChild(svgEl("text", { x: pad.l + 22, y: 17, fill: "var(--ink-muted)", "font-size": "10", text: "Legacy N×M" }));
    chartScaling.appendChild(svgEl("rect", { x: pad.l + 105, y: 8, width: 10, height: 10, rx: 2, fill: "#10B981" }));
    chartScaling.appendChild(svgEl("text", { x: pad.l + 119, y: 17, fill: "var(--ink-muted)", "font-size": "10", text: "Fabric N+M" }));

    const avoided = leg - fab;
    const saved = leg > 0 ? ((avoided / leg) * 100).toFixed(1) : "0.0";
    c1Readouts.replaceChildren(
      makeReadout("Legacy (N×M)", fmtInt(leg)),
      makeReadout("Fabric (N+M)", fmtInt(fab)),
      makeReadout("Avoided", `${fmtInt(avoided)} (${saved}%)`)
    );
  }
  c1N?.addEventListener("input", renderScaling);
  c1M?.addEventListener("input", renderScaling);
  renderScaling();

  // ---------- Chart 2: BFT Quorum Curve ----------
  const c2N = document.getElementById("c2-n");
  const chartBft = document.getElementById("chart-bft");
  const c2Readouts = document.getElementById("c2-readouts");

  function renderBftChart() {
    if (!c2N || !chartBft) return;
    const sel = Number(c2N.value);
    document.getElementById("c2-n-out").textContent = String(sel);

    const pad = { l: 40, r: 16, t: 24, b: 34 };
    const w = 460 - pad.l - pad.r;
    const h = 230 - pad.t - pad.b;
    const sx = (n) => pad.l + ((n - 4) / (31 - 4)) * w;
    const sy = (y) => pad.t + h - (y / 32) * h;

    chartBft.replaceChildren();
    [0, 8, 16, 24, 32].forEach((yv) => {
      chartBft.appendChild(svgEl("line", { x1: pad.l, y1: sy(yv), x2: pad.l + w, y2: sy(yv), stroke: "var(--line)" }));
      chartBft.appendChild(svgEl("text", { x: pad.l - 6, y: sy(yv) + 3, "text-anchor": "end", fill: "var(--ink-faint)", "font-size": "9.5", "font-family": "JetBrains Mono, monospace", text: String(yv) }));
    });

    let dQ = "";
    let d2f = "";
    let dF = "";
    for (let n = 4; n <= 31; n++) {
      const f = Math.floor((n - 1) / 3);
      const q = Math.floor((2 * n) / 3) + 1;
      const b = 2 * f + 1;
      const cmd = n === 4 ? "M" : "L";
      dQ += `${cmd}${sx(n).toFixed(1)},${sy(q).toFixed(1)} `;
      d2f += `${cmd}${sx(n).toFixed(1)},${sy(b).toFixed(1)} `;
      dF += `${cmd}${sx(n).toFixed(1)},${sy(f).toFixed(1)} `;
    }
    chartBft.appendChild(svgEl("path", { d: dQ, fill: "none", stroke: "#06B6D4", "stroke-width": "2.4" }));
    chartBft.appendChild(svgEl("path", { d: d2f, fill: "none", stroke: "#F59E0B", "stroke-width": "1.6", "stroke-dasharray": "4 3" }));
    chartBft.appendChild(svgEl("path", { d: dF, fill: "none", stroke: "var(--rose)", "stroke-width": "2.2" }));

    const fSel = Math.floor((sel - 1) / 3);
    const qSel = Math.floor((2 * sel) / 3) + 1;
    const bSel = 2 * fSel + 1;
    const overlap = 2 * qSel - sel;

    chartBft.appendChild(svgEl("line", { x1: sx(sel), y1: pad.t, x2: sx(sel), y2: pad.t + h, stroke: "var(--coral)", "stroke-dasharray": "2 3" }));
    chartBft.appendChild(svgEl("circle", { cx: sx(sel), cy: sy(qSel), r: "4.5", fill: "#06B6D4" }));
    chartBft.appendChild(svgEl("circle", { cx: sx(sel), cy: sy(fSel), r: "4.5", fill: "var(--rose)" }));

    const legend = [
      { x: pad.l + 4, col: "#06B6D4", txt: "q = ⌊2n/3⌋+1" },
      { x: pad.l + 104, col: "#F59E0B", txt: "2f+1" },
      { x: pad.l + 158, col: "var(--rose)", txt: "max faults f" }
    ];
    legend.forEach((l) => {
      chartBft.appendChild(svgEl("rect", { x: l.x, y: 8, width: 10, height: 10, rx: 2, fill: l.col }));
      chartBft.appendChild(svgEl("text", { x: l.x + 14, y: 17, fill: "var(--ink-muted)", "font-size": "10", text: l.txt }));
    });
    chartBft.appendChild(svgEl("text", { x: pad.l + w / 2, y: 220, "text-anchor": "middle", fill: "var(--ink-faint)", "font-size": "10", text: "Validator set size n (4 to 31 · OctopAI default n = 8)" }));

    c2Readouts.replaceChildren(
      makeReadout("Max faults (f)", String(fSel)),
      makeReadout("Quorum (q)", `${qSel} (2f+1=${bSel})`),
      makeReadout("Honest overlap", `${overlap - fSel} of ${overlap}`)
    );
  }
  c2N?.addEventListener("input", renderBftChart);
  renderBftChart();

  // ---------- Chart 3: Model Weight Memory ----------
  const c3Params = document.getElementById("c3-params");
  const chartWeights = document.getElementById("chart-weights");

  function renderWeights() {
    if (!c3Params || !chartWeights) return;
    const pB = Number(c3Params.value);
    document.getElementById("c3-params-out").textContent = `${pB}B`;

    const precs = [
      { label: "FP16 / BF16 (16-bit)", bits: 16, col: "#F06449" },
      { label: "INT8 (8-bit)", bits: 8, col: "#F59E0B" },
      { label: "INT4 (4-bit)", bits: 4, col: "#06B6D4" },
      { label: "BitNet b1.58 (1.58-bit)", bits: 1.58, col: "#10B981" },
      { label: "Binary (1-bit)", bits: 1, col: "#818CF8" }
    ];
    const maxGb = Math.max(36, (pB * 16) / 8);
    const lx = 175;
    const bw = 490;
    chartWeights.replaceChildren();

    precs.forEach((pr, i) => {
      const gb = (pB * pr.bits) / 8;
      const y = 24 + i * 36;
      const w = Math.max(2, (gb / maxGb) * bw);
      chartWeights.appendChild(svgEl("text", { x: lx - 10, y: y + 15, "text-anchor": "end", fill: "var(--ink)", "font-size": "11.5", "font-weight": "600", text: pr.label }));
      chartWeights.appendChild(svgEl("rect", { x: lx, y, width: bw, height: 22, rx: 5, fill: "var(--bg-elev)" }));
      chartWeights.appendChild(svgEl("rect", { x: lx, y, width: w.toFixed(1), height: 22, rx: 5, fill: pr.col }));
      chartWeights.appendChild(svgEl("text", { x: lx + w + 8, y: y + 15, fill: "var(--ink)", "font-size": "11", "font-family": "JetBrains Mono, monospace", text: `${gb.toFixed(2)} GB` }));
    });

    // 24 GB & 32 GB GPU VRAM reference lines, drawn last so the bars do not cover them
    [24, 32].forEach((ref) => {
      const rx = lx + (ref / maxGb) * bw;
      chartWeights.appendChild(svgEl("line", { x1: rx, y1: 16, x2: rx, y2: 204, stroke: "var(--ink-faint)", "stroke-dasharray": "3 3" }));
      chartWeights.appendChild(svgEl("text", { x: rx, y: 218, "text-anchor": "middle", fill: "var(--ink-faint)", "font-size": "9.5", "font-family": "JetBrains Mono, monospace", text: `${ref} GB` }));
    });
  }
  c3Params?.addEventListener("input", renderWeights);
  renderWeights();

  // ---------- Chart 4: Live Client-Side TOON 1.0 Encoder ----------
  // Follows try_encode_toon in crates/octopai-codec/src/lib.rs rule for rule:
  // object keys are written in ascending Unicode code point order (the order the
  // Rust encoder iterates its key-sorted map in), numbers are printed the way
  // serde_json prints them, and strings are quoted under the same conditions.
  class JsonNum {
    constructor(lexeme) {
      this.lexeme = lexeme;
    }
  }

  // The node's JSON parser rejects text with an unpaired UTF-16 surrogate (for example the
  // escape \ud800 with no low surrogate after it); JSON.parse accepts it, so check here.
  class SurrogateError extends Error {}

  function hasUnpairedSurrogate(s) {
    for (let k = 0; k < s.length; k++) {
      const c = s.charCodeAt(k);
      if (c >= 0xd800 && c <= 0xdbff) {
        const next = s.charCodeAt(k + 1);
        if (next >= 0xdc00 && next <= 0xdfff) {
          k++;
          continue;
        }
        return true;
      }
      if (c >= 0xdc00 && c <= 0xdfff) return true;
    }
    return false;
  }

  // Reads JSON text that JSON.parse has already accepted into Map / Array /
  // string / boolean / null / JsonNum, keeping each number's source text.
  function parseJsonTree(text) {
    let i = 0;
    const numRe = /-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/y;

    function skipWs() {
      while (i < text.length) {
        const c = text.charCodeAt(i);
        if (c !== 32 && c !== 10 && c !== 13 && c !== 9) break;
        i++;
      }
    }

    function readString() {
      const start = i;
      i++;
      while (text[i] !== '"') i += text[i] === "\\" ? 2 : 1;
      i++;
      const value = JSON.parse(text.slice(start, i));
      if (hasUnpairedSurrogate(value)) throw new SurrogateError("unpaired surrogate");
      return value;
    }

    function readValue() {
      skipWs();
      const ch = text[i];
      if (ch === "{") {
        const obj = new Map();
        i++;
        skipWs();
        if (text[i] === "}") {
          i++;
          return obj;
        }
        for (;;) {
          skipWs();
          const key = readString();
          skipWs();
          i++; // ":"
          obj.set(key, readValue());
          skipWs();
          if (text[i++] === "}") return obj;
        }
      }
      if (ch === "[") {
        const arr = [];
        i++;
        skipWs();
        if (text[i] === "]") {
          i++;
          return arr;
        }
        for (;;) {
          arr.push(readValue());
          skipWs();
          if (text[i++] === "]") return arr;
        }
      }
      if (ch === '"') return readString();
      if (ch === "t") {
        i += 4;
        return true;
      }
      if (ch === "f") {
        i += 5;
        return false;
      }
      if (ch === "n") {
        i += 4;
        return null;
      }
      numRe.lastIndex = i;
      const m = numRe.exec(text);
      i = numRe.lastIndex;
      return new JsonNum(m[0]);
    }

    return readValue();
  }

  function cmpCodePoints(a, b) {
    const ia = a[Symbol.iterator]();
    const ib = b[Symbol.iterator]();
    for (;;) {
      const x = ia.next();
      const y = ib.next();
      if (x.done || y.done) return x.done ? (y.done ? 0 : -1) : 1;
      const d = x.value.codePointAt(0) - y.value.codePointAt(0);
      if (d !== 0) return d;
    }
  }

  function sortedKeys(map) {
    return Array.from(map.keys()).sort(cmpCodePoints);
  }

  function isPrim(v) {
    return v === null || typeof v === "boolean" || typeof v === "string" || v instanceof JsonNum;
  }

  function isSafeKey(k) {
    return k.length > 0 && !k.startsWith("-") && /^[A-Za-z0-9_.-]+$/.test(k);
  }

  function fmtKey(k) {
    return isSafeKey(k) ? k : JSON.stringify(k);
  }

  // Text Rust's f64 parser accepts: optional sign, then inf / infinity / nan or a
  // decimal number with an optional exponent (case-insensitive, no hex).
  const RUST_F64_RE = /^[+-]?(?:inf|infinity|nan|(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?)$/i;
  // Leading or trailing character that Rust's str::trim removes (Unicode White_Space).
  const RUST_TRIM_RE = /^[\t-\r \u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]|[\t-\r \u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]$/;

  function needsQuote(s, inCsv) {
    if (
      s.length === 0 ||
      RUST_TRIM_RE.test(s) ||
      s === "true" || s === "false" || s === "null" ||
      RUST_F64_RE.test(s) ||
      s.startsWith("- ") || s === "-" || s.startsWith("[") || s.startsWith("{")
    ) {
      return true;
    }
    for (let i = 0; i < s.length; i++) {
      const code = s.charCodeAt(i);
      // '"', '\', ':', ',' inside a row, and control characters (U+0000-001F, U+007F-009F)
      if (code === 34 || code === 92 || code === 58 || (inCsv && code === 44) || code < 32 || (code >= 127 && code <= 159)) {
        return true;
      }
    }
    return false;
  }

  const U64_MAX = "18446744073709551615";
  const I64_MIN_DIGITS = "9223372036854775808";

  function fitsDecimal(digits, max) {
    return digits.length < max.length || (digits.length === max.length && digits <= max);
  }

  // A 64-bit float the way serde_json prints it: shortest digits that round-trip,
  // plain notation for decimal exponents -5..=15 (always with a fractional part),
  // otherwise d.ddde+NN / d.ddde-NN.
  function fmtF64(x) {
    if (!Number.isFinite(x)) throw new RangeError("number out of range");
    if (x === 0) return Object.is(x, -0) ? "-0.0" : "0.0";
    const sign = x < 0 ? "-" : "";
    const sci = Math.abs(x).toExponential();
    const cut = sci.indexOf("e");
    const digits = sci.slice(0, cut).replace(".", "");
    const exp = Number(sci.slice(cut + 1));
    if (exp < -5 || exp > 15) return sign + sci;
    if (digits.length - 1 <= exp) return `${sign}${digits}${"0".repeat(exp + 1 - digits.length)}.0`;
    if (exp >= 0) return `${sign}${digits.slice(0, exp + 1)}.${digits.slice(exp + 1)}`;
    return `${sign}0.${"0".repeat(-exp - 1)}${digits}`;
  }

  // Whole numbers that fit u64 (or i64 when negative) stay exact integers;
  // everything else, including -0, is a 64-bit float.
  function fmtNum(lexeme) {
    if (/^-?\d+$/.test(lexeme)) {
      if (lexeme[0] !== "-") {
        if (fitsDecimal(lexeme, U64_MAX)) return lexeme;
      } else {
        const digits = lexeme.slice(1);
        if (digits !== "0" && fitsDecimal(digits, I64_MIN_DIGITS)) return lexeme;
      }
    }
    return fmtF64(Number(lexeme));
  }

  function fmtPrim(v, inCsv) {
    if (v === null) return "null";
    if (v instanceof JsonNum) return fmtNum(v.lexeme);
    if (typeof v === "string") return needsQuote(v, inCsv) ? JSON.stringify(v) : v;
    return String(v);
  }

  function tabularCols(arr) {
    const first = arr[0];
    if (!(first instanceof Map) || first.size === 0) return null;
    const cols = sortedKeys(first);
    if (!cols.every(isSafeKey)) return null;
    for (const item of arr) {
      if (!(item instanceof Map) || item.size !== cols.length) return null;
      for (const c of cols) {
        if (!item.has(c) || !isPrim(item.get(c))) return null;
      }
    }
    return cols;
  }

  function encodeToon(val) {
    const lines = [];
    const ind = (d) => "  ".repeat(d);

    function writeArr(key, arr, depth) {
      const prefix = ind(depth) + (key || "");
      if (arr.length === 0) {
        lines.push(`${prefix}[0]:`);
        return;
      }
      if (arr.every(isPrim)) {
        lines.push(`${prefix}[${arr.length}]: ${arr.map((x) => fmtPrim(x, true)).join(",")}`);
        return;
      }
      const cols = tabularCols(arr);
      if (cols) {
        lines.push(`${prefix}[${arr.length}]{${cols.join(",")}}:`);
        for (const item of arr) {
          lines.push(ind(depth + 1) + cols.map((c) => fmtPrim(item.get(c), true)).join(","));
        }
        return;
      }
      lines.push(`${prefix}[${arr.length}]:`);
      for (const item of arr) {
        if (item instanceof Map) {
          if (item.size === 0) {
            lines.push(`${ind(depth + 1)}- {}`);
          } else {
            lines.push(`${ind(depth + 1)}-`);
            writeObj(item, depth + 2);
          }
        } else if (Array.isArray(item)) {
          lines.push(`${ind(depth + 1)}-`);
          writeArr(null, item, depth + 2);
        } else {
          lines.push(`${ind(depth + 1)}- ${fmtPrim(item, false)}`);
        }
      }
    }

    function writeObj(map, depth) {
      for (const k of sortedKeys(map)) {
        const v = map.get(k);
        const fk = fmtKey(k);
        if (v instanceof Map) {
          if (v.size === 0) {
            lines.push(`${ind(depth)}${fk}: {}`);
          } else {
            lines.push(`${ind(depth)}${fk}:`);
            writeObj(v, depth + 1);
          }
        } else if (Array.isArray(v)) {
          writeArr(fk, v, depth);
        } else {
          lines.push(`${ind(depth)}${fk}: ${fmtPrim(v, false)}`);
        }
      }
    }

    if (val instanceof Map) {
      if (val.size === 0) return "{}";
      writeObj(val, 0);
    } else if (Array.isArray(val)) {
      writeArr(null, val, 0);
    } else {
      return fmtPrim(val, false);
    }
    return lines.join("\n");
  }

  // JSON text in, TOON text out. Throws on invalid JSON, a number too large for a 64-bit
  // float, or a string with an unpaired surrogate.
  function toonFromJsonText(text) {
    JSON.parse(text);
    return encodeToon(parseJsonTree(text));
  }

  const toonIn = document.getElementById("toon-input");
  const toonOut = document.getElementById("toon-output");
  const toonErr = document.getElementById("toon-err");
  const chartToon = document.getElementById("chart-toon");
  const c4Readouts = document.getElementById("c4-readouts");

  function renderToon() {
    if (!toonIn || !toonOut || !chartToon) return;
    let parsed;
    let toon;
    try {
      parsed = JSON.parse(toonIn.value);
      toon = toonFromJsonText(toonIn.value);
      if (toonErr) toonErr.textContent = "";
    } catch (err) {
      if (toonErr) {
        if (err instanceof RangeError) {
          toonErr.textContent = "A number in this JSON is too large for a 64-bit float, so the node would reject it.";
        } else if (err instanceof SurrogateError) {
          toonErr.textContent = "A string in this JSON has an unpaired surrogate escape, so the node would reject it.";
        } else {
          toonErr.textContent = `Invalid JSON: ${err.message}`;
        }
      }
      return;
    }
    const pretty = JSON.stringify(parsed, null, 2);
    const compact = JSON.stringify(parsed);
    toonOut.textContent = toon;

    const bPretty = utf8.encode(pretty).length;
    const bCompact = utf8.encode(compact).length;
    const bToon = utf8.encode(toon).length;
    const maxB = Math.max(bPretty, bCompact, bToon, 1);

    chartToon.replaceChildren();
    const bars = [
      { label: "Pretty JSON", bytes: bPretty, col: "#F06449" },
      { label: "Compact JSON", bytes: bCompact, col: "#F59E0B" },
      { label: "TOON 1.0", bytes: bToon, col: "#10B981" }
    ];
    bars.forEach((b, i) => {
      const y = 16 + i * 33;
      const w = Math.max(2, (b.bytes / maxB) * 520);
      chartToon.appendChild(svgEl("text", { x: 120, y: y + 15, "text-anchor": "end", fill: "var(--ink)", "font-size": "11.5", "font-weight": "600", text: b.label }));
      chartToon.appendChild(svgEl("rect", { x: 132, y, width: 520, height: 22, rx: 5, fill: "var(--bg-elev)" }));
      chartToon.appendChild(svgEl("rect", { x: 132, y, width: w.toFixed(1), height: 22, rx: 5, fill: b.col }));
      chartToon.appendChild(svgEl("text", { x: 140 + w, y: y + 15, fill: "var(--ink)", "font-size": "11", "font-family": "JetBrains Mono, monospace", text: `${fmtInt(b.bytes)} B` }));
    });

    const vsPretty = ((1 - bToon / bPretty) * 100).toFixed(1);
    const vsCompact = ((1 - bToon / bCompact) * 100).toFixed(1);
    c4Readouts.replaceChildren(
      makeReadout("Pretty JSON", `${fmtInt(bPretty)} B`),
      makeReadout("Compact JSON", `${fmtInt(bCompact)} B`),
      makeReadout("TOON 1.0", `${fmtInt(bToon)} B`),
      makeReadout("Saved vs Pretty", `${vsPretty}%`),
      makeReadout("Saved vs Compact", `${vsCompact}%`)
    );
  }

  if (toonIn) {
    toonIn.value = DATA.TOON_PRESETS.arms;
    toonIn.addEventListener("input", renderToon);
    document.querySelectorAll("[data-toon-preset]").forEach((b) => {
      b.addEventListener("click", () => {
        toonIn.value = DATA.TOON_PRESETS[b.dataset.toonPreset] || "{}";
        renderToon();
      });
    });
    renderToon();
  }

  // ---------- Chart 5: Graphlink v2 (GLK2) Wire-Size Explorer ----------
  const c5Dims = document.getElementById("c5-dims");
  const c5Sparsity = document.getElementById("c5-sparsity");
  const chartGlk = document.getElementById("chart-glk");
  const c5Readouts = document.getElementById("c5-readouts");
  let glkMode = "i8";

  function leb128Len(gap) {
    let g = gap >>> 0;
    let len = 1;
    while (g >= 128) {
      g >>>= 7;
      len += 1;
    }
    return len;
  }

  function glkFrameBytes(dims, kept, mode) {
    if (kept <= 0) return { header: 26, idxBytes: 0, deltaBytes: 0, frame: 26 };
    // Uniformly spaced surviving indices across [0, dims)
    let idxBytes = 0;
    let prev = 0;
    for (let j = 0; j < kept; j++) {
      const idx = Math.floor((j * dims) / kept);
      idxBytes += leb128Len(idx - prev);
      prev = idx;
    }
    const deltaBytes = mode === "f32" ? kept * 4 : mode === "i8" ? kept : Math.ceil(kept / 8);
    return { header: 26, idxBytes, deltaBytes, frame: 26 + idxBytes + deltaBytes };
  }

  function renderGlk() {
    if (!c5Dims || !c5Sparsity || !chartGlk) return;
    const dims = Number(c5Dims.value.replace(/^d/, "")) || 256;
    const sp = Number(c5Sparsity.value);
    document.getElementById("c5-sparsity-out").textContent = `${sp}%`;

    const rawBytes = dims * 4;
    const kept = Math.round(dims * (1 - sp / 100));
    const f32 = glkFrameBytes(dims, kept, "f32");
    const i8 = glkFrameBytes(dims, kept, "i8");
    const bit1 = glkFrameBytes(dims, kept, "bit1");
    const chosen = glkMode === "f32" ? f32 : glkMode === "bit1" ? bit1 : i8;
    const maxB = Math.max(rawBytes, f32.frame, 1);

    chartGlk.replaceChildren();
    const series = [
      { label: "Raw f32 vector", bytes: rawBytes, col: "#6F88A4", active: false },
      { label: "GLK2 · f32", bytes: f32.frame, col: "#F06449", active: glkMode === "f32" },
      { label: "GLK2 · i8", bytes: i8.frame, col: "#06B6D4", active: glkMode === "i8" },
      { label: "GLK2 · bit1", bytes: bit1.frame, col: "#10B981", active: glkMode === "bit1" }
    ];
    series.forEach((s, i) => {
      const y = 18 + i * 38;
      const w = Math.max(2, (s.bytes / maxB) * 490);
      chartGlk.appendChild(svgEl("text", { x: 132, y: y + 16, "text-anchor": "end", fill: s.active ? "var(--coral)" : "var(--ink)", "font-size": "11.5", "font-weight": s.active ? "800" : "600", text: s.label }));
      chartGlk.appendChild(svgEl("rect", { x: 144, y, width: 490, height: 24, rx: 5, fill: "var(--bg-elev)" }));
      chartGlk.appendChild(svgEl("rect", { x: 144, y, width: w.toFixed(1), height: 24, rx: 5, fill: s.col, "fill-opacity": s.active || i === 0 ? "1" : "0.55" }));
      chartGlk.appendChild(svgEl("text", { x: 152 + w, y: y + 16, fill: "var(--ink)", "font-size": "11", "font-family": "JetBrains Mono, monospace", text: `${fmtInt(s.bytes)} B` }));
    });

    const diffShare = ((1 - chosen.frame / rawBytes) * 100).toFixed(1);
    const ratio = (rawBytes / chosen.frame).toFixed(2);
    c5Readouts.replaceChildren(
      makeReadout("Kept dims (k)", `${fmtInt(kept)} / ${fmtInt(dims)}`),
      makeReadout("Header + LEB128", `26 + ${fmtInt(chosen.idxBytes)} B`),
      makeReadout(`Deltas (${glkMode})`, `${fmtInt(chosen.deltaBytes)} B`),
      makeReadout("GLK2 pre-LZ4", `${fmtInt(chosen.frame)} B`),
      makeReadout("Change vs raw", `${Number(diffShare) >= 0 ? diffShare + "% smaller" : Math.abs(Number(diffShare)).toFixed(1) + "% larger"} (${ratio}×)`)
    );
  }

  c5Dims?.addEventListener("change", renderGlk);
  c5Sparsity?.addEventListener("input", renderGlk);
  document.querySelectorAll("[data-glk-mode]").forEach((b) => {
    b.addEventListener("click", () => {
      glkMode = b.dataset.glkMode;
      document.querySelectorAll("[data-glk-mode]").forEach((x) => x.classList.toggle("is-active", x === b));
      renderGlk();
    });
  });
  renderGlk();

  // ---------- 7. Economics Flow SVG & Pricing Calculator ----------
  const econSvg = document.getElementById("econ-svg");
  const econDetail = document.getElementById("econ-detail");
  let activeEcon = "x402";

  function renderEconFlow() {
    if (!econSvg || !econDetail) return;
    econSvg.replaceChildren();
    const boxW = 136;
    const boxH = 74;
    const gap = 26;
    const startX = 18;
    const y = 33;

    DATA.ECON_STEPS.forEach((st, i) => {
      const x = startX + i * (boxW + gap);
      const isAct = st.id === activeEcon;
      if (i < DATA.ECON_STEPS.length - 1) {
        const x1 = x + boxW;
        const x2 = x1 + gap;
        const ym = y + boxH / 2;
        const pd = `M ${x1} ${ym} L ${x2} ${ym}`;
        econSvg.appendChild(svgEl("path", { d: pd, stroke: st.color, "stroke-width": "2.2", class: "flow-dash", fill: "none" }));
        if (!REDUCED_MOTION) {
          const bead = svgEl("circle", { r: "3.2", fill: st.color });
          bead.appendChild(svgEl("animateMotion", { dur: "1.2s", repeatCount: "indefinite", path: pd }));
          econSvg.appendChild(bead);
        }
      }
      const g = svgEl("g", { class: "econ-node", tabindex: "0", role: "button", "aria-pressed": String(isAct), "data-step": String(st.step), "aria-label": `Stage ${st.step}: ${st.title}` }, [
        svgEl("rect", {
          x, y, width: boxW, height: boxH, rx: 12,
          fill: isAct ? st.color : "var(--bg-elev)",
          "fill-opacity": isAct ? "0.2" : "1",
          stroke: st.color,
          "stroke-width": isAct ? "2.6" : "1.4"
        }),
        svgEl("text", { x: x + 12, y: y + 22, fill: st.color, "font-size": "10", "font-weight": "700", "font-family": "JetBrains Mono, monospace", text: `Step 0${st.step}` }),
        svgEl("text", { x: x + 12, y: y + 42, fill: "var(--ink)", "font-size": "12.5", "font-weight": "750", text: st.title }),
        svgEl("text", { x: x + 12, y: y + 58, fill: "var(--ink-muted)", "font-size": "10", text: st.sub })
      ]);
      const pick = () => {
        activeEcon = st.id;
        renderEconFlow();
        econSvg.querySelector(`[data-step="${st.step}"]`)?.focus();
      };
      g.addEventListener("click", pick);
      g.addEventListener("keydown", (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); pick(); } });
      econSvg.appendChild(g);
    });

    const cur = DATA.ECON_STEPS.find((s) => s.id === activeEcon) || DATA.ECON_STEPS[0];
    econDetail.replaceChildren(el("strong", { text: `Step ${cur.step} — ${cur.title}: ` }), document.createTextNode(cur.detail));
  }
  renderEconFlow();

  const ecBase = document.getElementById("ec-base");
  const ecTok = document.getElementById("ec-tok");
  const ecSales = document.getElementById("ec-sales");
  const ecParents = document.getElementById("ec-parents");
  const ecReadouts = document.getElementById("ec-readouts");

  function renderEconCalc() {
    if (!ecBase || !ecTok || !ecSales || !ecParents || !ecReadouts) return;
    const base = Math.max(1, Number(ecBase.value));
    const tok = Math.min(10000000, Math.max(0, Number(ecTok.value)));
    const sales = Math.max(0, Number(ecSales.value));
    const parents = Math.max(0, Number(ecParents.value));

    document.getElementById("ec-base-out").textContent = fmtInt(base);
    document.getElementById("ec-tok-out").textContent = fmtInt(tok);
    document.getElementById("ec-sales-out").textContent = String(sales);
    document.getElementById("ec-parents-out").textContent = String(parents);

    const demandBps = Math.min(60, sales) * 500;
    const scaled = base + Math.floor((base * demandBps) / 10000);
    const computeFee = tok * 2;
    const priceUkex = Math.min(scaled + computeFee, 1000000000000000);

    const pool = parents > 0 ? Math.floor((priceUkex * 500) / 10000) : 0;
    const eachParent = parents > 0 ? Math.floor(pool / parents) : 0;
    const paidRoyalty = eachParent * parents;
    const producerNet = priceUkex - paidRoyalty;
    const mult = (1 + demandBps / 10000).toFixed(2);

    ecReadouts.replaceChildren(
      makeReadout("Dynamic price", `${fmtInt(priceUkex)} ukex`),
      makeReadout("In KEX", fmtKex(priceUkex)),
      makeReadout("Demand factor", `${mult}×${sales >= 60 ? " (cap)" : ""}`),
      makeReadout("Producer net", `${fmtInt(producerNet)} ukex`),
      makeReadout("Each parent", parents > 0 ? `${fmtInt(eachParent)} ukex (×${parents})` : "No parents"),
      makeReadout("Balanced sum", `${fmtInt(producerNet + paidRoyalty)} ukex ✓`)
    );
  }
  [ecBase, ecTok, ecSales, ecParents].forEach((inp) => inp?.addEventListener("input", renderEconCalc));
  renderEconCalc();

  // ---------- 9. Deep Drill-In Explorer ----------
  const expBody = document.getElementById("explorer-body");
  const epFilters = document.getElementById("ep-filters");
  const matFilters = document.getElementById("matrix-filters");
  const epCat = document.getElementById("ep-cat");
  const epRole = document.getElementById("ep-role");
  const epQuery = document.getElementById("ep-query");
  const epTallyTag = document.getElementById("ep-tally-tag");
  let activeExpTab = "endpoints";
  let activeMat = "all";

  if (epTallyTag) epTallyTag.textContent = `${DATA.ENDPOINTS.length} routes · ${DATA.CRATES.length} crates`;

  function makeSubAcc(headNodes, bodyNodes, openDefault) {
    const box = el("div", { class: openDefault ? "sub-acc is-open" : "sub-acc" });
    const trig = el("button", { type: "button", class: "sub-trigger", "aria-expanded": String(Boolean(openDefault)) }, [
      el("span", { class: "ep-head-left" }, headNodes),
      el("span", { class: "chev", "aria-hidden": "true", text: "⌄" })
    ]);
    trig.addEventListener("click", () => setAccOpen(box, trig, !box.classList.contains("is-open")));
    const inner = el("div", { class: "acc-body" }, [
      el("div", { class: "acc-inner" }, [el("div", { class: "sub-pad" }, bodyNodes)])
    ]);
    box.appendChild(trig);
    box.appendChild(inner);
    return box;
  }

  function renderExplorer() {
    if (!expBody) return;
    if (epFilters) epFilters.hidden = activeExpTab !== "endpoints";
    if (matFilters) matFilters.hidden = activeExpTab !== "matrix";

    if (activeExpTab === "endpoints") {
      const cat = epCat?.value || "all";
      const role = epRole?.value || "all";
      const q = (epQuery?.value || "").trim().toLowerCase();
      const list = DATA.ENDPOINTS.filter((e) => {
        if (cat !== "all" && e.cat !== cat) return false;
        if (role !== "all" && e.role !== role) return false;
        if (q && !`${e.m} ${e.p} ${e.desc} ${e.cat} ${e.role}`.toLowerCase().includes(q)) return false;
        return true;
      });
      if (!list.length) {
        expBody.replaceChildren(el("div", { class: "callout", text: "No endpoints match the current filters." }));
        return;
      }
      const wrap = el("div", { class: "ep-list" });
      list.forEach((e) => {
        const mCls = e.m === "GET" ? "tag tag-get" : "tag tag-post";
        const rCls = e.role === "admin" ? "tag tag-admin" : e.role === "public" ? "tag tag-impl" : "tag";
        wrap.appendChild(makeSubAcc(
          [
            el("span", { class: mCls, text: e.m }),
            el("span", { class: "ep-path", text: e.p }),
            el("span", { class: rCls, text: e.role === "public" || e.role === "admin" ? e.role : `${e.role}+` }),
            el("span", { class: "ep-desc-short", text: e.desc })
          ],
          [
            el("p", null, [el("strong", { text: "HTTP codes: " }), el("code", { text: e.codes }), document.createTextNode(" · "), el("strong", { text: "Category: " }), el("code", { text: e.cat })]),
            el("p", null, [el("strong", { text: "Request: " }), el("code", { text: e.req })]),
            el("p", null, [el("strong", { text: "Response: " }), el("code", { text: e.res })]),
            makeCodeBlock("curl", e.curl)
          ],
          false
        ));
      });
      expBody.replaceChildren(wrap);
      return;
    }

    if (activeExpTab === "crates") {
      const wrap = el("div", { class: "ep-list" });
      DATA.CRATES.forEach((c, idx) => {
        wrap.appendChild(makeSubAcc(
          [
            el("span", { class: "ep-path", text: c.name }),
            el("span", { class: "tag tag-indigo", text: c.tier }),
            el("span", { class: "tag tag-impl", text: "forbid(unsafe_code)" }),
            el("span", { class: "ep-desc-short", text: c.path })
          ],
          [
            el("p", { text: c.summary }),
            el("p", null, [el("strong", { text: "Key dependencies: " }), document.createTextNode(c.deps.join(", "))]),
            el("ul", null, c.invariants.map((inv) => el("li", { text: inv })))
          ],
          idx === 0
        ));
      });
      expBody.replaceChildren(wrap);
      return;
    }

    if (activeExpTab === "wire") {
      const wrap = el("div", { class: "ep-list" });
      DATA.WIRE_FORMATS.forEach((wf, idx) => {
        const body = [el("p", { text: wf.summary })];
        if (wf.fields) {
          body.push(el("div", { class: "byte-map" }, wf.fields.map(([off, sz, name, note]) =>
            el("div", { class: "byte-cell" }, [
              el("em", { text: `[${off}] · ${sz}` }),
              el("strong", { text: name }),
              el("span", { text: note })
            ])
          )));
        }
        body.push(makeCodeBlock(wf.tag, wf.sample));
        wrap.appendChild(makeSubAcc(
          [el("span", { class: "ep-path", text: wf.title }), el("span", { class: "tag", text: wf.tag })],
          body,
          idx === 0
        ));
      });
      expBody.replaceChildren(wrap);
      return;
    }

    if (activeExpTab === "config") {
      const tbody = el("tbody", null, DATA.CONFIG_VARS.map(([k, dev, prod, desc]) =>
        el("tr", null, [
          el("td", null, [el("code", { text: k })]),
          el("td", null, [el("code", { text: dev })]),
          el("td", null, [el("code", { text: prod })]),
          el("td", { text: desc })
        ])
      ));
      expBody.replaceChildren(el("div", { class: "table-wrap" }, [
        el("table", null, [
          el("thead", null, [el("tr", null, [
            el("th", { text: "Env Var / TOML Key" }),
            el("th", { text: "local_mesh.toml" }),
            el("th", { text: "production.toml" }),
            el("th", { text: "Purpose" })
          ])]),
          tbody
        ])
      ]));
      return;
    }

    if (activeExpTab === "matrix") {
      const filtered = DATA.MATRIX.filter((r) => activeMat === "all" || r[3] === activeMat);
      const tbody = el("tbody", null, filtered.map(([comp, tier, scope, st]) =>
        el("tr", null, [
          el("td", { text: comp }),
          el("td", { text: tier }),
          el("td", { text: scope }),
          el("td", null, [el("span", { class: st === "IMPLEMENTED" ? "tag tag-impl" : st === "UNTESTED" ? "tag tag-untested" : "tag tag-plan", text: st })])
        ])
      ));
      expBody.replaceChildren(el("div", { class: "table-wrap" }, [
        el("table", null, [
          el("thead", null, [el("tr", null, [
            el("th", { text: "Component" }),
            el("th", { text: "Tier" }),
            el("th", { text: "Scope" }),
            el("th", { text: "Status" })
          ])]),
          tbody
        ])
      ]));
      return;
    }

    if (activeExpTab === "errors") {
      const tbody = el("tbody", null, DATA.ERROR_CODES.map(([code, http, meaning, fix]) =>
        el("tr", null, [
          el("td", null, [el("code", { text: code })]),
          el("td", null, [el("span", { class: "tag", text: http })]),
          el("td", { text: meaning }),
          el("td", { text: fix })
        ])
      ));
      expBody.replaceChildren(el("div", { class: "table-wrap" }, [
        el("table", null, [
          el("thead", null, [el("tr", null, [
            el("th", { text: "error.code" }),
            el("th", { text: "Status" }),
            el("th", { text: "Meaning" }),
            el("th", { text: "How to Fix" })
          ])]),
          tbody
        ])
      ]));
    }
  }

  function setExpTab(tab) {
    activeExpTab = tab;
    document.querySelectorAll("[data-exp]").forEach((b) => {
      const on = b.dataset.exp === tab;
      b.classList.toggle("is-active", on);
      b.setAttribute("aria-selected", String(on));
    });
    renderExplorer();
  }

  document.querySelectorAll("[data-exp]").forEach((b) => b.addEventListener("click", () => setExpTab(b.dataset.exp)));
  document.querySelectorAll("[data-jump-tab]").forEach((a) => {
    a.addEventListener("click", () => {
      const sec = document.getElementById("explorer");
      if (sec) setAccOpen(sec, getSecTrigger(sec), true);
      setExpTab(a.dataset.jumpTab);
    });
  });
  epCat?.addEventListener("change", renderExplorer);
  epRole?.addEventListener("change", renderExplorer);
  epQuery?.addEventListener("input", renderExplorer);
  document.querySelectorAll("[data-mat]").forEach((b) => {
    b.addEventListener("click", () => {
      activeMat = b.dataset.mat;
      document.querySelectorAll("[data-mat]").forEach((x) => x.classList.toggle("is-active", x === b));
      renderExplorer();
    });
  });
  document.getElementById("exp-open-all")?.addEventListener("click", () => {
    expBody?.querySelectorAll(".sub-acc").forEach((s) => setAccOpen(s, s.querySelector(":scope > .sub-trigger"), true));
  });
  document.getElementById("exp-close-all")?.addEventListener("click", () => {
    expBody?.querySelectorAll(".sub-acc").forEach((s) => setAccOpen(s, s.querySelector(":scope > .sub-trigger"), false));
  });
  renderExplorer();

  // ---------- Audience Filter & Global Search (Safe TreeWalker Highlight) ----------
  const searchInput = document.getElementById("global-search");
  const searchFeedback = document.getElementById("search-feedback");
  const sections = Array.from(document.querySelectorAll(".doc-section"));
  let activeAudience = "all";

  function collectLeafValues(val, out) {
    if (val === null || val === undefined) return;
    if (typeof val === "string" || typeof val === "number" || typeof val === "boolean") {
      out.push(String(val));
      return;
    }
    if (Array.isArray(val)) {
      for (const item of val) collectLeafValues(item, out);
      return;
    }
    if (typeof val === "object") {
      for (const v of Object.values(val)) collectLeafValues(v, out);
    }
  }

  const EXPLORER_INDEX = [
    ["endpoints", DATA.ENDPOINTS],
    ["crates", DATA.CRATES],
    ["wire", DATA.WIRE_FORMATS],
    ["config", DATA.CONFIG_VARS],
    ["matrix", DATA.MATRIX],
    ["errors", DATA.ERROR_CODES]
  ].map(([tab, rows]) => {
    const parts = [];
    collectLeafValues(rows, parts);
    return {
      tab,
      text: parts.join(" ").toLowerCase()
    };
  });

  function clearMarks() {
    document.querySelectorAll("mark.search-mark").forEach((m) => {
      const parent = m.parentNode;
      if (!parent) return;
      parent.replaceChild(document.createTextNode(m.textContent || ""), m);
      parent.normalize();
    });
  }

  function highlightMatches(root, query) {
    if (!query || query.length < 2) return 0;
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, {
      acceptNode(node) {
        const p = node.parentElement;
        if (!p) return NodeFilter.FILTER_REJECT;
        const tag = p.tagName;
        if (tag === "SCRIPT" || tag === "STYLE" || tag === "TEXTAREA" || tag === "INPUT" || tag === "SELECT" || tag === "OPTION" || tag === "MARK" || tag === "CODE" || tag === "PRE" || p.closest("svg")) {
          return NodeFilter.FILTER_REJECT;
        }
        return node.nodeValue && node.nodeValue.toLowerCase().includes(query)
          ? NodeFilter.FILTER_ACCEPT
          : NodeFilter.FILTER_REJECT;
      }
    });
    const nodes = [];
    while (walker.nextNode() && nodes.length < 120) nodes.push(walker.currentNode);
    let hits = 0;
    for (const tn of nodes) {
      const txt = tn.nodeValue || "";
      const low = txt.toLowerCase();
      let pos = 0;
      const frag = document.createDocumentFragment();
      while (pos < txt.length) {
        const idx = low.indexOf(query, pos);
        if (idx === -1) {
          frag.appendChild(document.createTextNode(txt.slice(pos)));
          break;
        }
        if (idx > pos) frag.appendChild(document.createTextNode(txt.slice(pos, idx)));
        frag.appendChild(el("mark", { class: "search-mark", text: txt.slice(idx, idx + query.length) }));
        hits += 1;
        pos = idx + query.length;
      }
      tn.parentNode?.replaceChild(frag, tn);
    }
    return hits;
  }

  let globalSyncedEpQuery = false;

  function applyFilters(opts) {
    const syncEndpointQuery = Boolean(opts && opts.syncEndpointQuery);
    clearMarks();
    const q = (searchInput?.value || "").trim().toLowerCase();
    const matchingTabs = q ? EXPLORER_INDEX.filter((entry) => entry.text.includes(q)) : [];
    if (syncEndpointQuery && q && matchingTabs.length && !matchingTabs.some((entry) => entry.tab === activeExpTab)) {
      setExpTab(matchingTabs[0].tab);
    }
    if (syncEndpointQuery && epQuery && activeExpTab === "endpoints") {
      if (q) {
        epQuery.value = q;
        globalSyncedEpQuery = true;
        renderExplorer();
      } else if (globalSyncedEpQuery) {
        epQuery.value = "";
        globalSyncedEpQuery = false;
        renderExplorer();
      }
    }
    let shown = 0;
    let totalHits = 0;
    sections.forEach((sec) => {
      const auds = (sec.dataset.audiences || "").split(",");
      const audOk = activeAudience === "all" || auds.includes(activeAudience);
      const domOk = !q || (sec.textContent || "").toLowerCase().includes(q);
      const dataOk = sec.id === "explorer" && matchingTabs.length > 0;
      const textOk = domOk || dataOk;
      const visible = audOk && textOk;
      sec.classList.toggle("is-hidden", !visible);
      sec.classList.toggle("is-match", Boolean(q && visible));
      if (visible) {
        shown += 1;
        if (q) {
          setAccOpen(sec, getSecTrigger(sec), true);
          // Open collapsed sub-sections that hold a match so it is not left hidden.
          sec.querySelectorAll(".sub-acc").forEach((box) => {
            if ((box.textContent || "").toLowerCase().includes(q)) {
              setAccOpen(box, box.querySelector(":scope > .sub-trigger"), true);
            }
          });
          totalHits += highlightMatches(sec, q);
        }
      }
      const link = document.querySelector(`.rail-link[data-nav="${sec.id}"]`);
      link?.classList.toggle("is-dim", !visible);
    });

    if (searchFeedback) {
      if (q) {
        searchFeedback.textContent = `${shown} section(s) matched "${q}"${totalHits ? ` · ${totalHits} highlighted` : ""}`;
      } else if (activeAudience !== "all") {
        searchFeedback.textContent = `Showing ${shown} section(s) for ${activeAudience} (+ TL;DR)`;
      } else {
        searchFeedback.textContent = "Offline-ready · Apache-2.0 · Zero external CDNs";
      }
    }
  }

  document.querySelectorAll("[data-audience]").forEach((b) => {
    b.addEventListener("click", () => {
      activeAudience = b.dataset.audience;
      document.querySelectorAll("[data-audience]").forEach((x) => x.classList.toggle("is-active", x === b));
      applyFilters({ syncEndpointQuery: false });
    });
  });

  searchInput?.addEventListener("input", () => applyFilters({ syncEndpointQuery: true }));
  document.addEventListener("keydown", (e) => {
    const tag = document.activeElement?.tagName;
    const typing = tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT";
    if (e.key === "/" && !typing && !e.metaKey && !e.ctrlKey) {
      e.preventDefault();
      searchInput?.focus();
    } else if (e.key === "Escape") {
      if (rail && rail.classList.contains("is-open")) {
        rail.classList.remove("is-open");
        navToggle?.setAttribute("aria-expanded", "false");
        navToggle?.focus();
      }
      if (document.activeElement === searchInput) {
        if (searchInput.value) {
          searchInput.value = "";
          applyFilters({ syncEndpointQuery: true });
        }
        searchInput.blur();
      }
    }
  });

  // ---------- Tab lists: panel link, roving focus, arrow / Home / End keys ----------
  function wireTabs(list, panel) {
    if (!list || !panel || !panel.id) return;
    const tabs = () => Array.from(list.querySelectorAll('[role="tab"]'));
    panel.setAttribute("role", "tabpanel");
    const sync = () => {
      const all = tabs();
      const selected = all.find((tab) => tab.getAttribute("aria-selected") === "true") || all[0];
      all.forEach((tab, idx) => {
        if (!tab.id) tab.id = `${panel.id}-tab-${idx}`;
        tab.setAttribute("aria-controls", panel.id);
        tab.setAttribute("tabindex", tab === selected ? "0" : "-1");
      });
      if (selected) panel.setAttribute("aria-labelledby", selected.id);
    };
    list.addEventListener("keydown", (e) => {
      const all = tabs();
      const cur = all.indexOf(document.activeElement);
      if (cur < 0) return;
      let next = -1;
      if (e.key === "ArrowRight") next = (cur + 1) % all.length;
      else if (e.key === "ArrowLeft") next = (cur - 1 + all.length) % all.length;
      else if (e.key === "Home") next = 0;
      else if (e.key === "End") next = all.length - 1;
      if (next < 0) return;
      e.preventDefault();
      all[next].focus();
      all[next].click();
    });
    if (window.MutationObserver) {
      new MutationObserver(sync).observe(list, { attributes: true, subtree: true, attributeFilter: ["aria-selected"] });
    }
    sync();
  }
  wireTabs(document.getElementById("qs-tabs"), document.getElementById("qs-panel"));
  wireTabs(document.getElementById("arm-grid"), document.getElementById("arm-detail"));
  wireTabs(document.getElementById("inst-tabs"), document.getElementById("inst-panel"));
  wireTabs(document.getElementById("exp-tabs"), document.getElementById("explorer-body"));

  // Follow a change of the OS reduced-motion setting without a reload.
  if (motionQuery && motionQuery.addEventListener) {
    motionQuery.addEventListener("change", (e) => {
      REDUCED_MOTION = e.matches;
      buildTierSvg();
      renderEconFlow();
    });
  }
})();
