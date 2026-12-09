//! D21 LIENZO · EL PANEL ATLAS (código de D21, no de PhotoCraft; Fase 3 del plan «Laura dentro de
//! PhotoCraft»).
//!
//! Enseña las fichas de diseño de ATLAS (Hoy · Semana · Asignadas) para elegir varias y mandárselas
//! a Laura (Fase 4): el launcher la arranca por cada ficha, hasta N a la vez; aquí se ve el paso y el
//! porcentaje de cada pieza, la pieza terminada se abre sola como pestaña nueva y desde aquí se sube
//! a la ficha de ATLAS (pasa a revisión de arte del PM). El Lienzo nunca habla con ATLAS ni guarda su clave: le pide las
//! fichas al D21 Launcher por su canal privado (`127.0.0.1`, puerto y llave en
//! `%LOCALAPPDATA%\D21\Lienzo\canal.json`, que el launcher reescribe cada vez que arranca).
//!
//! La pestaña «Laura» (Fase 5) es el chat con Laura sobre el documento abierto: `d21_atlas/chat.rs`.
//!
//! Todo vive en este archivo para que la fusión semanal con PhotoCraft no choque: fuera de aquí solo
//! hay una línea en el registro de paneles, dos comandos y el título del menú «ATLAS».

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use egui::{Color32, RichText};
use serde_json::{Value, json};

use crate::PhotocraftApp;

mod chat;

/// ATLAS en internet: «Abrir ATLAS» y «Abrir en ATLAS» (la ruta de cada ficha va detrás).
pub const ATLAS_URL: &str = "https://atlas-app.7iw1lw.easypanel.host";

/// Cada cuánto se vuelven a pedir las fichas mientras el panel está abierto.
const REFRESCO: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Vista {
    Hoy,
    Semana,
    Asignadas,
}

impl Vista {
    const TODAS: [Vista; 3] = [Vista::Hoy, Vista::Semana, Vista::Asignadas];
    fn clave(self) -> &'static str {
        match self {
            Vista::Hoy => "hoy",
            Vista::Semana => "semana",
            Vista::Asignadas => "asignadas",
        }
    }
    fn nombre(self) -> &'static str {
        match self {
            Vista::Hoy => "Hoy",
            Vista::Semana => "Semana",
            Vista::Asignadas => "Asignadas",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Ficha {
    id: String,
    titulo: String,
    cliente: String,
    detalle: String,
    estado: String,
    entrega: Option<String>,
    vistas: Vec<String>,
    copy: Option<String>,
    caption: Option<String>,
    brief: Option<String>,
    indicacion: Option<String>,
    nota_pm: Option<String>,
    vuelta: Option<u64>,
    marca: Option<String>,
    ruta: String,
}

enum Carga {
    Nada,
    Cargando,
    Lista { hoy: String, fichas: Vec<Ficha> },
    Error(String),
}

/// Un trabajo de Laura tal como lo cuenta el launcher (`GET /v1/laura`).
#[derive(Clone, Debug, PartialEq)]
struct Trabajo {
    id: String,
    ficha: String,
    titulo: String,
    cliente: String,
    estado: String,
    paso: String,
    porcentaje: u8,
    psd: Option<String>,
    entregables: usize,
    notas: Option<String>,
    error: Option<String>,
    subida: Option<String>,
    subida_error: Option<String>,
}

impl Trabajo {
    fn en_curso(&self) -> bool {
        matches!(self.estado.as_str(), "en_cola" | "trabajando") || self.subida.as_deref() == Some("subiendo")
    }
}

struct Laura {
    max: u8,
    /// Hay Claude Code y el agente de Laura en esta computadora.
    lista: bool,
    trabajos: Vec<Trabajo>,
}

struct Estado {
    carga: Carga,
    ultima: Option<Instant>,
    pidiendo: bool,
    vista: Vista,
    elegidas: HashSet<String>,
    abierta: Option<String>,
    /// None = todavía no se sabe; Some(Err) = el launcher no tiene a Laura (versión vieja o cerrado).
    laura: Option<Result<Laura, String>>,
    laura_ultima: Option<Instant>,
    laura_pidiendo: bool,
    /// Lo que respondió el launcher a la última orden, si fue un error.
    laura_aviso: Option<String>,
    /// Piezas ya abiertas como pestaña (o que estaban listas al abrir el panel).
    abiertos: HashSet<String>,
    /// La nota para el PM de cada pieza lista, mientras se escribe.
    notas: HashMap<String, String>,
    /// La pestaña «Laura» (el chat) en vez de «Fichas».
    pestana_chat: bool,
}

fn estado() -> std::sync::MutexGuard<'static, Estado> {
    static E: OnceLock<Mutex<Estado>> = OnceLock::new();
    E.get_or_init(|| {
        Mutex::new(Estado {
            carga: Carga::Nada,
            ultima: None,
            pidiendo: false,
            vista: Vista::Hoy,
            elegidas: HashSet::new(),
            abierta: None,
            laura: None,
            laura_ultima: None,
            laura_pidiendo: false,
            laura_aviso: None,
            abiertos: HashSet::new(),
            notas: HashMap::new(),
            pestana_chat: false,
        })
    })
    .lock()
    .unwrap_or_else(|p| p.into_inner())
}

// ─────────────────────────── El canal con el D21 Launcher ───────────────────────────

const SIN_LAUNCHER: &str = "Abre el D21 Launcher para ver tus fichas de ATLAS.";

