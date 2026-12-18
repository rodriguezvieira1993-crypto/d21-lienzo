//! D21 LIENZO · EL CHAT CON LAURA (Fase 5 del plan «Laura dentro de PhotoCraft»; pantalla 3 de los
//! mockups).
//!
//! La pestaña «Laura» del panel ATLAS: el Director le escribe a Laura sobre el documento abierto
//! (texto, notas de voz, imágenes, PDF, enlaces y «usar la selección») y ella trabaja en vivo sobre
//! ese documento. La conversación la lleva el D21 Launcher (`/v1/chat`, ver `chat.rs` del launcher):
//! arranca a Laura con un solo conector, `photocraft-cli mcp` de este Lienzo, que entra a esta
//! ventana porque aquí se enciende el permiso de agentes (Preferencias › Integraciones) la primera
//! vez que se usa el chat.
//!
//! Antes de cada mensaje se toma la instantánea «Antes de Laura» del Historial: «Deshacer todo»
//! vuelve a ella (y eso también se puede deshacer con Ctrl+Z). «Subir a la ficha de ATLAS» exporta el
//! documento tal como está a PNG en la carpeta del chat y el launcher lo sube.
//!
//! Una conversación por documento abierto (se pierde al cerrar el Lienzo; la carpeta queda en
//! `%LOCALAPPDATA%\D21\Lienzo\chats`).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use craft::host::{PickKind, PickRequest, Picked};
use craft::ui::contract::{Bind, Props as _, Show as _, Sizing};
use craft::ui::runtime::env::Label;
use craft::ui::text::TextField;
use egui::{Color32, RichText};
use serde_json::{Value, json};

use super::{AMBAR, AZUL, Carga, Ficha, ROJO, encargo_de, estado as estado_panel, get, post, recortar, texto};
use crate::PhotocraftApp;

// ─────────────────────────── Lo que cuenta el launcher ───────────────────────────

