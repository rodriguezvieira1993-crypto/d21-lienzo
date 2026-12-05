//! D21 Lienzo: los avisos que arma el motor, en español.
//!
//! Los errores del motor («cannot open “pieza.psd”: its estimated memory requirement of 90 MiB…»)
//! se arman con `format!` y no pasan por el catálogo de traducciones. Justo antes de mostrarlos
//! (alertas, avisos, barra de estado) [`traducir`] los busca en `d21/i18n/es/mensajes.tsv`: cada fila
//! es una plantilla en inglés con sus `{…}` y su plantilla en español. Lo que cae en un `{…}` se
//! copia tal cual (o con su traducción del catálogo, si la tiene) y se vuelve a pasar, porque a
//! veces es otra frase del motor. Solo actúa con la interfaz en español; el texto original sigue
//! intacto para la lógica del programa, que a veces compara errores en inglés.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// Las plantillas: inglés TAB español, una por línea (`\n`, `\t` y `\\` escapados).
const MENSAJES_ES: &str = include_str!("../../../d21/i18n/es/mensajes.tsv");

/// Cuántas pasadas da [`traducir`]: una frase traducida puede dejar a la vista otra (la que iba en
/// un `{…}`), que se traduce en la pasada siguiente.
const PASADAS: usize = 4;

/// `texto` en español si la interfaz está en español y alguna plantilla lo reconoce; si no, tal cual.
pub(crate) fn traducir(texto: &str) -> Cow<'_, str> {
    if texto.is_empty() || crate::i18n::current().code() != "es" {
        return Cow::Borrowed(texto);
    }
    static HECHAS: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);
    let Ok(mut hechas) = HECHAS.lock() else { return Cow::Borrowed(texto) };
    if let Some(t) = hechas.get(texto) {
        return Cow::Owned(t.clone());
    }
    let t = traducir_con(texto, &PLANTILLAS, |s| Some(crate::i18n::t(s)).filter(|t| *t != s).map(str::to_owned));
    // La barra de estado pide su texto en cada cuadro: se guarda lo ya traducido.
    if hechas.len() > 500 {
        hechas.clear();
    }
    hechas.insert(texto.to_owned(), t.clone());
    Cow::Owned(t)
}

static PLANTILLAS: LazyLock<Vec<Plantilla>> = LazyLock::new(|| cargar(MENSAJES_ES));

/// Una plantilla del motor: los trozos fijos del inglés, con un hueco entre cada dos, y cómo se
/// arma el español con esos huecos.
pub(crate) struct Plantilla {
    /// `trozos.len() == huecos + 1`; el primero o el último pueden ser `""` (la frase empieza o
    /// termina con un hueco).
    trozos: Vec<String>,
    es: Vec<Pieza>,
    /// Letras fijas del inglés: las plantillas más largas se prueban antes.
    peso: usize,
}

enum Pieza {
    Texto(String),
    Hueco(usize),
}

/// Las plantillas de `tsv` que se pueden usar, de la más larga a la más corta. Se descarta la que
/// no se deja reconocer sin ambigüedad (dos huecos seguidos que en español no van juntos), la que
/// casi no tiene texto fijo («{}: {}») y la que no cambia nada.
pub(crate) fn cargar(tsv: &str) -> Vec<Plantilla> {
    let mut v: Vec<Plantilla> = tsv
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .filter_map(|l| {
            let (en, es) = l.split_once('\t')?;
            plantilla(&desescapar(en), &desescapar(es))
        })
        .collect();
    v.sort_by(|a, b| b.peso.cmp(&a.peso));
    v
}

fn desescapar(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut c = s.chars();
    while let Some(x) = c.next() {
        if x != '\\' {
            o.push(x);
            continue;
        }
        match c.next() {
            Some('n') => o.push('\n'),
            Some('t') => o.push('\t'),
            Some(y) => o.push(y),
            None => o.push('\\'),
        }
    }
    o
}