fn canal() -> Result<(u16, String), String> {
    let base = std::env::var("LOCALAPPDATA").map_err(|_| SIN_LAUNCHER.to_string())?;
    let texto = std::fs::read_to_string(std::path::Path::new(&base).join("D21").join("Lienzo").join("canal.json"))
        .map_err(|_| SIN_LAUNCHER.to_string())?;
    let v: Value = serde_json::from_str(&texto).map_err(|_| SIN_LAUNCHER.to_string())?;
    let puerto = v["puerto"].as_u64().and_then(|p| u16::try_from(p).ok()).ok_or(SIN_LAUNCHER)?;
    let llave = v["llave"].as_str().ok_or(SIN_LAUNCHER)?.to_string();
    Ok((puerto, llave))
}

/// Separa estado, cabeceras y cuerpo de una respuesta HTTP/1.1 (con o sin `chunked`).
fn leer_respuesta(bruto: &[u8]) -> Option<(u16, Vec<u8>)> {
    let fin = bruto.windows(4).position(|w| w == b"\r\n\r\n")?;
    let cabeza = std::str::from_utf8(&bruto[..fin]).ok()?;
    let estado: u16 = cabeza.split_whitespace().nth(1)?.parse().ok()?;
    let cuerpo = &bruto[fin + 4..];
    let chunked = cabeza.lines().any(|l| {
        let l = l.to_ascii_lowercase();
        l.starts_with("transfer-encoding:") && l.contains("chunked")
    });
    if !chunked {
        return Some((estado, cuerpo.to_vec()));
    }
    let mut salida = Vec::new();
    let mut resto = cuerpo;
    loop {
        let linea = resto.windows(2).position(|w| w == b"\r\n")?;
        let largo = usize::from_str_radix(std::str::from_utf8(&resto[..linea]).ok()?.split(';').next()?.trim(), 16).ok()?;
        resto = &resto[linea + 2..];
        if largo == 0 {
            return Some((estado, salida));
        }
        salida.extend_from_slice(resto.get(..largo)?);
        resto = resto.get(largo + 2..)?;
    }
}

fn get(ruta: &str) -> Result<(u16, Value), String> {
    pedir("GET", ruta, None)
}

fn post(ruta: &str, cuerpo: &Value) -> Result<(u16, Value), String> {
    pedir("POST", ruta, Some(cuerpo))
}

fn pedir(metodo: &str, ruta: &str, cuerpo: Option<&Value>) -> Result<(u16, Value), String> {
    let (puerto, llave) = canal()?;
    let dir = SocketAddr::from(([127, 0, 0, 1], puerto));
    let mut s = TcpStream::connect_timeout(&dir, Duration::from_secs(3)).map_err(|_| SIN_LAUNCHER.to_string())?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(40)));
    let cuerpo = cuerpo.map(Value::to_string).unwrap_or_default();
    write!(
        s,
        "{metodo} {ruta} HTTP/1.1\r\nHost: 127.0.0.1:{puerto}\r\nAuthorization: Bearer {llave}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{cuerpo}",
        cuerpo.len()
    )
    .map_err(|_| SIN_LAUNCHER.to_string())?;
    let mut bruto = Vec::new();
    s.read_to_end(&mut bruto).map_err(|_| "El D21 Launcher no respondió a tiempo.".to_string())?;
    let (estado, cuerpo) = leer_respuesta(&bruto).ok_or("Respuesta rara del D21 Launcher.")?;
    Ok((estado, serde_json::from_slice(&cuerpo).unwrap_or(Value::Null)))
}

fn texto(v: &Value) -> Option<String> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

fn ficha_de(v: &Value) -> Option<Ficha> {
    Some(Ficha {
        id: texto(&v["id"])?,
        titulo: texto(&v["titulo"]).unwrap_or_default(),
        cliente: texto(&v["cliente"]).unwrap_or_default(),
        detalle: texto(&v["detalle"]).unwrap_or_default(),
        estado: texto(&v["estado"]).unwrap_or_default(),
        entrega: texto(&v["entrega"]),
        vistas: v["vistas"].as_array().map(|a| a.iter().filter_map(texto).collect()).unwrap_or_default(),
        copy: texto(&v["copy"]),
        caption: texto(&v["caption"]),
        brief: texto(&v["brief"]),
        indicacion: texto(&v["indicacion"]),
        nota_pm: texto(&v["devolucion"]["nota"]),
        vuelta: v["devolucion"]["vuelta"].as_u64(),
        marca: texto(&v["marca"]["carpeta"]),
        ruta: texto(&v["ruta"]).unwrap_or_default(),
    })
}

fn fichas_de(v: &Value) -> Option<(String, Vec<Ficha>)> {
    let hoy = texto(&v["hoy"])?;
    let fichas = v["fichas"].as_array()?.iter().filter_map(ficha_de).collect();
    Some((hoy, fichas))
}

fn pedir_fichas() -> Result<(String, Vec<Ficha>), String> {
    let (estado, v) = get("/v1/fichas")?;
    match estado {
        200 => fichas_de(&v).ok_or_else(|| "Las fichas llegaron incompletas.".to_string()),
        401 => Err("Conecta el D21 Launcher a ATLAS (en el launcher: Ajustes › Conectar).".into()),
        403 => Err(texto(&v["error"]).filter(|e| e.contains(' ')).unwrap_or_else(|| "Tu cargo todavía no usa el D21 Lienzo.".into())),
        503 => Err("Sin conexión con ATLAS. Revisa el internet.".into()),
        n => Err(format!("No pude traer las fichas (código {n}).")),
    }
}

