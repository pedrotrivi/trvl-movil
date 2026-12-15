// Prueba funcional de controles: pausa, salto, velocidad y reanudación.
(async () => {
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const footer = document.querySelector("footer");
  const btn = (label) => [...footer.querySelectorAll("button")].find((b) => (b.getAttribute("aria-label") || "").trim() === label);
  const seek = () => Number(footer.querySelector("input[type=range]")?.value ?? 0);
  const toast = () => (document.body.innerText.match(/No hay nada[^\n]*/i) || [null])[0];

  const out = { inicio: seek() };

  const pause = btn("Pausar");
  out.pausaBoton = !!pause;
  pause?.click();
  await wait(1500);
  out.trasPausa = { boton: btn("Reproducir") ? "Reproducir" : "?", pos: seek() };
  await wait(1200);
  out.pausadoEstable = seek();

  btn("Reproducir")?.click();
  await wait(1500);
  out.trasReanudar = seek();

  const fwd = btn("Avanzar 10 segundos");
  const antes = seek();
  fwd?.click();
  await wait(2000);
  out.salto = { antes, despues: seek(), delta: Math.round(seek() - antes) };

  out.toast = toast();
  out.error = /error|Error/.test(footer.innerText) ? footer.innerText.slice(0, 80) : null;
  return JSON.stringify(out, null, 1);
})()