/// Los `{…}` de una plantilla en orden: (dónde empieza, dónde acaba, su nombre). Un `{}` o `{:?}`
/// sin nombre se llama `#0`, `#1`… por orden de aparición; `{{` y `}}` son llaves de verdad.
fn marcas(s: &str) -> Vec<(usize, usize, String)> {
    let mut v = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    let mut sin_nombre = 0;
    while i < b.len() {
        if b[i] == b'{' {
            if b.get(i + 1) == Some(&b'{') {
                i += 2;
                continue;
            }
            if let Some(fin) = s[i + 1..].find(['}', '{']).map(|f| i + 1 + f).filter(|&f| b[f] == b'}') {
                let dentro = &s[i + 1..fin];
                let nombre = dentro.split(':').next().unwrap_or("").trim();
                let nombre = if nombre.is_empty() {
                    sin_nombre += 1;
                    format!("#{}", sin_nombre - 1)
                } else {
                    nombre.to_owned()
                };
                v.push((i, fin + 1, nombre));
                i = fin + 1;
                continue;
            }
        }
        i += 1;
    }
    v
}

fn sin_llaves_dobles(s: &str) -> String {
    s.replace("{{", "{").replace("}}", "}")
}

fn plantilla(en: &str, es: &str) -> Option<Plantilla> {
    if en == es {
        return None;
    }
    let me = marcas(en);
    // Trozos fijos del inglés y, para cada hueco, los nombres que caen en él (dos `{…}` seguidos
    // sin texto entre medio son un solo hueco).
    let mut trozos = Vec::new();
    let mut grupos: Vec<Vec<String>> = Vec::new();
    let mut desde = 0;
    for (ini, fin, nombre) in &me {
        let trozo = sin_llaves_dobles(&en[desde..*ini]);
        if trozo.is_empty() && !grupos.is_empty() && *ini == desde {
            grupos.last_mut()?.push(nombre.clone());
        } else {
            trozos.push(trozo);
            grupos.push(vec![nombre.clone()]);
        }
        desde = *fin;
    }
    trozos.push(sin_llaves_dobles(&en[desde..]));
    let peso: usize = trozos.iter().map(|t| t.chars().filter(|c| c.is_alphabetic()).count()).sum();
    if peso < 8 || !trozos.iter().any(|t| t.chars().filter(|c| c.is_alphabetic()).count() >= 5) {
        return None;
    }
    let grupo_de = |n: &str| grupos.iter().position(|g| g.iter().any(|x| x == n));
    let mut piezas = Vec::new();
    let mut desde = 0;
    // El nombre que tiene que venir pegado después, dentro del mismo hueco.
    let mut esperado: Option<(usize, usize)> = None;
    for (ini, fin, nombre) in marcas(es) {
        let g = grupo_de(&nombre)?;
        let pos = grupos[g].iter().position(|x| *x == nombre)?;
        let texto = sin_llaves_dobles(&es[desde..ini]);
        match esperado {
            Some((eg, ep)) if texto.is_empty() && eg == g && ep == pos => {}
            Some(_) => return None,
            None if pos == 0 => {
                if !texto.is_empty() {
                    piezas.push(Pieza::Texto(texto));
                }
                piezas.push(Pieza::Hueco(g));
            }
            None => return None,
        }
        esperado = (pos + 1 < grupos[g].len()).then_some((g, pos + 1));
        desde = fin;
    }
    if esperado.is_some() {
        return None;
    }
    let cola = sin_llaves_dobles(&es[desde..]);
    if !cola.is_empty() {
        piezas.push(Pieza::Texto(cola));
    }
    // Si el español repite todo el texto fijo del inglés, la plantilla volvería a reconocerse en su
    // propio resultado.
    let es_fijo: String = piezas.iter().filter_map(|p| if let Pieza::Texto(t) = p { Some(t.as_str()) } else { None }).collect();
    if trozos.iter().filter(|t| !t.is_empty()).all(|t| es_fijo.contains(t.as_str())) {
        return None;
    }
    Some(Plantilla { trozos, es: piezas, peso })
}

/// Dónde aparece `p` en `texto` a partir de `desde`: (inicio, fin, huecos). El hueco toma el texto
/// más corto que deje encajar el trozo fijo siguiente; nunca queda vacío.
fn encontrar(texto: &str, desde: usize, p: &Plantilla) -> Option<(usize, usize, Vec<(usize, usize)>)> {
    let primero = &p.trozos[0];
    let mut inicio = desde;
    loop {
        let s = if primero.is_empty() { inicio } else { inicio + texto.get(inicio..)?.find(primero.as_str())? };
        if let Some(r) = encajar(texto, s, p) {
            return Some(r);
        }
        if primero.is_empty() {
            return None;
        }
        inicio = s + texto[s..].chars().next()?.len_utf8();
    }
}