#[derive(Clone, Debug, PartialEq)]
struct Adjunto {
    nombre: String,
    tipo: String,
    transcripcion: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
struct Mensaje {
    de: String,
    texto: String,
    adjuntos: Vec<Adjunto>,
    seleccion: bool,
    pasos: u64,
}

#[derive(Clone, Debug, PartialEq)]
struct Vista {
    id: String,
    pensando: bool,
    paso: String,
    pasos: u64,
    mensajes: Vec<Mensaje>,
    subida: Option<String>,
    subida_error: Option<String>,
    carpeta: String,
}

fn vista_de(v: &Value) -> Option<Vista> {
    let c = &v["chat"];
    Some(Vista {
        id: texto(&c["id"])?,
        pensando: c["estado"].as_str() == Some("pensando"),
        paso: texto(&c["paso"]).unwrap_or_default(),
        pasos: c["pasos"].as_u64().unwrap_or(0),
        mensajes: c["mensajes"]
            .as_array()?
            .iter()
            .map(|m| Mensaje {
                de: texto(&m["de"]).unwrap_or_default(),
                texto: m["texto"].as_str().unwrap_or("").trim().to_string(),
                adjuntos: m["adjuntos"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|x| Adjunto {
                                nombre: texto(&x["nombre"]).unwrap_or_default(),
                                tipo: texto(&x["tipo"]).unwrap_or_default(),
                                transcripcion: texto(&x["transcripcion"]),
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                seleccion: m["seleccion"].as_bool().unwrap_or(false),
                pasos: m["pasos"].as_u64().unwrap_or(0),
            })
            .collect(),
        subida: texto(&c["subida"]),
        subida_error: texto(&c["subida_error"]),
        carpeta: texto(&c["carpeta"]).unwrap_or_default(),
    })
}

/// Una respuesta del launcher sobre el chat: la conversación, o el error para mostrar.
fn respuesta(r: Result<(u16, Value), String>) -> Result<Value, String> {
    let (codigo, v) = r?;
    match codigo {
        200 => Ok(v),
        404 => Err("Actualiza el D21 Launcher para hablar con Laura desde aquí.".into()),
        _ => Err(texto(&v["mensaje"]).unwrap_or_else(|| format!("El D21 Launcher respondió {codigo}."))),
    }
}

// ─────────────────────────── El estado ───────────────────────────

#[derive(Default)]
struct Conversacion {
    vista: Option<Vista>,
    /// La instantánea «Antes de Laura» del último mensaje (para «Deshacer todo»).
    instantanea: Option<u64>,
    borrador: String,
    adjuntos: Vec<String>,
    seleccion: bool,
    /// La ficha a la que se sube la pieza (id de ATLAS).
    ficha: Option<String>,
    nota: String,
    error: Option<String>,
    ultima: Option<Instant>,
    pidiendo: bool,
    exportando: bool,
}

impl Conversacion {
    /// Laura trabaja o la pieza sube: hay que seguir preguntándole al launcher.
    fn esperando_al_launcher(&self) -> bool {
        self.vista.as_ref().is_some_and(|v| v.pensando || v.subida.as_deref() == Some("subiendo"))
    }
}

enum Voz {
    Quieta,
    Ocupada,
    /// Grabando para el documento `doc` desde `desde`.
    Grabando { doc: u64, desde: Instant },
}

struct Estado {
    conv: HashMap<u64, Conversacion>,
    voz: Voz,
}

fn estado() -> std::sync::MutexGuard<'static, Estado> {
    static E: OnceLock<Mutex<Estado>> = OnceLock::new();
    E.get_or_init(|| Mutex::new(Estado { conv: HashMap::new(), voz: Voz::Quieta })).lock().unwrap_or_else(|p| p.into_inner())
}

/// Lo que se hace fuera del candado (necesita la app).
enum Accion {
    Enviar,
    DeshacerTodo,
    Subir,
    Adjuntar,
    Detener(String),
    Voz(&'static str),
}

/// El documento activo, como lo ve el chat.
struct Doc {
    id: u64,
    nombre: String,
    ancho: u32,
    alto: u32,
    ruta: Option<String>,
    seleccion: bool,
}

fn doc_activo(app: &PhotocraftApp) -> Option<Doc> {
    let st = app.session.active()?;
    Some(Doc {
        id: st.doc.id.0,
        nombre: st.doc.name.clone(),
        ancho: st.doc.size.width,
        alto: st.doc.size.height,
        ruta: st.path.clone(),
        seleccion: st.doc.selection.is_some(),
    })
}

fn base_lienzo() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join("D21").join("Lienzo"))
}

/// Las fichas que el panel ya trajo de ATLAS (para elegir a cuál va la pieza).
fn fichas() -> Vec<Ficha> {
    match &estado_panel().carga {
        Carga::Lista { fichas, .. } => fichas.clone(),
        _ => vec![],
    }
}

/// La ficha del documento si es una pieza que armó Laura desde «Ejecutar con Laura».
fn ficha_del_documento(ruta: Option<&str>) -> Option<String> {
    let ruta = ruta?;
    match &estado_panel().laura {
        Some(Ok(l)) => l.trabajos.iter().find(|t| t.psd.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(ruta))).map(|t| t.ficha.clone()),
        _ => None,
    }
}

// ─────────────────────────── Permiso de agentes ───────────────────────────

/// Deja entrar al conector del Lienzo a esta ventana: el permiso de agentes, con lectura en la
/// carpeta del D21 Lienzo (piezas, adjuntos) y escritura en la de los chats.
fn abrir_la_puerta(app: &mut PhotocraftApp) -> Result<(), String> {
    let base = base_lienzo().ok_or("No encontré la carpeta del D21 Lienzo.")?;
    let chats = base.join("chats");
    std::fs::create_dir_all(&chats).map_err(|_| "No pude crear la carpeta de los chats.")?;
    let (lee, escribe) = (base.to_string_lossy().to_string(), chats.to_string_lossy().to_string());
    let i = &app.session.prefs().integrations;
    if i.connect_agents && i.agents.allow_agent_control && i.agents.read_root == lee && i.agents.write_root == escribe {
        return Ok(());
    }
    app.session.prefs.edit(|p| {
        p.integrations.connect_agents = true;
        p.integrations.agents.allow_agent_control = true;
        p.integrations.agents.read_root = lee;
        p.integrations.agents.write_root = escribe;
    });
    Ok(())
}

// ─────────────────────────── Hablar con el launcher (en segundo plano) ───────────────────────────