fn lanzar(e: &mut Estado, ctx: &egui::Context) {
    e.pidiendo = true;
    e.ultima = Some(Instant::now());
    if !matches!(e.carga, Carga::Lista { .. }) {
        e.carga = Carga::Cargando;
    }
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let r = pedir_fichas();
        let mut e = estado();
        e.pidiendo = false;
        match r {
            Ok((hoy, fichas)) => {
                let ids: HashSet<&str> = fichas.iter().map(|f| f.id.as_str()).collect();
                e.elegidas.retain(|id| ids.contains(id.as_str()));
                e.carga = Carga::Lista { hoy, fichas };
            }
            // Con fichas ya en pantalla, un fallo pasajero no las borra.
            Err(m) if !matches!(e.carga, Carga::Lista { .. }) => e.carga = Carga::Error(m),
            Err(_) => {}
        }
        ctx.request_repaint();
    });
}

// ─────────────────────────── Laura (por el launcher) ───────────────────────────

fn trabajo_de(v: &Value) -> Option<Trabajo> {
    Some(Trabajo {
        id: texto(&v["id"])?,
        ficha: texto(&v["ficha"]).unwrap_or_default(),
        titulo: texto(&v["titulo"]).unwrap_or_default(),
        cliente: texto(&v["cliente"]).unwrap_or_default(),
        estado: texto(&v["estado"]).unwrap_or_default(),
        paso: texto(&v["paso"]).unwrap_or_default(),
        porcentaje: v["porcentaje"].as_u64().map_or(0, |n| n.min(100) as u8),
        psd: texto(&v["psd"]),
        entregables: v["entregables"].as_array().map_or(0, Vec::len),
        notas: texto(&v["notas"]),
        error: texto(&v["error"]),
        subida: texto(&v["subida"]),
        subida_error: texto(&v["subida_error"]),
    })
}

fn laura_de(v: &Value) -> Option<Laura> {
    Some(Laura {
        max: v["max"].as_u64().map_or(3, |n| n.clamp(1, 5) as u8),
        lista: v["listo_para_laura"].as_bool().unwrap_or(false),
        trabajos: v["trabajos"].as_array()?.iter().filter_map(trabajo_de).collect(),
    })
}

/// Lo que el launcher necesita de cada ficha para el encargo de Laura.
fn encargo_de(f: &Ficha) -> Value {
    json!({
        "id": f.id, "titulo": f.titulo, "cliente": f.cliente, "detalle": f.detalle, "entrega": f.entrega,
        "copy": f.copy, "caption": f.caption, "brief": f.brief, "indicacion": f.indicacion,
        "nota_pm": f.nota_pm, "vuelta": f.vuelta, "marca": f.marca, "ruta": f.ruta,
    })
}

/// Una respuesta del launcher sobre Laura: su estado, o el error para mostrar.
fn respuesta_laura(r: Result<(u16, Value), String>) -> Result<Laura, String> {
    let (codigo, v) = r?;
    match codigo {
        200 => laura_de(&v).ok_or_else(|| "Respuesta rara del D21 Launcher.".to_string()),
        404 => Err("Actualiza el D21 Launcher para trabajar con Laura.".into()),
        _ => Err(texto(&v["mensaje"]).unwrap_or_else(|| format!("El D21 Launcher respondió {codigo}."))),
    }
}

/// Pide (o manda) algo de Laura en segundo plano y deja el resultado en el estado.
fn laura_en_fondo(e: &mut Estado, ctx: &egui::Context, orden: Option<(String, Value)>) {
    e.laura_pidiendo = true;
    e.laura_ultima = Some(Instant::now());
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let es_orden = orden.is_some();
        let r = respuesta_laura(match &orden {
            Some((ruta, cuerpo)) => post(ruta, cuerpo),
            None => get("/v1/laura"),
        });
        let mut e = estado();
        e.laura_pidiendo = false;
        match r {
            Ok(l) => {
                if e.laura.is_none() || matches!(e.laura, Some(Err(_))) {
                    // Lo que ya estaba listo al abrir el panel no se vuelve a abrir solo.
                    for t in l.trabajos.iter().filter(|t| t.estado == "lista") {
                        e.abiertos.insert(t.id.clone());
                    }
                }
                e.laura = Some(Ok(l));
                if es_orden {
                    e.laura_aviso = None;
                }
            }
            Err(m) if es_orden => e.laura_aviso = Some(m),
            Err(m) => e.laura = Some(Err(m)),
        }
        ctx.request_repaint();
    });
}

/// Cada cuánto se pregunta por Laura: seguido mientras trabaja, de vez en cuando si no.
fn ritmo_laura(e: &Estado) -> Duration {
    match &e.laura {
        Some(Ok(l)) if l.trabajos.iter().any(Trabajo::en_curso) => Duration::from_secs(2),
        _ => Duration::from_secs(30),
    }
}

// ─────────────────────────── Fechas ───────────────────────────

/// Días desde 1970-01-01 de un `YYYY-MM-DD` (calendario civil).
fn dias(fecha: &str) -> Option<i64> {
    let mut p = fecha.get(..10)?.split('-');
    let (y, m, d): (i64, i64, i64) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?);
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

const MESES: [&str; 12] = ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic"];

