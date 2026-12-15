// Mide los paneles del reproductor (ahora anclados al pie) buscándolos por rol.
(async () => {
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const vw = document.documentElement.clientWidth;
  const vh = document.documentElement.clientHeight;
  const rect = (el) => {
    const b = el.getBoundingClientRect();
    return { l: Math.round(b.left), t: Math.round(b.top), w: Math.round(b.width), h: Math.round(b.height), r: Math.round(b.right), b: Math.round(b.bottom) };
  };
  const footer = document.querySelector("footer");
  const btn = (label) => [...footer.querySelectorAll("button")].find((b) => (b.getAttribute("aria-label") || "").trim() === label);

  const out = { vp: [vw, vh], paneles: {} };

  for (const [label, key] of [["Estadísticas", "stats"], ["Ajustes de pista", "pistas"]]) {
    const b = btn(label);
    if (!b) { out[key] = "sin botón"; continue; }
    b.click();
    await wait(800);
    const dialogs = [...document.querySelectorAll("[role=dialog]")];
    const panel = dialogs.find((d) => d.getBoundingClientRect().height > 60);
    if (!panel) { out.paneles[key] = "sin panel"; b.click(); await wait(300); continue; }
    const rr = rect(panel);
    out.paneles[key] = {
      ...rr,
      fueraX: rr.l < -1 || rr.r > vw + 1,
      fueraY: rr.t < -1 || rr.b > vh + 1,
      scroll: [panel.scrollHeight, panel.clientHeight],
    };
    b.click();
    await wait(400);
  }
  return JSON.stringify(out, null, 1);
})()