fn refrescar(doc: u64, id: String, ctx: &egui::Context) {
    if let Some(c) = estado().conv.get_mut(&doc) {
        c.pidiendo = true;
        c.ultima = Some(Instant::now());
    }
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let r = respuesta(get(&format!("/v1/chat/{id}")));
        let mut e = estado();
        if let Some(c) = e.conv.get_mut(&doc) {
            c.pidiendo = false;
            match r.map(|v| vista_de(&v)) {
                Ok(Some(v)) => c.vista = Some(v),
                Ok(None) => c.error = Some("Respuesta rara del D21 Launcher.".into()),
                Err(m) => c.error = Some(m),
            }
        }
        ctx.request_repaint();
    });
}

fn orden(doc: u64, ruta: String, cuerpo: Value, ctx: &egui::Context) {
    if let Some(c) = estado().conv.get_mut(&doc) {
        c.pidiendo = true;
        c.error = None;
    }
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let r = respuesta(post(&ruta, &cuerpo));
        let mut e = estado();
        if let Some(c) = e.conv.get_mut(&doc) {
            c.pidiendo = false;
            c.ultima = Some(Instant::now());
            match r.map(|v| vista_de(&v)) {
                Ok(Some(v)) => c.vista = Some(v),
                Ok(None) => c.error = Some("Respuesta rara del D21 Launcher.".into()),
                Err(m) => c.error = Some(m),
            }
        }
        ctx.request_repaint();
    });
}

fn voz(doc: u64, accion: &'static str, ctx: &egui::Context) {
    estado().voz = Voz::Ocupada;
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let r = respuesta(post(&format!("/v1/voz/{accion}"), &json!({})));
        let mut e = estado();
        e.voz = Voz::Quieta;
        match (accion, r) {
            ("grabar", Ok(_)) => e.voz = Voz::Grabando { doc, desde: Instant::now() },
            ("parar", Ok(v)) => {
                if let (Some(c), Some(ruta)) = (e.conv.get_mut(&doc), texto(&v["ruta"])) {
                    c.adjuntos.push(ruta);
                }
            }
            (_, Err(m)) => {
                if let Some(c) = e.conv.get_mut(&doc) {
                    c.error = Some(m);
                }
            }
            _ => {}
        }
        ctx.request_repaint();
    });
}

// ─────────────────────────── La pestaña ───────────────────────────

/// El cuerpo de la pestaña «Laura» del panel ATLAS.
pub(super) fn panel(app: &mut PhotocraftApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    let Some(doc) = doc_activo(app) else {
        ui.add_space(8.0);
        ui.add(egui::Label::new("Abre un documento para trabajar con Laura sobre él.").wrap());
        return;
    };
    let mut acciones: Vec<Accion> = Vec::new();
    {
        let mut e = estado();
        let grabando_aqui = matches!(e.voz, Voz::Grabando { doc: d, .. } if d == doc.id);
        let voz_ocupada = !matches!(e.voz, Voz::Quieta);
        let segundos = match e.voz {
            Voz::Grabando { desde, .. } => Some(desde.elapsed().as_secs()),
            _ => None,
        };
        // Mientras Laura trabaja o la pieza sube, se pregunta seguido.
        let toca = {
            let c = e.conv.entry(doc.id).or_default();
            (c.esperando_al_launcher() && !c.pidiendo && c.ultima.is_none_or(|t| t.elapsed() > Duration::from_millis(1500)))
                .then(|| c.vista.as_ref().map(|v| v.id.clone()))
                .flatten()
        };
        if let Some(id) = toca {
            drop(e);
            refrescar(doc.id, id, ctx);
            e = estado();
        }
        let c = e.conv.entry(doc.id).or_default();
        cuerpo(c, ui, &doc, &mut acciones, (grabando_aqui, voz_ocupada, segundos));
    }
    for a in acciones {
        match a {
            Accion::Enviar => enviar(app, ctx, &doc),
            Accion::DeshacerTodo => deshacer_todo(app, &doc),
            Accion::Subir => subir(app, ctx, &doc),
            Accion::Adjuntar => adjuntar(app, doc.id),
            Accion::Detener(id) => orden(doc.id, format!("/v1/chat/{id}/detener"), json!({}), ctx),
            Accion::Voz(que) => voz(doc.id, que, ctx),
        }
    }
    // El panel es una vista memorizada: si no pide volver por el runtime de craft, el cuadro
    // siguiente repite su dibujo viejo y ni pregunta al launcher ni muestra lo que trajo un hilo
    // (con `ctx.request_repaint_after` de egui se quedaba en «Mirando el documento…»).
    let e = estado();
    let algo_en_curso = !matches!(e.voz, Voz::Quieta)
        || e.conv.get(&doc.id).is_some_and(|c| c.pidiendo || c.exportando || c.esperando_al_launcher());
    drop(e);
    if algo_en_curso {
        craft::ui::runtime::frame::request_repaint_after(ctx, 0.5);
    }
}

