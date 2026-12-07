//! D21 Lienzo: nada de comunicación ni información externa que no sea de D21 (pedido de Alejandro,
//! 2026-12-07). Fuera: el buscador de actualizaciones de PhotoCraft (las versiones llegan por el
//! lanzador D21) y los enlaces a Discord, a los sitios de PhotoCraft y ArtCraft, a sus tutoriales,
//! a GitHub y a «Informar de un problema». Se quitan del menú Ayuda, de la pantalla de inicio, de
//! «Acerca de» y de Preferencias, y `links::open` se niega a abrirlos por cualquier otro camino.
//! ATLAS y las carpetas del cliente siguen abriéndose.
//!
//! Cada gancho en el código de upstream es una sola línea que llama aquí. En las pruebas de upstream
//! (`cfg(test)`) los ganchos dejan pasar todo, para que esas pruebas sigan midiendo lo de upstream;
//! las pruebas `d21_` de este archivo miden las reglas por su lado.

use craft::menu::Row;
use craft::ui::patterns::form_dialogs::AboutInfo;
use craft::ui::shell::{StartLink, StartLinkTarget};

/// Los ganchos actúan en el programa, no en las pruebas de upstream.
const ACTIVO: bool = !cfg!(test);

/// El buscador de actualizaciones de upstream, apagado: el Lienzo se actualiza por el lanzador D21.
pub(crate) const ACTUALIZADOR: bool = false;

/// Comandos del menú Ayuda que llevan fuera de D21.
const COMANDOS_EXTERNOS: &[&str] =
    &["help.discord", "help.website", "help.artcraftWebsite", "help.github", "help.reportIssue", "help.checkForUpdates"];

/// Destinos de upstream que el Lienzo no abre.
const DESTINOS_EXTERNOS: &[&str] = &["https://getartcraft.com", "https://discord.gg/", "https://github.com/storytold/"];

pub(crate) const NO_DISPONIBLE: &str = "Esta opción no está disponible en D21 Lienzo.";

fn comando_externo(id: &str) -> bool {
    COMANDOS_EXTERNOS.contains(&id)
}

fn url_externa(url: &str) -> bool {
    let url = url.trim().to_ascii_lowercase();
    DESTINOS_EXTERNOS.iter().any(|d| url.starts_with(d))
}

/// Gancho de `menus::invoke`: el comando no corre.
pub(crate) fn bloquea_comando(id: &str) -> bool {
    ACTIVO && comando_externo(id)
}

/// Gancho de `links::open`: el enlace no se abre.
pub(crate) fn bloquea_url(url: &str) -> bool {
    ACTIVO && url_externa(url)
}

/// Gancho de `menus::menu_rows`.
pub(crate) fn quitar_del_menu(rows: &mut Vec<Row>) {
    if ACTIVO {
        filtrar_filas(rows);
    }
}

/// Quita las filas externas y los separadores que queden sobrando en su menú (al principio, al
/// final o dos seguidos).
fn filtrar_filas(rows: &mut Vec<Row>) {
    rows.retain(|r| !comando_externo(&r.command.id));
    let menu = |r: &Row| r.path.first().cloned();
    let separador = |r: &Row| r.label == "---";
    let mut quedan: Vec<Row> = Vec::with_capacity(rows.len());
    for r in rows.drain(..) {
        if separador(&r) {
            let tras_otro = quedan.last().is_none_or(|p| menu(p) != menu(&r) || separador(p));
            if tras_otro {
                continue;
            }
        }
        quedan.push(r);
    }
    // Un separador al final de su menú.
    let mut i = 0;
    while i < quedan.len() {
        let ultimo_del_menu = quedan.get(i + 1).is_none_or(|s| menu(s) != menu(&quedan[i]));
        if separador(&quedan[i]) && ultimo_del_menu {
            quedan.remove(i);
        } else {
            i += 1;
        }
    }
    *rows = quedan;
}

/// Gancho de la pantalla de inicio.
pub(crate) fn enlaces_de_inicio(links: impl IntoIterator<Item = StartLink>) -> Vec<StartLink> {
    links.into_iter().filter(|l| !ACTIVO || !enlace_externo(l)).collect()
}

