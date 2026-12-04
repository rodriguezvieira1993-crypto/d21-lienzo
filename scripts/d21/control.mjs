// Cliente mínimo del protocolo de control de PhotoCraft (pruebas visuales del panel ATLAS).
// uso: node control.mjs <puerto> <archivoToken> '<json de pedidos [{method,params,espera}]>'
import net from "node:net";
import fs from "node:fs";
const [puerto, archTok, pedidosJson] = process.argv.slice(2);
const token = fs.readFileSync(archTok, "utf8").trim();
const pedidos = JSON.parse(pedidosJson);
const s = net.connect(Number(puerto), "127.0.0.1");
let buf = ""; const esperando = new Map(); let id = 0;
s.on("data", d => { buf += d; let i; while ((i = buf.indexOf("\n")) >= 0) { const l = buf.slice(0, i); buf = buf.slice(i + 1); const r = JSON.parse(l); esperando.get(r.id)?.(r); } });
const pedir = (method, params) => new Promise(ok => { const n = ++id; esperando.set(n, ok); s.write(JSON.stringify({ id: n, method, params }) + "\n"); });
s.on("connect", async () => {
  console.log(JSON.stringify(await pedir("auth", { token })));
  for (const p of pedidos) {
    const r = await pedir(p.method, p.params ?? {});
    console.log(p.method, JSON.stringify(r).slice(0, Number(process.env.LARGO || 1500)));
    if (p.espera) await new Promise(r => setTimeout(r, p.espera));
  }
  s.end();
});