type Voz3 = (bool, bool, Option<u64>);

/// El chat se queda en un `ScrollArea` de egui porque baja solo al último mensaje. El panel es una
/// vista memorizada: un cuadro que la repite no corre el `ScrollArea`, así que el desplazamiento
/// suave de la rueda iba a saltos. Mientras quede desplazamiento por aplicar con el puntero encima,
/// o se arrastre la barra, se pide el cuadro siguiente al runtime de craft.
fn seguir_desplazando<R>(ui: &egui::Ui, salida: &egui::scroll_area::ScrollAreaOutput<R>) {
    let encima = ui.rect_contains_pointer(salida.inner_rect);
    let pendiente = ui.input(|i| i.smooth_scroll_delta != egui::Vec2::ZERO || i.pointer.is_decidedly_dragging());
    if encima && pendiente {
        craft::ui::runtime::frame::request_repaint_after(ui.ctx(), 0.0);
    }
}

fn cuerpo(c: &mut Conversacion, ui: &mut egui::Ui, doc: &Doc, acciones: &mut Vec<Accion>, voz_ui: Voz3) {
    ui.add_space(2.0);
    ui.add(egui::Label::new(RichText::new(format!("Laura ve este documento: {} · {} × {}", recortar(&doc.nombre, 40), doc.ancho, doc.alto)).small().weak()).wrap());
    ui.separator();

    let pensando = c.vista.as_ref().is_some_and(|v| v.pensando);
    let alto_redactor = 150.0;
    let salida = egui::ScrollArea::vertical()
        .id_salt(("d21-chat", doc.id))
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .max_height((ui.available_height() - alto_redactor).max(80.0))
        .show(ui, |ui| {
            match &c.vista {
                None => {
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(RichText::new("Pídele a Laura cambios sobre este documento: un texto, una nota de voz, una referencia o una zona seleccionada. Cada paso queda en el Historial.").weak()).wrap());
                }
                Some(v) => {
                    for m in &v.mensajes {
                        mensaje_ui(ui, m);
                        ui.add_space(6.0);
                    }
                    if v.pensando {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            let paso = if v.paso.is_empty() { "Pensando" } else { v.paso.as_str() };
                            ui.add(egui::Label::new(RichText::new(format!("Laura: {paso}…")).color(AZUL)).wrap());
                        });
                        if v.pasos > 0 {
                            ui.label(RichText::new(if v.pasos == 1 { "1 paso hasta ahora".to_string() } else { format!("{} pasos hasta ahora", v.pasos) }).small().weak());
                        }
                        if ui.add_enabled(!c.pidiendo, egui::Button::new("Detener")).clicked() {
                            acciones.push(Accion::Detener(v.id.clone()));
                        }
                    } else if v.mensajes.iter().any(|m| m.de == "laura") {
                        cierre_ui(c, ui, doc, acciones);
                    }
                }
            }
        });
    seguir_desplazando(ui, &salida);

    ui.separator();
    redactor(c, ui, doc, acciones, pensando, voz_ui);
}

