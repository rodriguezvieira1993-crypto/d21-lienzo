//! D21 LIENZO · EL PANEL ATLAS (código de D21, no de PhotoCraft; Fase 3 del plan «Laura dentro de
//! PhotoCraft»).
//!
//! Enseña las fichas de diseño de ATLAS (Hoy · Semana · Asignadas) para elegir varias y, desde la
//! Fase 4, mandárselas a Laura. El Lienzo nunca habla con ATLAS ni guarda su clave: le pide las
//! fichas al D21 Launcher por su canal privado (`127.0.0.1`, puerto y llave en
//! `%LOCALAPPDATA%\D21\Lienzo\canal.json`, que el launcher reescribe cada vez que arranca).
//!
//! Todo vive en este archivo para que la fusión semanal con PhotoCraft no choque: fuera de aquí solo
//! hay una línea en el registro de paneles, dos comandos y el título del menú «ATLAS».

use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use egui::{Color32, RichText};
use serde_json::Value;

use crate::PhotocraftApp;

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

struct Estado {
    carga: Carga,
    ultima: Option<Instant>,
    pidiendo: bool,
    vista: Vista,
    elegidas: HashSet<String>,
    abierta: Option<String>,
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
    let (puerto, llave) = canal()?;
    let dir = SocketAddr::from(([127, 0, 0, 1], puerto));
    let mut s = TcpStream::connect_timeout(&dir, Duration::from_secs(3)).map_err(|_| SIN_LAUNCHER.to_string())?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(40)));
    write!(s, "GET {ruta} HTTP/1.1\r\nHost: 127.0.0.1:{puerto}\r\nAuthorization: Bearer {llave}\r\nConnection: close\r\n\r\n")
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
        cuerpo(&mut e, ui, &ctx, &mut acciones);
    }
    for a in acciones {
        match a {
            Accion::Abrir(url) => {
                crate::links::open(app, &ctx, &url);
            }
        }
    }
    ctx.request_repaint_after(REFRESCO);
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

    let alto_pie = 64.0;
    egui::ScrollArea::vertical()
        .id_salt("d21-atlas-fichas")
        .auto_shrink([false, false])
        .max_height((ui.available_height() - alto_pie).max(80.0))
        .show(ui, |ui| {
            if visibles.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new("No hay fichas en esta vista.").weak());
            }
            for f in visibles {
                tarjeta(e, ui, f, &hoy, acciones);
                ui.add_space(4.0);
            }
        });

    ui.separator();
    let n = e.elegidas.len();
    ui.label(match n {
        0 => "Elige una o varias fichas.".to_string(),
        1 => "1 ficha elegida".to_string(),
        n => format!("{n} fichas elegidas"),
    });
    ui.add_enabled(false, egui::Button::new("Ejecutar con Laura"))
        .on_disabled_hover_text("Llega en la próxima versión del D21 Lienzo (Fase 4).");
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
}