/// «Entrega hoy», «Venció hace 3 días», «Entrega 5 dic» y si es urgente (vencida u hoy).
fn entrega_texto(entrega: Option<&str>, hoy: &str) -> (String, i8) {
    let Some(e) = entrega else { return ("Sin fecha".into(), 0) };
    let (Some(a), Some(b)) = (dias(e), dias(hoy)) else { return (e.to_string(), 0) };
    match a - b {
        n if n < -1 => (format!("Venció hace {} días", -n), 2),
        -1 => ("Venció ayer".into(), 2),
        0 => ("Entrega hoy".into(), 1),
        1 => ("Entrega mañana".into(), 0),
        _ => {
            let mes = e.get(5..7).and_then(|m| m.parse::<usize>().ok()).and_then(|m| MESES.get(m.wrapping_sub(1)));
            let dia = e.get(8..10).map(|d| d.trim_start_matches('0')).unwrap_or("");
            (format!("Entrega {dia} {}", mes.copied().unwrap_or("")), 0)
        }
    }
}

fn estado_texto(f: &Ficha) -> String {
    match f.estado.as_str() {
        "devuelta" => f.vuelta.map_or("Devuelta por el PM".into(), |v| format!("Devuelta por el PM · vuelta {v}")),
        "del_mes_anterior" => "Del mes anterior".into(),
        _ => "Por diseñar".into(),
    }
}

fn recortar(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    format!("{}…", s.chars().take(max).collect::<String>().trim_end())
}

// ─────────────────────────── El panel ───────────────────────────

const AZUL: Color32 = Color32::from_rgb(0x56, 0x7f, 0xe9);
const ROJO: Color32 = Color32::from_rgb(0xf8, 0x71, 0x71);
const AMBAR: Color32 = Color32::from_rgb(0xfb, 0xbf, 0x24);

/// Lo que el panel pide hacer fuera del candado del estado.
enum Accion {
    Abrir(String),
    /// Abrir el PSD que dejó Laura como pestaña nueva.
    AbrirPieza(String),
}

/// El cuerpo del panel ATLAS (registro de paneles: `atlas`).
pub(crate) fn panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let mut acciones: Vec<Accion> = Vec::new();
    {
        let mut e = estado();
        if !e.pidiendo && e.ultima.is_none_or(|t| t.elapsed() > REFRESCO) {
            lanzar(&mut e, &ctx);
        }
        if !e.laura_pidiendo && e.laura_ultima.is_none_or(|t| t.elapsed() > ritmo_laura(&e)) {
            laura_en_fondo(&mut e, &ctx, None);
        }
        // Lo que Laura terminó desde la última vez se abre solo, una vez.
        let nuevas: Vec<(String, String)> = match &e.laura {
            Some(Ok(l)) => l
                .trabajos
                .iter()
                .filter(|t| t.estado == "lista" && !e.abiertos.contains(&t.id))
                .filter_map(|t| t.psd.clone().map(|p| (t.id.clone(), p)))
                .collect(),
            _ => vec![],
        };
        for (id, psd) in nuevas {
            e.abiertos.insert(id);
            acciones.push(Accion::AbrirPieza(psd));
        }
        pestanas(&mut e, ui);
        if !e.pestana_chat {
            cuerpo(&mut e, ui, &ctx, &mut acciones);
        }
        // Vista memorizada: volver se pide por el runtime de craft (con el de egui el panel repetía
        // su dibujo viejo y el progreso de Laura no se movía hasta tocar la ventana).
        craft::ui::runtime::frame::request_repaint_after(&ctx, ritmo_laura(&e).min(REFRESCO).as_secs_f64());
    }
    // El chat toma su propio candado: el del panel ya está suelto.
    if estado().pestana_chat {
        chat::panel(app, ui, &ctx);
    }
    for a in acciones {
        match a {
            Accion::Abrir(url) => {
                crate::links::open(app, &ctx, &url);
            }
            Accion::AbrirPieza(psd) => abrir_pieza(app, &psd),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn abrir_pieza(app: &mut PhotocraftApp, psd: &str) {
    if let Err(m) = app.open_path(psd) {
        estado().laura_aviso = Some(format!("No pude abrir la pieza: {m}"));
    }
}

#[cfg(target_arch = "wasm32")]
fn abrir_pieza(_app: &mut PhotocraftApp, _psd: &str) {}

/// «Fichas» · «Laura»: las fichas de ATLAS o el chat con Laura sobre el documento abierto.
/// La nota para el PM al subir. Campo de craft: con `egui::TextEdit` los atajos de una letra del
/// programa (M, L, E…) se comían lo que se escribía.
fn campo_nota(ui: &mut egui::Ui, nota: &mut String) {
    use craft::ui::contract::{Bind, Props as _, Show as _, Sizing};
    use craft::ui::runtime::env::Label;
    craft::ui::text::TextField::new(Label::from("Nota para el PM".to_string()), Bind::bound(nota))
        .placeholder(Label::from("Nota para el PM (opcional)".to_string()))
        .sizing(Sizing::FillWidth)
        .show(ui);
}

fn pestanas(e: &mut Estado, ui: &mut egui::Ui) {
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        if ui.add(egui::Button::new("Fichas").selected(!e.pestana_chat)).clicked() {
            e.pestana_chat = false;
        }
        if ui.add(egui::Button::new("Laura").selected(e.pestana_chat)).on_hover_text("Habla con Laura sobre este documento").clicked() {
            e.pestana_chat = true;
        }
    });
    ui.separator();
}