fn mensaje_ui(ui: &mut egui::Ui, m: &Mensaje) {
    match m.de.as_str() {
        "tu" => {
            ui.label(RichText::new("Tú").strong());
            if !m.texto.is_empty() {
                ui.add(egui::Label::new(m.texto.as_str()).wrap());
            }
            for a in &m.adjuntos {
                let icono = match a.tipo.as_str() {
                    "audio" => "Nota de voz",
                    "imagen" => "Imagen",
                    "pdf" => "PDF",
                    _ => "Archivo",
                };
                ui.label(RichText::new(format!("{icono}: {}", recortar(&a.nombre, 34))).small().color(AZUL));
                if let Some(t) = &a.transcripcion {
                    ui.add(egui::Label::new(RichText::new(format!("«{}»", recortar(t, 400))).small().italics()).wrap());
                }
            }
            if m.seleccion {
                ui.label(RichText::new("Usando la selección").small().weak());
            }
        }
        "laura" => {
            ui.label(RichText::new("Laura").strong().color(AZUL));
            ui.add(egui::Label::new(m.texto.as_str()).wrap());
            if m.pasos > 0 {
                ui.label(RichText::new(if m.pasos == 1 { "1 paso en el Historial · Ctrl+Z lo deshace".to_string() } else { format!("{} pasos en el Historial · Ctrl+Z los deshace uno a uno", m.pasos) }).small().weak());
            }
        }
        _ => {
            ui.add(egui::Label::new(RichText::new(m.texto.as_str()).small().color(AMBAR)).wrap());
        }
    }
}

/// Bajo la última respuesta: «Deshacer todo» y «Subir a la ficha de ATLAS».
fn cierre_ui(c: &mut Conversacion, ui: &mut egui::Ui, doc: &Doc, acciones: &mut Vec<Accion>) {
    ui.add_space(2.0);
    let b = ui.add_enabled(c.instantanea.is_some(), egui::Button::new("Deshacer todo"));
    if b.on_hover_text("Vuelve el documento a como estaba antes de tu último mensaje (Ctrl+Z lo revierte).").clicked() {
        acciones.push(Accion::DeshacerTodo);
    }
    ui.add_space(6.0);
    let subiendo = c.vista.as_ref().and_then(|v| v.subida.clone());
    match subiendo.as_deref() {
        Some("subiendo") => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Subiendo a la ficha de ATLAS…");
            });
            return;
        }
        Some("subida") => {
            ui.label(RichText::new("Subida a la ficha: pasó a revisión de arte.").color(Color32::from_rgb(0x4a, 0xde, 0x80)));
            return;
        }
        _ => {}
    }
    if c.ficha.is_none() {
        c.ficha = ficha_del_documento(doc.ruta.as_deref());
    }
    let todas = fichas();
    ui.label(RichText::new("Subir a la ficha de ATLAS").strong());
    let elegida = c.ficha.as_ref().and_then(|id| todas.iter().find(|f| &f.id == id));
    let rotulo = elegida.map_or("Elige la ficha…".to_string(), |f| recortar(&format!("{} · {}", f.cliente, f.titulo), 44));
    egui::ComboBox::from_id_salt(("d21-chat-ficha", doc.id)).width(ui.available_width().min(320.0)).selected_text(rotulo).show_ui(ui, |ui| {
        if todas.is_empty() {
            ui.label("Las fichas no han llegado todavía (pestaña Fichas).");
        }
        for f in &todas {
            ui.selectable_value(&mut c.ficha, Some(f.id.clone()), recortar(&format!("{} · {}", f.cliente, f.titulo), 60));
        }
    });
    super::campo_nota(ui, &mut c.nota);
    let puede = c.ficha.is_some() && !c.exportando && !c.pidiendo;
    let b = ui.add_enabled(puede, egui::Button::new(if c.exportando { "Preparando la pieza…" } else { "Subir a la ficha de ATLAS" }));
    if b.on_disabled_hover_text("Elige la ficha a la que va la pieza.").clicked() {
        acciones.push(Accion::Subir);
    }
    if let Some(m) = c.vista.as_ref().and_then(|v| v.subida_error.clone()) {
        ui.add(egui::Label::new(RichText::new(format!("No se pudo subir: {m}")).small().color(ROJO)).wrap());
    }
}