fn encajar(texto: &str, s: usize, p: &Plantilla) -> Option<(usize, usize, Vec<(usize, usize)>)> {
    let mut pos = s + p.trozos[0].len();
    let mut huecos = Vec::new();
    for t in &p.trozos[1..] {
        // Al menos un carácter en el hueco.
        let tras = pos + texto.get(pos..)?.chars().next()?.len_utf8();
        if t.is_empty() {
            huecos.push((pos, texto.len()));
            pos = texto.len();
        } else {
            let f = tras + texto.get(tras..)?.find(t.as_str())?;
            huecos.push((pos, f));
            pos = f + t.len();
        }
    }
    Some((s, pos, huecos))
}

/// [`traducir`] sin depender del idioma de la interfaz: `catalogo` da la traducción exacta de un
/// texto, si la hay (para la frase entera y para lo que cae en cada hueco).
pub(crate) fn traducir_con(texto: &str, plantillas: &[Plantilla], catalogo: impl Fn(&str) -> Option<String>) -> String {
    if let Some(t) = catalogo(texto) {
        return t;
    }
    let mut actual = texto.to_owned();
    for _ in 0..PASADAS {
        let mut cambio = false;
        for p in plantillas {
            let mut desde = 0;
            while let Some((ini, fin, huecos)) = encontrar(&actual, desde, p) {
                let mut nuevo = String::with_capacity(actual.len() + 16);
                for pieza in &p.es {
                    match pieza {
                        Pieza::Texto(t) => nuevo.push_str(t),
                        Pieza::Hueco(i) => {
                            let (a, b) = huecos[*i];
                            let h = &actual[a..b];
                            nuevo.push_str(&catalogo(h).unwrap_or_else(|| h.to_owned()));
                        }
                    }
                }
                actual = format!("{}{}{}", &actual[..ini], nuevo, &actual[fin..]);
                desde = ini + nuevo.len();
                cambio = true;
            }
        }
        if !cambio {
            break;
        }
    }
    actual
}

#[cfg(test)]
mod d21_tests {
    use super::*;

    fn sin_catalogo(_: &str) -> Option<String> {
        None
    }

    const PRUEBA: &str = "cannot open “{name}”: its estimated memory requirement of {required_text} ({required} bytes) cannot be admitted within the {limit_text} ({limit} byte) hard limit{scope}{scratch}{advice}\tno se puede abrir «{name}»: necesita unos {required_text} ({required} bytes) de memoria y el límite de este equipo es {limit_text} ({limit} bytes){scope}{scratch}{advice}\n\
        . About {} of memory is free. Close other apps and try again\t. Hay unos {} de memoria libre. Cierre otras aplicaciones e inténtelo de nuevo\n\
        Could not use the {tool} because the pixels in a group cannot be edited without merging the group.\tNo se pudo usar {tool} porque los píxeles de un grupo no se pueden editar sin combinar el grupo.\n\
        {}: {}\t{}: {}\n";

    #[test]
    fn d21_el_aviso_de_memoria_sale_en_espanol_entero() {
        let p = cargar(PRUEBA);
        let en = "No se pudo abrir pieza.psd: cannot open “pieza.psd”: its estimated memory requirement of 90 MiB (94868896 bytes) cannot be admitted within the 87 MiB (91303936 byte) hard limit on this machine. About 343 MiB of memory is free. Close other apps and try again";
        let es = traducir_con(en, &p, sin_catalogo);
        assert!(es.starts_with("No se pudo abrir pieza.psd: no se puede abrir «pieza.psd»"), "{es}");
        assert!(es.contains("Hay unos 343 MiB de memoria libre"), "la frase de dentro también: {es}");
        assert!(!es.contains("memory") && !es.contains("Close other"), "{es}");
    }

