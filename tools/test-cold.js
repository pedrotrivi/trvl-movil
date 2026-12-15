// Abre un título por nombre desde Inicio y comprueba que el tiempo avanza.
(async () => {
  const target = "Guerra Mundial Z";
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const card = [...document.querySelectorAll("button")].find((b) => (b.textContent || "").includes(target));
  if (!card) return "no encontrado: " + target;
  card.click();
  await wait(2500);
  const dialog = document.querySelector("[role=dialog]");
  if (!dialog) return "sin detalle";
  const play = [...dialog.querySelectorAll("button")].find((b) => /^(Reanudar|Reproducir|Ver)/.test((b.textContent || "").trim()));
  if (!play) return "sin botón play: " + [...dialog.querySelectorAll("button")].map((b) => (b.textContent || "").trim()).join(" | ");
  play.click();

  const muestra = [];
  for (let i = 0; i < 10; i++) {
    await wait(1500);
    const footer = document.querySelector("footer");
    const pos = footer?.querySelector("input[type=range]")?.value ?? null;
    const txt = document.body.innerText;
    if (/No hay nada reproduciéndose/i.test(txt)) return "TOAST de error en paso " + i;
    if (/error_cod|source error/i.test(txt)) return "ERROR de fuente en paso " + i + ": " + txt.slice(0, 160);
    muestra.push(pos);
  }
  return JSON.stringify({ player: document.body.classList.contains("player-mode"), posiciones: muestra, avanza: muestra.filter(Boolean).length > 1 && Number(muestra.at(-1)) > Number(muestra[0]) });
})()