/// Donde se escribe: texto, adjuntos, nota de voz, «usar la selección» y «Enviar».
fn redactor(c: &mut Conversacion, ui: &mut egui::Ui, doc: &Doc, acciones: &mut Vec<Accion>, pensando: bool, voz_ui: Voz3) {
    let (grabando_aqui, voz_ocupada, segundos) = voz_ui;
    // Los adjuntos que van con el próximo mensaje.
    let mut quitar = None;
    ui.horizontal_wrapped(|ui| {
        for (i, a) in c.adjuntos.iter().enumerate() {
            let nombre = std::path::Path::new(a).file_name().and_then(|n| n.to_str()).unwrap_or(a);
            ui.label(RichText::new(recortar(nombre, 26)).small().color(AZUL));
            if ui.small_button("×").on_hover_text("Quitar").clicked() {
                quitar = Some(i);
            }
        }
    });
    if let Some(i) = quitar {
        c.adjuntos.remove(i);
    }
    // Campo de craft (no `egui::TextEdit`): avisa que se está escribiendo y los atajos de una letra
    // (M, L, E…) no se comen el texto.
    TextField::new(Label::from("Mensaje para Laura".to_string()), Bind::bound(&mut c.borrador))
        .placeholder(Label::from("Escríbele a Laura o pega un enlace…".to_string()))
        .lines(2)
        .max_lines(8)
        .sizing(Sizing::FillWidth)
        .show(ui);
    ui.horizontal_wrapped(|ui| {
        if ui.add_enabled(!pensando, egui::Button::new("Adjuntar")).on_hover_text("Imágenes de referencia, PDF u otros archivos").clicked() {
            acciones.push(Accion::Adjuntar);
        }
        match segundos {
            Some(s) if grabando_aqui => {
                if ui.button(format!("Parar ({}:{:02})", s / 60, s % 60)).clicked() {
                    acciones.push(Accion::Voz("parar"));
                }
            }
            _ => {
                if ui.add_enabled(!voz_ocupada && !pensando, egui::Button::new("Nota de voz")).clicked() {
                    acciones.push(Accion::Voz("grabar"));
                }
            }
        }
        let b = ui.add_enabled(doc.seleccion, egui::Checkbox::new(&mut c.seleccion, "Usar la selección"));
        b.on_disabled_hover_text("Selecciona una zona del lienzo para que Laura trabaje solo ahí.");
    });
    if !doc.seleccion {
        c.seleccion = false;
    }
    let hay_algo = !c.borrador.trim().is_empty() || !c.adjuntos.is_empty();
    let b = ui.add_enabled(hay_algo && !pensando && !c.pidiendo && !grabando_aqui, egui::Button::new("Enviar a Laura"));
    let enviar = b.clicked() || (hay_algo && !pensando && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter)));
    if enviar && !c.pidiendo {
        acciones.push(Accion::Enviar);
    }
    if let Some(m) = &c.error {
        ui.add(egui::Label::new(RichText::new(m.as_str()).small().color(ROJO)).wrap());
    }
}

// ─────────────────────────── Lo que necesita la app ───────────────────────────

fn enviar(app: &mut PhotocraftApp, ctx: &egui::Context, doc: &Doc) {
    if let Err(m) = abrir_la_puerta(app) {
        if let Some(c) = estado().conv.get_mut(&doc.id) {
            c.error = Some(m);
        }
        return;
    }
    // La instantánea «Antes de Laura»: «Deshacer todo» vuelve aquí.
    let instantanea = app
        .run("history.newSnapshot", json!({ "name": "Antes de Laura", "replaceExisting": true }))
        .ok()
        .and_then(|v| v["snapshot"].as_u64());
    let ficha = {
        let e = estado();
        e.conv.get(&doc.id).and_then(|c| c.ficha.clone())
    }
    .or_else(|| ficha_del_documento(doc.ruta.as_deref()));
    let ficha = ficha.and_then(|id| fichas().into_iter().find(|f| f.id == id)).map(|f| encargo_de(&f)).unwrap_or(Value::Null);
    let mut e = estado();
    let Some(c) = e.conv.get_mut(&doc.id) else { return };
    c.instantanea = instantanea.or(c.instantanea);
    let cuerpo = json!({
        "chat": c.vista.as_ref().map(|v| v.id.clone()),
        "documento": { "nombre": doc.nombre, "ancho": doc.ancho, "alto": doc.alto },
        "texto": c.borrador.trim(),
        "adjuntos": c.adjuntos,
        "seleccion": c.seleccion && doc.seleccion,
        "ficha": ficha,
    });
    c.borrador.clear();
    c.adjuntos.clear();
    c.seleccion = false;
    drop(e);
    orden(doc.id, "/v1/chat".into(), cuerpo, ctx);
}

fn deshacer_todo(app: &mut PhotocraftApp, doc: &Doc) {
    let Some(id) = estado().conv.get(&doc.id).and_then(|c| c.instantanea) else { return };
    let r = app.run("history.selectSnapshot", json!({ "snapshot": id }));
    if let Some(c) = estado().conv.get_mut(&doc.id) {
        c.error = r.err().map(|m| format!("No pude deshacer: {m}"));
    }
}

