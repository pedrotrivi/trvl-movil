// Cliente CDP mínimo sobre WebSocket para inspeccionar el WebView de TRVideos.
// Uso: node cdp.mjs "<expresion JS>"  -> imprime el resultado de Runtime.evaluate
import { readFileSync } from "node:fs";

const raw = process.argv.slice(2).join(" ") || "1+1";
const expression = raw.startsWith("@")
  ? readFileSync(raw.slice(1), "utf8")
  : raw;

const targets = await (await fetch("http://127.0.0.1:9222/json/list")).json();
const page = targets.find((t) => t.type === "page") ?? targets[0];
if (!page) {
  console.error("sin targets CDP");
  process.exit(1);
}

const ws = new WebSocket(page.webSocketDebuggerUrl);
let id = 0;
const pending = new Map();

function send(method, params = {}) {
  const messageId = ++id;
  ws.send(JSON.stringify({ id: messageId, method, params }));
  return new Promise((resolve, reject) => pending.set(messageId, { resolve, reject }));
}

ws.addEventListener("message", (event) => {
  const data = JSON.parse(event.data);
  if (data.id && pending.has(data.id)) {
    const { resolve, reject } = pending.get(data.id);
    pending.delete(data.id);
    if (data.error) reject(new Error(JSON.stringify(data.error)));
    else resolve(data.result);
  }
});

ws.addEventListener("open", async () => {
  try {
    await send("Runtime.enable");
    const result = await send("Runtime.evaluate", {
      expression,
      returnByValue: true,
      awaitPromise: true,
      userGesture: true,
    });
    if (result.exceptionDetails) {
      console.error("EXCEPCION:", JSON.stringify(result.exceptionDetails.exception?.description ?? result.exceptionDetails));
      process.exit(2);
    }
    const value = result.result?.value;
    console.log(typeof value === "string" ? value : JSON.stringify(value, null, 2));
    process.exit(0);
  } catch (error) {
    console.error("ERROR:", error.message);
    process.exit(3);
  }
});

ws.addEventListener("error", (event) => {
  console.error("WS error:", event.message ?? "desconocido");
  process.exit(4);
});

setTimeout(() => {
  console.error("timeout CDP");
  process.exit(5);
}, 20000);
