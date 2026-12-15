// Abre el reproductor con una película concreta y espera a que haya vídeo.
(async () => {
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const buttons = () => [...document.querySelectorAll("button")];
  const byText = (re, scope = document) =>
    [...scope.querySelectorAll("button")].find((b) => re.test((b.textContent || "").trim()));

  const card = buttons().find((b) => (b.textContent || "").includes("Terminator"));
  if (!card) return "sin tarjeta de Terminator";
  card.click();
  await wait(2200);

  const dialog = document.querySelector("[role=dialog]");
  if (!dialog) return "no se abrió el detalle";

  const play = byText(/^(Reanudar|Reproducir)/, dialog);
  if (!play) {
    return "sin botón de reproducir: " +
      [...dialog.querySelectorAll("button")].map((b) => (b.textContent || "").trim()).join(" | ");
  }
  play.click();
  await wait(9000);

  return JSON.stringify({
    player: document.body.classList.contains("player-mode"),
    footer: (document.querySelector("footer")?.innerText || "").slice(0, 100),
  });
})()