/// Exporta el documento tal como está (con los retoques a mano, si hubo) y lo manda a subir.
fn subir(app: &mut PhotocraftApp, ctx: &egui::Context, doc: &Doc) {
    let Some(st) = app.session.active() else { return };
    let documento = st.doc.clone();
    let (id, carpeta, ficha, nota) = {
        let mut e = estado();
        let Some(c) = e.conv.get_mut(&doc.id) else { return };
        let Some(v) = c.vista.as_ref() else { return };
        let Some(f) = c.ficha.clone() else { return };
        c.exportando = true;
        c.error = None;
        (v.id.clone(), v.carpeta.clone(), f, c.nota.trim().to_string())
    };
    let ctx = ctx.clone();
    let doc_id = doc.id;
    std::thread::spawn(move || {
        let segundos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let archivo = PathBuf::from(&carpeta).join(format!("pieza-{segundos}.png"));
        let r = photocraft_io::export(&documento, "png", &photocraft_io::ExportOptions::default())
            .map_err(|e| format!("No pude exportar la pieza: {e}"))
            .and_then(|x| std::fs::write(&archivo, x.bytes).map_err(|_| "No pude guardar la pieza exportada.".to_string()));
        {
            let mut e = estado();
            if let Some(c) = e.conv.get_mut(&doc_id) {
                c.exportando = false;
                if let Err(m) = &r {
                    c.error = Some(m.clone());
                }
            }
        }
        if r.is_ok() {
            orden(doc_id, format!("/v1/chat/{id}/subir"), json!({ "ficha": ficha, "nota": nota, "archivo": archivo }), &ctx);
        }
        ctx.request_repaint();
    });
}

/// «Adjuntar»: el selector de archivos del sistema (varios a la vez).
fn adjuntar(app: &mut PhotocraftApp, doc: u64) {
    let pedido = PickRequest::new(PickKind::OpenMany, "d21Adjuntar").title("Adjuntar para Laura".to_string());
    let r = app.ask_file(pedido, move |_app, elegido| {
        if let Picked::Paths(rutas) = elegido
            && let Some(c) = estado().conv.get_mut(&doc)
        {
            for r in rutas {
                let r = r.to_string_lossy().to_string();
                if !c.adjuntos.contains(&r) && c.adjuntos.len() < 10 {
                    c.adjuntos.push(r);
                }
            }
        }
        Ok(Value::Null)
    });
    if let Err(m) = r
        && let Some(c) = estado().conv.get_mut(&doc)
    {
        c.error = Some(m);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn d21_chat_desde_el_json_del_launcher() {
        let v = json!({"chat": {
            "id": "1-abc", "estado": "pensando", "paso": "Aplicando layer.new.layer", "pasos": 3,
            "carpeta": "C:\\c", "subida": null,
            "mensajes": [
                {"de": "tu", "texto": "Sube el logo", "seleccion": true, "pasos": 0, "hora": 1,
                 "adjuntos": [{"nombre": "nota.wav", "tipo": "audio", "ruta": "C:\\c\\a\\nota.wav", "transcripcion": "más grande"}]},
                {"de": "laura", "texto": "Listo", "adjuntos": [], "pasos": 4, "hora": 2}
            ]
        }});
        let c = vista_de(&v).expect("vista");
        assert!(c.pensando);
        assert_eq!(c.pasos, 3);
        assert_eq!(c.mensajes.len(), 2);
        assert_eq!(c.mensajes[0].adjuntos[0].transcripcion.as_deref(), Some("más grande"));
        assert!(c.mensajes[0].seleccion);
        assert_eq!(c.mensajes[1].pasos, 4);
        assert!(vista_de(&json!({"chat": {"estado": "lista"}})).is_none(), "sin id no hay conversación");
    }

    #[test]
    fn d21_chat_la_respuesta_del_launcher_viejo_lo_dice() {
        let r = respuesta(Ok((404, Value::Null)));
        assert!(r.unwrap_err().contains("Actualiza el D21 Launcher"));
        let r = respuesta(Ok((409, json!({"mensaje": "Laura todavía está trabajando"}))));
        assert_eq!(r.unwrap_err(), "Laura todavía está trabajando");
    }
}
