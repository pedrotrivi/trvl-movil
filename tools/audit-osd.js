// Auditoría completa del OSD: área segura, reloj visible y tope de paneles.
(() => {
  const cs = getComputedStyle(document.documentElement);
  const px = (v) => parseFloat(cs.getPropertyValue(v)) || 0;
  const safe = { l: px("--inset-left"), t: px("--inset-top"), r: px("--inset-right"), b: px("--inset-bottom") };
  const vw = document.documentElement.clientWidth;
  const vh = document.documentElement.clientHeight;
  const box = { l: safe.l, t: safe.t, r: vw - safe.r, b: vh - safe.b };

  const footer = document.querySelector("footer");
  const header = document.querySelector("header");
  const problems = [];
  const seen = new Set();

  const check = (el, label) => {
    const b = el.getBoundingClientRect();
    if (b.width < 2 || b.height < 2) return;
    const st = getComputedStyle(el);
    if (st.visibility === "hidden" || st.opacity === "0") return;
    if (el.closest("[aria-hidden=true]")) return;
    // Ignora cajas contenedoras con padding interno (solo importa el contenido).
    const padL = parseFloat(st.paddingLeft) || 0;
    const padT = parseFloat(st.paddingTop) || 0;
    const bad = [];
    if (b.left + padL < box.l - 1) bad.push("izq-" + Math.round(box.l - b.left - padL));
    if (b.right - (parseFloat(st.paddingRight) || 0) > box.r + 1)
      bad.push("der-" + Math.round(b.right - box.r - (parseFloat(st.paddingRight) || 0)));
    if (b.top + padT < box.t - 1) bad.push("arr-" + Math.round(box.t - b.top - padT));
    if (b.bottom - (parseFloat(st.paddingBottom) || 0) > box.b + 1)
      bad.push("aba-" + Math.round(b.bottom - box.b - (parseFloat(st.paddingBottom) || 0)));
    if (!bad.length) return;
    const key = label + "|" + (el.textContent || "").trim().slice(0, 14) + "|" + bad.join(",");
    if (seen.has(key)) return;
    seen.add(key);
    problems.push({
      txt: (el.textContent || el.getAttribute("aria-label") || el.tagName).trim().slice(0, 18) || el.tagName,
      rect: [Math.round(b.left), Math.round(b.top), Math.round(b.width), Math.round(b.height)],
      bad,
    });
  };

  for (const el of footer.querySelectorAll("*")) check(el, "footer");
  for (const el of header.querySelectorAll("*")) check(el, "header");

  const times = [...footer.querySelectorAll("span,div")]
    .map((e) => (e.textContent || "").trim())
    .filter((t) => /^\d+:\d\d(:\d\d)?$/.test(t));

  return JSON.stringify({
    vp: [vw, vh],
    safe,
    horasVisibles: times,
    progreso: footer.querySelector("input[type=range]")?.value ?? null,
    problemas: problems.slice(0, 20),
    total: problems.length,
  }, null, 1);
})()
