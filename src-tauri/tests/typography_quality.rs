//! Calidad tipográfica: puntuación colgante / márgenes ópticos (#3) y rejilla de base (#4).
//! Ambas son opt-in (`FlowConfig.hanging_punct` / `baseline_grid`); con el default en false
//! la salida es idéntica a la previa (lo cubre `regression.rs`).

use paged_rs::engine::{ChapterFlow, FlowConfig, PageLayout, SceneBreakConfig, Typesetter};
use paged_rs::hyphen::DocLang;
use paged_rs::layout::PageConfig;

fn page() -> PageConfig {
    PageConfig { width: 620.0, height: 820.0, margin: 56.0, font_size: 18.0, line_height: 26.0, margins: Default::default() }
}
fn base_cfg() -> FlowConfig {
    FlowConfig {
        justify: true, hyphenate: true, left_min: 2, right_min: 3, max_consec_hyphen: 2,
        widow_orphan_min: 2, indent: 0.0, para_gap: 10.0, smart_quotes: false,
        hanging_punct: false, baseline_grid: false,
    }
}
fn flow(ts: &mut Typesetter, cfg: FlowConfig, text: &str) -> Vec<PageLayout> {
    let p = page();
    let ch = ChapterFlow {
        text: text.to_string(),
        lang: DocLang::Es,
        first_page_body_top: p.printable_top(),
        capital_hole: None,
        scaps: None,
        runs: vec![],
    };
    ts.flow_document(&p, &[], cfg, p.printable_top(), p.printable_bottom(), &[ch], &[], &SceneBreakConfig::default(), false, 1)
}

const LONG: &str = "La paginacion tipografica del libro exige una justificacion impecable de \
cada renglon para que el bloque de texto no abra rios de espacio ni quede descuadrado al pie de \
la columna mientras el lector recorre las lineas sucesivas del parrafo con comodidad.";

#[test]
fn baseline_grid_snaps_all_baselines() {
    let p = page();
    let lh = p.line_height;
    let top = p.printable_top();
    let on_grid = |y: f32| {
        let k = ((y - top) / lh).round();
        (y - (top + k * lh)).abs() < 0.01
    };
    let text = format!("{LONG}\n\n{LONG}"); // 2 párrafos → el para_gap mete un salto fraccional

    let mut ts = Typesetter::new(p.font_size, p.line_height);
    // Sin grid: el para_gap (10 px, no múltiplo de 26) deja al menos una línea fuera de grilla.
    let off = flow(&mut ts, base_cfg(), &text);
    assert!(
        off.iter().flat_map(|pg| &pg.placements).any(|pl| !on_grid(pl.y)),
        "sin baseline_grid, el para_gap fraccional debe sacar líneas de la grilla"
    );
    // Con grid: TODAS las baselines caen en origin + k·lh.
    let mut cfg = base_cfg();
    cfg.baseline_grid = true;
    let on = flow(&mut ts, cfg, &text);
    assert!(
        on.iter().flat_map(|pg| &pg.placements).all(|pl| on_grid(pl.y)),
        "con baseline_grid, todas las baselines deben estar en la grilla"
    );
}

#[test]
fn hanging_punct_left_overhang() {
    // Una frase entrecomillada: la « de apertura cuelga a la izquierda exactamente su ancho.
    let text = format!("«{LONG}»");
    let p = page();
    let mut ts = Typesetter::new(p.font_size, p.line_height);

    let off = flow(&mut ts, base_cfg(), &text);
    let x_off = off[0].placements[0].x;
    assert!(off[0].placements[0].text.starts_with('«'), "el 1er token abre con «");

    let mut cfg = base_cfg();
    cfg.hanging_punct = true;
    let on = flow(&mut ts, cfg, &text);
    let x_on = on[0].placements[0].x;

    let qw = ts.measure_text("«");
    assert!(x_on < x_off, "con cuelgue, el 1er token se desplaza hacia afuera");
    assert!((x_off - x_on - qw).abs() < 0.5, "el cuelgue izquierdo == ancho de la «");
}

#[test]
fn hanging_punct_right_overhang() {
    // Texto con comas frecuentes → líneas justificadas que terminan en ",". Con cuelgue, la
    // coma sobresale del margen derecho; sin cuelgue, el borde queda exactamente en él.
    let text = "raton, ".repeat(80);
    let p = page();
    let right = p.body_right(true);
    let mut ts = Typesetter::new(p.font_size, p.line_height);

    let extent = |pg: &[PageLayout], ts: &mut Typesetter| -> f32 {
        let mut m = 0f32;
        for pl in pg.iter().flat_map(|p| &p.placements) {
            m = m.max(pl.x + ts.measure_text(&pl.text));
        }
        m
    };

    let off = flow(&mut ts, base_cfg(), &text);
    let max_off = extent(&off, &mut ts);
    assert!(max_off <= right + 1.0, "sin cuelgue, ninguna línea pasa el margen derecho (fue {max_off} vs {right})");

    let mut cfg = base_cfg();
    cfg.hanging_punct = true;
    let on = flow(&mut ts, cfg, &text);
    let max_on = extent(&on, &mut ts);
    assert!(max_on > right + 1.0, "con cuelgue, alguna coma debe sobresalir del margen derecho (fue {max_on} vs {right})");
}

#[test]
fn capital_suppresses_first_line_indent() {
    // BUG: con sangría de 1ª línea + letra capital, el texto arrancaba `indent` px MÁS allá
    // del hueco de la capital (palabra muy lejos de la capital). Fix: la línea de la capital
    // no se sangra. El 2º párrafo SÍ debe sangrarse.
    use paged_rs::layout::Rectf;
    let p = page();
    let indent = 28.0;
    let mut cfg = base_cfg();
    cfg.indent = indent;

    // Hueco de capital de 3 líneas, anclado al margen izquierdo del cuerpo.
    let left = p.body_left(true);
    let cap_right = left + 44.0;
    let hole = Rectf { x: left, y: p.printable_top(), w: cap_right - left, h: 3.0 * p.line_height };
    let text = format!("{LONG}\n\n{LONG}");

    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let ch = ChapterFlow {
        text,
        lang: DocLang::Es,
        first_page_body_top: p.printable_top(),
        capital_hole: Some(hole),
        scaps: None,
        runs: vec![],
    };
    let pages = ts.flow_document(&p, &[], cfg, p.printable_top(), p.printable_bottom(), &[ch], &[], &SceneBreakConfig::default(), false, 1);

    // 1ª línea del 1er párrafo: arranca pegada a la capital (≈ borde derecho del hueco), SIN
    // sumar la sangría.
    let first = &pages[0].placements[0];
    assert!(
        (first.x - cap_right).abs() < 2.0,
        "el texto debe pegarse a la capital (x={}, capital_right={cap_right}); no sumar la sangría",
        first.x
    );
    assert!(first.x < cap_right + indent - 1.0, "no debe quedar el hueco de la sangría tras la capital");
}