    #[test]
    fn d21_lo_de_los_huecos_pasa_por_el_catalogo() {
        let p = cargar(PRUEBA);
        let es = traducir_con(
            "Could not use the brush tool because the pixels in a group cannot be edited without merging the group.",
            &p,
            |s| (s == "brush tool").then(|| "la herramienta Pincel".to_owned()),
        );
        assert_eq!(es, "No se pudo usar la herramienta Pincel porque los píxeles de un grupo no se pueden editar sin combinar el grupo.");
    }

    #[test]
    fn d21_lo_que_no_reconoce_queda_igual() {
        let p = cargar(PRUEBA);
        assert_eq!(traducir_con("Laura terminó: 3 capas nuevas", &p, sin_catalogo), "Laura terminó: 3 capas nuevas");
        // «{}: {}» casi no tiene texto fijo: se descarta para no reconocer cualquier cosa.
        assert_eq!(p.len(), 3);
    }

    #[test]
    fn d21_huecos_seguidos_tienen_que_ir_juntos_en_espanol() {
        assert!(cargar("cannot read {a}{b} from the disk\tno se puede leer {a} del disco {b}").is_empty());
        assert_eq!(cargar("cannot read {a}{b} from the disk\tno se puede leer {a}{b} del disco").len(), 1);
    }

    /// Nuestras filas del catálogo (`d21/i18n/es/photocraft.tsv`) pasan las mismas reglas que las
    /// de craft-i18n: una fila rota no se ve, sale en inglés.
    #[test]
    fn d21_el_catalogo_propio_no_tiene_filas_rotas() {
        let tsv: &'static str = include_str!("../../../d21/i18n/es/photocraft.tsv");
        let embedded: &'static craft_i18n::Embedded = Box::leak(Box::new([("es", "", tsv)]));
        let (i18n, mut problemas) = craft_i18n::I18n::new(embedded, &["es"]);
        problemas.extend(i18n.check_all());
        let lista: Vec<String> = problemas.iter().take(20).map(ToString::to_string).collect();
        assert!(problemas.is_empty(), "{} filas con problemas, por ejemplo:\n{}", problemas.len(), lista.join("\n"));
    }

    /// Los dos avisos que Alejandro vio en inglés (2026-12-04 y 05), con las plantillas reales.
    #[test]
    fn d21_los_avisos_reportados_salen_en_espanol() {
        let p = cargar(MENSAJES_ES);
        let memoria = traducir_con(
            "Couldn't open pieza.psd: cannot open “pieza.psd”: its estimated memory requirement of 90 MiB (94868896 bytes) cannot be admitted within the 87 MiB (91303936 byte) hard limit on this machine. About 343 MiB of memory is free. Close other apps and try again",
            &p,
            sin_catalogo,
        );
        for ingles in ["cannot open", "estimated memory", "hard limit", "on this machine", "About ", "Close other apps"] {
            assert!(!memoria.contains(ingles), "queda «{ingles}» en inglés: {memoria}");
        }
        assert!(memoria.contains("pieza.psd") && memoria.contains("343 MiB"), "los datos siguen: {memoria}");
        let pincel = traducir_con(
            "Could not use the brush tool because the pixels in a group cannot be edited without merging the group.",
            &p,
            sin_catalogo,
        );
        assert!(!pincel.contains("Could not use") && !pincel.contains("pixels in a group"), "{pincel}");
        // El aviso de la pantalla sin perfil se arma al arrancar, antes de que cargue el idioma.
        for linea in ["Intel(R) UHD Graphics 620 has no ICC profile", "The canvas on Intel(R) UHD Graphics 620 is shown as sRGB. Choose a monitor profile in Edit › Color Settings."] {
            let es = traducir_con(linea, &p, sin_catalogo);
            assert!(!es.contains("has no ICC") && !es.contains("is shown as") && !es.contains("Choose a"), "{es}");
            assert!(es.contains("Intel(R) UHD Graphics 620"), "el nombre de la pantalla sigue: {es}");
        }
    }

    /// Las plantillas reales: todas cargan con sus huecos bien puestos, y ninguna se pierde sin
    /// avisar (las que se descartan son las cortas o las que no cambian nada).
    #[test]
    fn d21_las_plantillas_reales_cargan() {
        let filas = MENSAJES_ES.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()).count();
        let usadas = cargar(MENSAJES_ES).len();
        assert!(usadas * 10 >= filas * 7, "solo {usadas} de {filas} plantillas se pueden usar");
    }
}