fn cuerpo(e: &mut Estado, ui: &mut egui::Ui, ctx: &egui::Context, acciones: &mut Vec<Accion>) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Tus fichas de ATLAS").strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let b = ui.add_enabled(!e.pidiendo, egui::Button::new(if e.pidiendo { "Actualizando…" } else { "Actualizar" }));
            if b.clicked() {
                lanzar(e, ctx);
            }
        });
    });
    ui.add_space(4.0);

    let (hoy, fichas) = match &e.carga {
        Carga::Nada | Carga::Cargando => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Trayendo tus fichas…");
            });
            return;
        }
        Carga::Error(m) => {
            ui.add(egui::Label::new(m.as_str()).wrap());
            ui.add_space(6.0);
            if ui.button("Reintentar").clicked() {
                lanzar(e, ctx);
            }
            return;
        }
        Carga::Lista { hoy, fichas } => (hoy.clone(), fichas.clone()),
    };

    // Hoy · Semana · Asignadas, con su número.
    ui.horizontal(|ui| {
        for v in Vista::TODAS {
            let n = fichas.iter().filter(|f| f.vistas.iter().any(|x| x == v.clave())).count();
            if ui.add(egui::Button::new(format!("{} {n}", v.nombre())).selected(e.vista == v)).clicked() {
                e.vista = v;
            }
        }
    });
    let visibles: Vec<&Ficha> = fichas.iter().filter(|f| f.vistas.iter().any(|x| x == e.vista.clave())).collect();
    ui.horizontal(|ui| {
        let todas = !visibles.is_empty() && visibles.iter().all(|f| e.elegidas.contains(&f.id));
        if !visibles.is_empty() && ui.button(if todas { "Quitar todas" } else { "Elegir todas" }).clicked() {
            for f in &visibles {
                if todas {
                    e.elegidas.remove(&f.id);
                } else {
                    e.elegidas.insert(f.id.clone());
                }
            }
        }
    });
    ui.separator();

    // Lo que ocupa el pie: cuántas elegidas, «Laura hace N a la vez», el botón y un aviso.
    let alto_pie = 118.0;
    let id_lista = ui.make_persistent_id("d21-atlas-fichas");
    sanear_scroll(ui.ctx(), id_lista);
    let salida = egui::ScrollArea::vertical()
        .id_salt("d21-atlas-fichas")
        .auto_shrink([false, false])
        .max_height(alto_lista(ui.available_height(), alto_pie))
        .show(ui, |ui| {
            seccion_laura(e, ui, ctx, acciones);
            if visibles.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new("No hay fichas en esta vista.").weak());
            }
            for f in visibles {
                tarjeta(e, ui, f, &hoy, acciones);
                ui.add_space(4.0);
            }
        });
    sanear_scroll(ui.ctx(), salida.id);

    ui.separator();
    pie(e, ui, ctx, &fichas);
}

/// Alto de la lista de fichas. Abierto como ventanita desde la columna de iconos, el panel no
/// tiene alto disponible finito: con ese valor la posición del scroll se volvía NaN, quedaba
/// guardada en `ui.ron` y la lista salía vacía para siempre (Alejandro, 2026-12-08).
const ALTO_LISTA_FLOTANTE: f32 = 360.0;

fn alto_lista(disponible: f32, alto_pie: f32) -> f32 {
    if disponible.is_finite() { (disponible - alto_pie).max(80.0) } else { ALTO_LISTA_FLOTANTE }
}

/// Una posición de scroll guardada que no es un número (NaN o infinita) vuelve a cero, para que
/// una configuración ya dañada se cure sola al abrir el panel.
fn sanear_scroll(ctx: &egui::Context, id: egui::Id) {
    if let Some(mut estado) = egui::scroll_area::State::load(ctx, id) {
        if !estado.offset.is_finite() {
            estado.offset = egui::Vec2::ZERO;
            estado.store(ctx, id);
        }
    }
}

/// «3 fichas elegidas · Laura hace [3] a la vez» y «Ejecutar con Laura (3)».
fn pie(e: &mut Estado, ui: &mut egui::Ui, ctx: &egui::Context, fichas: &[Ficha]) {
    let n = e.elegidas.len();
    let (lista, max, problema) = match &e.laura {
        Some(Ok(l)) => (l.lista, l.max, (!l.lista).then(|| "Laura no está instalada en esta computadora (falta Claude Code o su agente).".to_string())),
        Some(Err(m)) => (false, 3, Some(m.clone())),
        None => (false, 3, Some("Preguntando por Laura al D21 Launcher…".into())),
    };
    // Una cosa por línea: en un panel angosto, todo en una fila empujaba el panel fuera de la pantalla.
    ui.label(match n {
        0 => "Elige una o varias fichas.".to_string(),
        1 => "1 ficha elegida".to_string(),
        n => format!("{n} fichas elegidas"),
    });
    if lista {
        ui.horizontal(|ui| {
            ui.label("Laura hace");
            let mut m = max;
            egui::ComboBox::from_id_salt("d21-laura-max")
                .width(42.0)
                .selected_text(m.to_string())
                .show_ui(ui, |ui| {
                    for k in 1..=5u8 {
                        ui.selectable_value(&mut m, k, k.to_string());
                    }
                });
            ui.label(if m == 1 { "a la vez (una por una)" } else { "a la vez" });
            if m != max && !e.laura_pidiendo {
                laura_en_fondo(e, ctx, Some(("/v1/laura/max".into(), json!({ "max": m }))));
            }
        });
    }
    let texto_boton = if n > 0 { format!("Ejecutar con Laura ({n})") } else { "Ejecutar con Laura".into() };
    let b = ui.add_enabled(lista && n > 0 && !e.laura_pidiendo, egui::Button::new(texto_boton));
    let b = match &problema {
        Some(p) => b.on_disabled_hover_text(p.as_str()),
        None => b.on_disabled_hover_text("Elige una o varias fichas."),
    };
    if b.clicked() {
        let encargos: Vec<Value> = fichas.iter().filter(|f| e.elegidas.contains(&f.id)).map(encargo_de).collect();
        e.elegidas.clear();
        laura_en_fondo(e, ctx, Some(("/v1/laura".into(), json!({ "fichas": encargos }))));
    }
    if let Some(a) = &e.laura_aviso {
        ui.add(egui::Label::new(RichText::new(a.as_str()).small().color(ROJO)).wrap());
    }
}

