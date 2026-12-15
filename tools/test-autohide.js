// Comprueba que al no tocar se ocultan barra, reloj y paneles a la vez.
(async () => {
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const footer = document.querySelector("footer");
  const header = document.querySelector("header");
  const btn = (label) => [...footer.querySelectorAll("button")].find((b) => (b.getAttribute("aria-label") || "").trim() === label);
  const op = (el) => Number(getComputedStyle(el).opacity);
  const clockVisible = () =>
    [...footer.querySelectorAll("span")]
      .filter((s) => /^\d+:\d\d(:\d\d)?$/.test((s.textContent || "").trim()))
      .filter((s) => s.getBoundingClientRect().height > 2 && getComputedStyle(s).display !== "none")
      .length;

  const out = {};

  // 1) Abrir el panel de estadísticas y esperar sin tocar.
  btn("Estadísticas").click();
  await wait(900);
  const panelAbierto = [...document.querySelectorAll("[role=dialog]")].some((d) => d.getBoundingClientRect().height > 60);
  out.paso1 = { panelAbierto };

  // 2) La barra debe seguir visible justo después de abrirlo.
  await wait(2500);
  out.paso2 = { header: op(header), footer: op(footer) };

  // 3) Y ocultarse junto al panel pasados ~6 s sin tocar.
  await wait(4200);
  out.paso3 = {
    header: op(header),
    footer: op(footer),
    panelAbierto: [...document.querySelectorAll("[role=dialog]")].some((d) => d.getBoundingClientRect().height > 60),
    relojesVisibles: clockVisible(),
  };

  // 4) Un toque vuelve a mostrar solo la barra (sin paneles).
  window.dispatchEvent(new Event("touchstart"));
  await wait(700);
  out.paso4 = {
    header: op(header),
    footer: op(footer),
    panelAbierto: [...document.querySelectorAll("[role=dialog]")].some((d) => d.getBoundingClientRect().height > 60),
    relojesVisibles: clockVisible(),
  };

  return JSON.stringify(out, null, 1);
})()
