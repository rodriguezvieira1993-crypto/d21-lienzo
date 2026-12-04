// Launcher de mentira para mirar el panel ATLAS del Lienzo (fase 4) sin tocar nada real.
// /v1/fichas se le pide al launcher de verdad (solo lectura); /v1/laura se simula en memoria.
// uso: node launcher-simulado.mjs <carpetaLocalSimulada> <psdDePrueba>
import http from "node:http";
import fs from "node:fs";
import path from "node:path";
const [local, psd] = process.argv.slice(2);
const real = JSON.parse(fs.readFileSync(path.join(process.env.LOCALAPPDATA, "D21", "Lienzo", "canal.json"), "utf8"));
// Si el launcher de verdad está cerrado: fichas de ejemplo (nada de clientes reales).
const hoyIso = new Date().toISOString().slice(0, 10);
const ejemplo = { hoy: hoyIso, fichas: [
  ["e1", "Cliente de prueba A", "Post · Instagram", "Lanzamiento de la colección de verano"],
  ["e2", "Cliente de prueba B", "Carrusel dinámico · Instagram", "5 razones para elegirnos"],
  ["e3", "Cliente de prueba C", "Historia · Instagram", "Promoción del fin de semana"],
  ["e4", "Cliente de prueba A", "Post · Facebook", "Horario especial de diciembre"],
  ["e5", "Cliente de prueba D", "Post · Instagram", "Testimonio de un cliente feliz"],
].map(([id, cliente, detalle, titulo]) => ({ id: id + "-0000-0000", cliente, detalle, titulo, estado: "por_disenar", entrega: hoyIso, vistas: ["hoy", "semana", "asignadas"], copy: "Texto de ejemplo", ruta: "/" })) };
const llave = "simulada" + Math.random().toString(16).slice(2);
let max = 3, trabajos = [], arranque = Date.now();
const pedirReal = (ruta) => new Promise((ok, mal) => {
  const r = http.request({ host: "127.0.0.1", port: real.puerto, path: ruta, headers: { authorization: `Bearer ${real.llave}`, host: `127.0.0.1:${real.puerto}` } }, (res) => {
    let b = ""; res.on("data", (d) => (b += d)); res.on("end", () => ok([res.statusCode, b]));
  });
  r.on("error", mal); r.end();
});
async function sembrar() {
  let f;
  try { const [, b] = await pedirReal("/v1/fichas"); f = JSON.parse(b).fichas.slice(0, 4); } catch { f = ejemplo.fichas.slice(0, 4); }
  const t = (x, extra) => ({ id: "t-" + x.id.slice(0, 6), ficha: x.id, titulo: x.titulo, cliente: x.cliente, estado: "trabajando", paso: "", porcentaje: 0, carpeta: "C:/x", entregables: [], subida: null, creado: 1, ...extra });
  trabajos = [
    t(f[1], { paso: "Ajustando el color de la foto", porcentaje: 78 }),
    t(f[0], { estado: "lista", paso: "Lista", porcentaje: 100, psd, entregables: ["01.png", "02.png"], notas: "Post armado por capas con la paleta del cliente. Falta la foto real del producto: dejé un marcador declarado." }),
    t(f[2], { paso: "Carrusel · lámina 3 de 6", porcentaje: 52 }),
    t(f[3], { estado: "en_cola", paso: "En espera" }),
  ];
  trabajos.push(trabajos.splice(1, 1)[0]);
  // A los 40 s el carrusel termina: el Lienzo debe abrirlo solo como pestaña.
  setTimeout(() => { const c = trabajos.find((x) => x.paso.startsWith("Carrusel")); if (c) Object.assign(c, { estado: "lista", paso: "Lista", porcentaje: 100, psd, entregables: ["01.png"], notas: "Carrusel de prueba terminado." }); console.log("carrusel listo"); }, 40000);
}
const estado = () => {
  const s = (Date.now() - arranque) / 1000;
  for (const t of trabajos) if (t.estado === "trabajando") t.porcentaje = Math.min(99, Math.round(t.porcentaje + 0.3));
  return { max, listo_para_laura: true, trabajos };
};
await sembrar();
const srv = http.createServer(async (req, res) => {
  const responder = (c, v) => { res.writeHead(c, { "content-type": "application/json" }); res.end(JSON.stringify(v)); };
  if (req.headers.authorization !== `Bearer ${llave}`) return responder(403, { error: "no_autorizado" });
  let cuerpo = ""; for await (const d of req) cuerpo += d;
  const datos = cuerpo ? JSON.parse(cuerpo) : {};
  const u = req.url.split("?")[0];
  if (u === "/v1/fichas") {
    try { const [c, b] = await pedirReal(u); res.writeHead(c, { "content-type": "application/json" }); return res.end(b); }
    catch { return responder(200, ejemplo); }
  }
  if (u === "/v1/laura" && req.method === "GET") return responder(200, estado());
  if (u === "/v1/laura") { for (const f of datos.fichas || []) trabajos.push({ id: "n-" + f.id.slice(0, 6), ficha: f.id, titulo: f.titulo, cliente: f.cliente, estado: "en_cola", paso: "En espera", porcentaje: 0, entregables: [], subida: null }); console.log("encolar", (datos.fichas || []).length); return responder(200, estado()); }
  if (u === "/v1/laura/max") { max = datos.max; return responder(200, estado()); }
  const m = u.match(/^\/v1\/laura\/([^/]+)\/(\w+)$/);
  if (m) {
    const t = trabajos.find((x) => x.id === m[1]);
    console.log(m[2], m[1], JSON.stringify(datos));
    if (m[2] === "cancelar") { t.estado = "cancelada"; t.paso = "Cancelada"; }
    if (m[2] === "quitar") trabajos = trabajos.filter((x) => x !== t);
    if (m[2] === "subir") { t.subida = "subiendo"; setTimeout(() => (t.subida = "subida"), 4000); }
    return responder(200, estado());
  }
  responder(404, { error: "no_existe" });
});
srv.listen(0, "127.0.0.1", () => {
  const puerto = srv.address().port;
  fs.mkdirSync(path.join(local, "D21", "Lienzo"), { recursive: true });
  fs.writeFileSync(path.join(local, "D21", "Lienzo", "canal.json"), JSON.stringify({ puerto, llave, launcher: "simulado" }));
  console.log("simulado en", puerto);
});