fn enlace_externo(link: &StartLink) -> bool {
    matches!(&link.target, StartLinkTarget::Url(url) if url_externa(url))
}

/// Gancho de «Acerca de»: sin botón de Discord ni enlaces de upstream.
pub(crate) fn acerca(info: AboutInfo) -> AboutInfo {
    if ACTIVO { acerca_sin_externos(info) } else { info }
}

fn acerca_sin_externos(mut info: AboutInfo) -> AboutInfo {
    if info.community.as_ref().is_some_and(|c| url_externa(&c.url)) {
        info.community = None;
    }
    info.links.retain(|l| !url_externa(&l.url));
    info
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fila(menu: &str, id: &str) -> Row {
        Row::new(&[menu], id, id)
    }

    #[test]
    fn d21_ayuda_queda_sin_enlaces_externos_ni_separadores_sueltos() {
        let mut rows = vec![
            fila("Window", "window.home"),
            fila("Help", "help.discord"),
            fila("Help", "help.website"),
            fila("Help", "help.artcraftWebsite"),
            fila("Help", "help.github"),
            fila("Help", "help.reportIssue"),
            fila("Help", "help.checkForUpdates"),
            Row::separator(&["Help"]),
            fila("Help", "help.systemInfo"),
            fila("Help", "help.about"),
        ];
        filtrar_filas(&mut rows);
        let ids: Vec<&str> = rows.iter().map(|r| r.command.id.as_str()).collect();
        assert_eq!(ids, ["window.home", "help.systemInfo", "help.about"]);
    }

    #[test]
    fn d21_los_separadores_entre_comandos_propios_se_quedan() {
        let mut rows = vec![fila("File", "file.new"), Row::separator(&["File"]), fila("File", "file.exit"), Row::separator(&["File"])];
        filtrar_filas(&mut rows);
        assert_eq!(rows.len(), 3, "el del medio queda, el del final no");
        assert_eq!(rows[1].label, "---");
    }

    #[test]
    fn d21_bloquea_upstream_y_deja_pasar_lo_de_d21() {
        for url in [
            crate::links::DISCORD,
            crate::links::APP_PAGE,
            crate::links::ARTCRAFT_WEBSITE,
            crate::links::TUTORIALS,
            crate::links::GITHUB,
            crate::links::ISSUES,
            "https://github.com/storytold/photocraft/releases/tag/v0.24.3",
        ] {
            assert!(url_externa(url), "{url}");
        }
        for url in [crate::d21_atlas::ATLAS_URL, "https://drive.google.com/drive/folders/abc", "https://github.com/rodriguezvieira1993-crypto/d21-lienzo"] {
            assert!(!url_externa(url), "{url}");
        }
        // Todos los enlaces del menú Ayuda de upstream están en la lista de comandos.
        for (id, url) in crate::links::COMMANDS {
            assert_eq!(comando_externo(id), url_externa(url), "{id}");
        }
    }

    #[test]
    fn d21_inicio_y_acerca_sin_enlaces_externos() {
        let inicio = [
            StartLink::command("Inicio", None, "window.home"),
            StartLink::url("Aprender", None, crate::links::TUTORIALS),
            StartLink::url("Discord", None, crate::links::DISCORD),
        ];
        let quedan: Vec<StartLink> = inicio.into_iter().filter(|l| !enlace_externo(l)).collect();
        assert_eq!(quedan.len(), 1);
        assert!(matches!(quedan[0].target, StartLinkTarget::Command(_)));

        use craft::ui::patterns::form_dialogs::AboutLink;
        let info = AboutInfo::new("D21 Lienzo", "Editor", "0.24.1")
            .community(AboutLink::new("Discord", crate::links::DISCORD))
            .links([AboutLink::new("Sitio", crate::links::APP_PAGE), AboutLink::new("GitHub", crate::links::GITHUB), AboutLink::new("ATLAS", crate::d21_atlas::ATLAS_URL)]);
        let info = acerca_sin_externos(info);
        assert!(info.community.is_none());
        assert_eq!(info.links.len(), 1, "ATLAS se queda");
        assert!(info.links.iter().all(|l| !url_externa(&l.url)), "sin enlaces de upstream");
    }
}