/// «Laura está trabajando»: una fila por pieza con su barra, o lo que quedó listo para revisar y subir.
fn seccion_laura(e: &mut Estado, ui: &mut egui::Ui, ctx: &egui::Context, acciones: &mut Vec<Accion>) {
    let trabajos = match &e.laura {
        Some(Ok(l)) if !l.trabajos.is_empty() => l.trabajos.clone(),
        _ => return,
    };
    let cabeza = cabeza_laura(&trabajos);
    ui.label(RichText::new(cabeza).strong());
    ui.add_space(2.0);
    for t in trabajos.iter().rev() {
        trabajo_ui(e, ui, ctx, t, acciones);
        ui.add_space(3.0);
    }
    ui.separator();
}

/// «Laura está trabajando en 2 · 1 en espera · 1 lista».
fn cabeza_laura(trabajos: &[Trabajo]) -> String {
    let cuenta = |e: &str| trabajos.iter().filter(|t| t.estado == e).count();
    let (activos, espera, listas) = (cuenta("trabajando"), cuenta("en_cola"), cuenta("lista"));
    let mut partes = vec![if activos > 0 { format!("Laura está trabajando en {activos}") } else { "Laura".to_string() }];
    if espera > 0 {
        partes.push(format!("{espera} en espera"));
    }
    if listas > 0 {
        partes.push(format!("{listas} {}", if listas == 1 { "lista" } else { "listas" }));
    }
    partes.join(" · ")
}

fn trabajo_ui(e: &mut Estado, ui: &mut egui::Ui, ctx: &egui::Context, t: &Trabajo, acciones: &mut Vec<Accion>) {
    let orden = |accion: &str| (format!("/v1/laura/{}/{accion}", t.id), json!({}));
    let mut mandar: Option<(String, Value)> = None;
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let cabeza = if t.cliente.is_empty() { recortar(&t.titulo, 70) } else { format!("{} · {}", t.cliente, recortar(&t.titulo, 60)) };
        ui.label(RichText::new(cabeza).small());
        match t.estado.as_str() {
            "trabajando" => {
                ui.add(
                    egui::ProgressBar::new(f32::from(t.porcentaje) / 100.0)
                        .desired_height(14.0)
                        .text(RichText::new(format!("{}% · {}", t.porcentaje, recortar(&t.paso, 60))).small()),
                );
                if ui.small_button("Cancelar").clicked() {
                    mandar = Some(orden("cancelar"));
                }
            }
            "en_cola" => {
                ui.add(egui::Label::new(RichText::new("En espera: empieza cuando termine otra").small().weak()).wrap());
                if ui.small_button("Cancelar").clicked() {
                    mandar = Some(orden("cancelar"));
                }
            }
            "lista" => {
                let subida = t.subida.as_deref();
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Lista").small().strong().color(AZUL));
                    match subida {
                        Some("subida") => {
                            ui.label(RichText::new("· subida a la ficha, en revisión de arte").small().weak());
                        }
                        Some("subiendo") => {
                            ui.spinner();
                            ui.label(RichText::new("Subiendo a la ficha…").small().weak());
                        }
                        _ => {}
                    }
                });
                if let Some(n) = &t.notas {
                    ui.add(egui::Label::new(RichText::new(recortar(n, 400)).small().weak()).wrap());
                }
                ui.horizontal_wrapped(|ui| {
                    if let Some(p) = &t.psd
                        && ui.small_button("Abrir").clicked()
                    {
                        acciones.push(Accion::AbrirPieza(p.clone()));
                    }
                    if ui.small_button("Carpeta").clicked() {
                        mandar = Some(orden("carpeta"));
                    }
                    if subida == Some("subida") && ui.small_button("Quitar de la lista").clicked() {
                        mandar = Some(orden("quitar"));
                    }
                });
                if !matches!(subida, Some("subida") | Some("subiendo")) {
                    if let Some(err) = &t.subida_error {
                        ui.add(egui::Label::new(RichText::new(err.as_str()).small().color(ROJO)).wrap());
                    }
                    if t.entregables == 0 {
                        ui.label(RichText::new("Laura no dejó imágenes para subir.").small().color(AMBAR));
                    } else {
                        let nota = e.notas.entry(t.id.clone()).or_default();
                        campo_nota(ui, nota);
                        let boton = if t.entregables == 1 {
                            "Subir a la ficha de ATLAS".to_string()
                        } else {
                            format!("Subir a la ficha de ATLAS ({} imágenes)", t.entregables)
                        };
                        if ui.button(boton).on_hover_text("La pieza va a la ficha y pasa a revisión de arte del PM.").clicked() {
                            let nota = e.notas.remove(&t.id).unwrap_or_default();
                            mandar = Some((format!("/v1/laura/{}/subir", t.id), json!({ "nota": nota })));
                        }
                    }
                }
            }
            "error" => {
                ui.add(
                    egui::Label::new(RichText::new(t.error.as_deref().unwrap_or("Laura no pudo terminar.")).small().color(ROJO))
                        .wrap(),
                );
                ui.horizontal(|ui| {
                    if ui.small_button("Carpeta").clicked() {
                        mandar = Some(orden("carpeta"));
                    }
                    if ui.small_button("Quitar de la lista").clicked() {
                        mandar = Some(orden("quitar"));
                    }
                });
            }
            _ => {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Cancelada").small().weak());
                    if ui.small_button("Quitar de la lista").clicked() {
                        mandar = Some(orden("quitar"));
                    }
                });
            }
        }
    });
    if let Some(m) = mandar
        && !e.laura_pidiendo
    {
        laura_en_fondo(e, ctx, Some(m));
    }
}

