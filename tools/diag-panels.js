// Diagnóstico de los paneles del OSD: tamaño, scroll y textos truncados.
(async () => {
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const footer = document.querySelector("footer");
  const btn = (label) => [...footer.querySelectorAll("button")].find((b) => (b.getAttribute("aria-label") || "").trim() === label);

  const out = { vp: [document.documentElement.clientWidth, document.documentElement.clientHeight], paneles: {} };

  for (const [label, key] of [["Estadísticas", "stats"], ["Ajustes de pista", "pistas"]]) {
    const b = btn(label);
    if (!b) { out.paneles[key] = "sin botón"; continue; }
    b.click();
    await wait(800);
    const panel = [...document.querySelectorAll("[role=dialog]")].find((d) => d.getBoundingClientRect().height > 60);
    if (!panel) { out.paneles[key] = "sin panel"; b.click(); await wait(300); continue; }
    const cs = getComputedStyle(panel);
    const r = panel.getBoundingClientRect();
    const truncados = [...panel.querySelectorAll(".truncate")]
      .filter((el) => el.scrollWidth > el.clientWidth + 1)
      .map((el) => ({ txt: (el.textContent || "").slice(0, 26), sw: el.scrollWidth, cw: el.clientWidth }));
    out.paneles[key] = {
      rect: [Math.round(r.left), Math.round(r.top), Math.round(r.width), Math.round(r.height)],
      maxH: cs.maxHeight,
      width: cs.width,
      padding: `${cs.paddingTop}/${cs.paddingLeft}`,
      scroll: [panel.scrollHeight, panel.clientHeight],
      truncados,
    };
    b.click();
    await wait(350);
  }
  out.footer = (() => {
    const r = footer.getBoundingClientRect();
    return { top: Math.round(r.top), h: Math.round(r.height) };
  })();
  return JSON.stringify(out, null, 1);
})()
