// Opacidad efectiva (acumulada) del reloj y del panel tras el auto-ocultado.
(async () => {
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const eff = (el) => {
    let o = 1;
    let n = el;
    while (n) {
      o *= Number(getComputedStyle(n).opacity);
      n = n.parentElement;
    }
    return Math.round(o * 100) / 100;
  };
  const footer = document.querySelector("footer");
  const clocks = [...footer.querySelectorAll("span")].filter((s) => /^\d+:\d\d(:\d\d)?$/.test((s.textContent || "").trim()));

  const antes = clocks.map(eff);
  [...footer.querySelectorAll("button")].find((b) => b.getAttribute("aria-label") === "Ajustes de pista").click();
  await wait(800);
  const panel = document.querySelector('[aria-label="Ajustes de pista"]');
  const panelAbierto = panel ? eff(panel) : null;

  await wait(7000);
  return JSON.stringify({
    relojAntes: antes,
    panelAbierto,
    relojDespues: clocks.map(eff),
    panelDespues: document.querySelector('[aria-label="Ajustes de pista"]') ? "sigue en el DOM" : "cerrado",
  });
})()