fn tarjeta(e: &mut Estado, ui: &mut egui::Ui, f: &Ficha, hoy: &str, acciones: &mut Vec<Accion>) {
    let elegida = e.elegidas.contains(&f.id);
    let mut frame = egui::Frame::group(ui.style());
    if elegida {
        frame = frame.stroke(egui::Stroke::new(1.5, AZUL));
    }
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_top(|ui| {
            let mut marcada = elegida;
            if ui.checkbox(&mut marcada, "").changed() {
                if marcada {
                    e.elegidas.insert(f.id.clone());
                } else {
                    e.elegidas.remove(&f.id);
                }
            }
            ui.vertical(|ui| {
                let cabeza = if f.detalle.is_empty() { f.cliente.clone() } else { format!("{} · {}", f.cliente, f.detalle) };
                ui.label(RichText::new(cabeza).small().weak());
                let titulo = ui.add(egui::Label::new(RichText::new(recortar(&f.titulo, 90)).strong()).wrap().sense(egui::Sense::click()));
                if titulo.clicked() {
                    e.abierta = if e.abierta.as_deref() == Some(f.id.as_str()) { None } else { Some(f.id.clone()) };
                }
                ui.horizontal_wrapped(|ui| {
                    let (t, urgencia) = entrega_texto(f.entrega.as_deref(), hoy);
                    let color = match urgencia {
                        2 => ROJO,
                        1 => AMBAR,
                        _ => ui.visuals().weak_text_color(),
                    };
                    ui.label(RichText::new(t).small().color(color));
                    ui.label(RichText::new("·").small().weak());
                    ui.label(RichText::new(estado_texto(f)).small().weak());
                    if let Some(Ok(l)) = &e.laura
                        && l.trabajos.iter().any(|t| t.ficha == f.id && matches!(t.estado.as_str(), "en_cola" | "trabajando" | "lista"))
                    {
                        ui.label(RichText::new("Laura").small().strong().color(AZUL));
                    }
                });
            });
        });
        if e.abierta.as_deref() == Some(f.id.as_str()) {
            ui.add_space(4.0);
            for (nombre, valor) in [
                ("Nota del PM", &f.nota_pm),
                ("Indicación al diseñador", &f.indicacion),
                ("Copy", &f.copy),
                ("Pie de publicación", &f.caption),
                ("Brief", &f.brief),
            ] {
                if let Some(v) = valor {
                    ui.label(RichText::new(nombre).small().strong());
                    ui.add(egui::Label::new(RichText::new(recortar(v, 700)).small()).wrap());
                    ui.add_space(3.0);
                }
            }
            ui.horizontal(|ui| {
                if ui.button("Abrir en ATLAS").clicked() {
                    acciones.push(Accion::Abrir(format!("{ATLAS_URL}{}", f.ruta)));
                }
                if let Some(m) = &f.marca
                    && ui.button("Carpeta de marca").clicked()
                {
                    acciones.push(Accion::Abrir(m.clone()));
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lista_con_alto_finito_aunque_el_panel_no_tenga_tope() {
        assert!(alto_lista(f32::INFINITY, 118.0).is_finite());
        assert!(alto_lista(f32::NAN, 118.0).is_finite());
        assert!(alto_lista(600.0, 118.0) < 600.0, "deja sitio para el pie");
    }

    #[test]
    fn scroll_guardado_como_nan_vuelve_a_cero() {
        let ctx = egui::Context::default();
        let id = egui::Id::new("prueba-scroll");
        let mut estado = egui::scroll_area::State::default();
        estado.offset = egui::vec2(0.0, f32::NAN);
        estado.store(&ctx, id);
        sanear_scroll(&ctx, id);
        assert!(egui::scroll_area::State::load(&ctx, id).is_some_and(|s| s.offset.is_finite()));
    }

    #[test]
    fn respuesta_con_largo_y_en_trozos() {
        let normal = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}";
        assert_eq!(leer_respuesta(normal), Some((200, b"{}".to_vec())));
        let trozos = b"HTTP/1.1 403 Forbidden\r\nTransfer-Encoding: chunked\r\n\r\n4\r\n{\"a\"\r\n3\r\n:1}\r\n0\r\n\r\n";
        assert_eq!(leer_respuesta(trozos), Some((403, b"{\"a\":1}".to_vec())));
        assert_eq!(leer_respuesta(b"basura"), None);
    }

    #[test]
    fn fechas_y_textos_de_entrega() {
        assert_eq!(dias("1970-01-01"), Some(0));
        assert_eq!(dias("2026-12-03").zip(dias("2026-11-30")).map(|(a, b)| a - b), Some(3));
        assert_eq!(dias("2027-01-01").zip(dias("2026-12-31")).map(|(a, b)| a - b), Some(1));
        let hoy = "2026-12-03";
        assert_eq!(entrega_texto(Some("2026-12-03"), hoy), ("Entrega hoy".into(), 1));
        assert_eq!(entrega_texto(Some("2026-12-02"), hoy), ("Venció ayer".into(), 2));
        assert_eq!(entrega_texto(Some("2026-11-28"), hoy), ("Venció hace 5 días".into(), 2));
        assert_eq!(entrega_texto(Some("2026-12-04"), hoy), ("Entrega mañana".into(), 0));
        assert_eq!(entrega_texto(Some("2026-12-09"), hoy), ("Entrega 9 dic".into(), 0));
        assert_eq!(entrega_texto(None, hoy), ("Sin fecha".into(), 0));
    }

    #[test]
    fn laura_desde_el_json_del_launcher() {
        let v: Value = serde_json::from_str(
            r#"{"max":9,"listo_para_laura":true,"trabajos":[
              {"id":"t1","ficha":"a","titulo":"Flyer","cliente":"Taxes Elite","estado":"trabajando","paso":"Armando el fondo",
               "porcentaje":40,"carpeta":"C:/x","entregables":[],"subida":null,"creado":1},
              {"id":"t2","ficha":"b","estado":"lista","paso":"Lista","porcentaje":100,"psd":"C:/x/pieza.psd",
               "entregables":["C:/x/01.png","C:/x/02.png"],"notas":"ok","subida":"subiendo","creado":2},
              {"estado":"sin id"}]}"#,
        )
        .unwrap();
        let l = laura_de(&v).unwrap();
        assert_eq!(l.max, 5, "nunca más de 5");
        assert!(l.lista);
        assert_eq!(l.trabajos.len(), 2);
        assert_eq!(l.trabajos[0].porcentaje, 40);
        assert!(l.trabajos[0].en_curso());
        assert_eq!(l.trabajos[1].entregables, 2);
        assert_eq!(cabeza_laura(&l.trabajos), "Laura está trabajando en 1 · 1 lista");
        assert_eq!(cabeza_laura(&[]), "Laura");
        assert!(l.trabajos[1].en_curso(), "subiendo cuenta como en curso");
        assert_eq!(respuesta_laura(Ok((404, Value::Null))).err().as_deref(), Some("Actualiza el D21 Launcher para trabajar con Laura."));
        assert_eq!(
            respuesta_laura(Ok((409, json!({"mensaje": "Laura no está instalada en esta computadora."})))).err().as_deref(),
            Some("Laura no está instalada en esta computadora.")
        );
    }

    #[test]
    fn el_encargo_lleva_lo_que_necesita_laura() {
        let f = Ficha {
            id: "a".into(),
            titulo: "Flyer".into(),
            cliente: "Taxes Elite".into(),
            detalle: "Post · Instagram".into(),
            estado: "devuelta".into(),
            entrega: Some("2026-12-02".into()),
            vistas: vec![],
            copy: Some("Hola".into()),
            caption: None,
            brief: None,
            indicacion: None,
            nota_pm: Some("Logo más grande".into()),
            vuelta: Some(2),
            marca: Some("https://drive.google.com/drive/folders/x".into()),
            ruta: "/p".into(),
        };
        let v = encargo_de(&f);
        assert_eq!(v["id"], "a");
        assert_eq!(v["nota_pm"], "Logo más grande");
        assert_eq!(v["vuelta"], 2);
        assert_eq!(v["caption"], Value::Null);
    }

    #[test]
    fn fichas_desde_el_json_del_launcher() {
        let v: Value = serde_json::from_str(
            r#"{"hoy":"2026-12-03","conteos":{"hoy":1,"semana":1,"asignadas":1},"fichas":[
              {"id":"a","titulo":"Flyer","cliente":"Taxes Elite","detalle":"Post · Instagram","estado":"devuelta",
               "entrega":"2026-12-02","vistas":["hoy","semana","asignadas"],"copy":"  Hola  ","caption":null,
               "brief":"","indicacion":null,"devolucion":{"nota":"Logo más grande","vuelta":2},
               "marca":{"carpeta":"https://drive.google.com/drive/folders/x"},"ruta":"/proyectos/te?mes=2&card=a"},
              {"titulo":"sin id"}]}"#,
        )
        .unwrap();
        let (hoy, fichas) = fichas_de(&v).unwrap();
        assert_eq!(hoy, "2026-12-03");
        assert_eq!(fichas.len(), 1);
        let f = &fichas[0];
        assert_eq!(f.copy.as_deref(), Some("Hola"));
        assert_eq!(f.brief, None);
        assert_eq!(f.nota_pm.as_deref(), Some("Logo más grande"));
        assert_eq!(estado_texto(f), "Devuelta por el PM · vuelta 2");
        assert_eq!(f.marca.as_deref(), Some("https://drive.google.com/drive/folders/x"));
    }

    /// El menú ATLAS no puede dejar el panel en gris: es la única forma de abrirlo a mano.
    #[test]
    fn el_menu_abre_el_panel_atlas() {
        let app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        assert!(crate::menus::is_enabled(&app, "window.panel.atlas"));
        assert!(crate::menus::is_enabled(&app, "d21.abrirAtlas"));
    }
}
