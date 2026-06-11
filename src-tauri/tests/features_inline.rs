//! Características nuevas de estilo en línea y subtítulos:
//!   - `RunStyle.script` (super/subíndice): tamaño reducido + baseline desplazada.
//!   - `RunStyle.color` / `RunStyle.highlight`: tinta y marcador por run (PNG y PDF).
//!   - Subtítulos `[h2]`/`[h3]`: marcador fuera, negrita, escala (h2) y keep-with-next.

use paged_rs::engine::{Canvas, ChapterFlow, FlowConfig, InsertGeom, PageLayout, RunStyle, SceneBreakConfig, ScriptPos, StyledRun, Typesetter, H2_SCALE, SCRIPT_SCALE};
use paged_rs::hyphen::DocLang;
use paged_rs::layout::PageConfig;

fn page() -> PageConfig {
    PageConfig { width: 620.0, height: 372.0, margin: 56.0, font_size: 18.0, line_height: 26.0, margins: Default::default() }
}
fn cfg() -> FlowConfig {
    FlowConfig { justify: false, hyphenate: false, left_min: 2, right_min: 3, max_consec_hyphen: 2, widow_orphan_min: 0, indent: 0.0, para_gap: 0.0, smart_quotes: false, hanging_punct: false, baseline_grid: false }
}
fn flow_runs(ts: &mut Typesetter, runs: Vec<StyledRun>) -> Vec<PageLayout> {
    let p = page();
    let ch = ChapterFlow { text: String::new(), lang: DocLang::Es, first_page_body_top: p.printable_top(), capital_hole: None, scaps: None, runs };
    ts.flow_document(&p, &[] as &[InsertGeom], cfg(), p.printable_top(), p.printable_bottom(), &[ch], &[], &SceneBreakConfig::default(), false, 1)
}
fn flow_text(ts: &mut Typesetter, text: &str) -> Vec<PageLayout> {
    let p = page();
    let ch = ChapterFlow { text: text.to_string(), lang: DocLang::Es, first_page_body_top: p.printable_top(), capital_hole: None, scaps: None, runs: vec![] };
    ts.flow_document(&p, &[] as &[InsertGeom], cfg(), p.printable_top(), p.printable_bottom(), &[ch], &[], &SceneBreakConfig::default(), false, 1)
}
fn run(t: &str, style: RunStyle) -> StyledRun {
    StyledRun { text: t.into(), style }
}
fn page_text(pg: &PageLayout) -> String {
    pg.placements.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join(" ")
}

// ---------------------------------------------------------------------------
// Super / subíndice
// ---------------------------------------------------------------------------

#[test]
fn superscript_scales_and_raises() {
    let mut ts = Typesetter::new(page().font_size, page().line_height);
    let runs = vec![
        run("x", RunStyle::default()),
        run("2", RunStyle { script: ScriptPos::Super, ..Default::default() }),
        run(" más", RunStyle::default()),
    ];
    let pages = flow_runs(&mut ts, runs);
    let pls = &pages[0].placements;
    assert_eq!(pls.len(), 3);
    let base = pls[0].y;
    let sup = &pls[1];
    assert!((sup.scale - SCRIPT_SCALE).abs() < 0.001, "superíndice escala {}", sup.scale);
    assert!(sup.y < base - 1.0, "superíndice sube la baseline: {} vs {}", sup.y, base);
    assert!(!sup.space_before, "el ² va pegado a la x");
    // El run normal siguiente vuelve a la línea base y tamaño.
    assert!((pls[2].scale - 1.0).abs() < 0.001 && (pls[2].y - base).abs() < 0.5);
}

#[test]
fn subscript_scales_and_drops() {
    let mut ts = Typesetter::new(page().font_size, page().line_height);
    let runs = vec![
        run("H", RunStyle::default()),
        run("2", RunStyle { script: ScriptPos::Sub, ..Default::default() }),
        run("O", RunStyle::default()),
    ];
    let pages = flow_runs(&mut ts, runs);
    let pls = &pages[0].placements;
    assert_eq!(pls.len(), 3);
    let base = pls[0].y;
    let sub = &pls[1];
    assert!((sub.scale - SCRIPT_SCALE).abs() < 0.001);
    assert!(sub.y > base + 1.0, "subíndice baja la baseline: {} vs {}", sub.y, base);
    assert!(!sub.space_before && !pls[2].space_before, "H2O va pegado");
}

#[test]
fn script_width_is_reduced() {
    // El ancho del superíndice debe ser el del texto ESCALADO, no el del cuerpo: si
    // midiera a tamaño cuerpo, "x2" colocaría la O más lejos.
    let mut ts = Typesetter::new(page().font_size, page().line_height);
    let w_norm = {
        let pages = flow_runs(&mut ts, vec![run("mm", RunStyle::default()), run("X", RunStyle::default())]);
        pages[0].placements[1].x
    };
    let w_sup = {
        let pages = flow_runs(&mut ts, vec![run("mm", RunStyle { script: ScriptPos::Super, ..Default::default() }), run("X", RunStyle::default())]);
        pages[0].placements[1].x
    };
    assert!(w_sup < w_norm - 1.0, "el tramo super reduce el avance: {w_sup} vs {w_norm}");
}

// ---------------------------------------------------------------------------
// Color / resaltado
// ---------------------------------------------------------------------------

#[test]
fn color_and_highlight_change_pixels() {
    let mut ts = Typesetter::new(page().font_size, page().line_height);
    let plain = flow_runs(&mut ts, vec![run("Palabra", RunStyle::default())]);
    let colored = flow_runs(&mut ts, vec![run("Palabra", RunStyle { color: Some([200, 30, 30]), ..Default::default() })]);
    let hl = flow_runs(&mut ts, vec![run("Palabra", RunStyle { highlight: Some([255, 240, 120]), ..Default::default() })]);

    let render = |ts: &mut Typesetter, pages: &[PageLayout]| {
        let mut c = Canvas::new(620, 372, 255, 255, 255);
        ts.paint(&mut c, &pages[0].placements);
        c.px
    };
    let a = render(&mut ts, &plain);
    let b = render(&mut ts, &colored);
    let c = render(&mut ts, &hl);
    assert_ne!(a, b, "la tinta de color cambia el raster");
    assert_ne!(a, c, "el resaltado cambia el raster");
    // El resaltado pinta píxeles del color pedido en algún lugar.
    let has_hl = c.chunks(4).any(|px| px[0] == 255 && px[1] == 240 && px[2] == 120);
    assert!(has_hl, "hay píxeles del color del marcador");
}

#[test]
fn geometry_unchanged_by_color() {
    // color/highlight NO afectan la geometría (mismo layout, solo tinta).
    let mut ts = Typesetter::new(page().font_size, page().line_height);
    let plain = flow_runs(&mut ts, vec![run("Texto de prueba para comparar geometría", RunStyle::default())]);
    let styled = flow_runs(&mut ts, vec![run("Texto de prueba para comparar geometría", RunStyle { color: Some([0, 0, 200]), highlight: Some([255, 255, 0]), ..Default::default() })]);
    let ga: Vec<(String, i32, i32)> = plain[0].placements.iter().map(|p| (p.text.clone(), p.x as i32, p.y as i32)).collect();
    let gb: Vec<(String, i32, i32)> = styled[0].placements.iter().map(|p| (p.text.clone(), p.x as i32, p.y as i32)).collect();
    assert_eq!(ga, gb);
}

// ---------------------------------------------------------------------------
// Subtítulos [h2] / [h3]
// ---------------------------------------------------------------------------

#[test]
fn h2_marker_stripped_bold_scaled() {
    let mut ts = Typesetter::new(page().font_size, page().line_height);
    let pages = flow_text(&mut ts, "[h2] El subtítulo\n\nCuerpo del texto.");
    let pls = &pages[0].placements;
    assert!(!page_text(&pages[0]).contains("[h2]"), "marcador fuera");
    let heading: Vec<_> = pls.iter().filter(|p| p.text == "El" || p.text == "subtítulo").collect();
    assert_eq!(heading.len(), 2);
    for h in &heading {
        assert!(h.style.bold, "subtítulo en negrita");
        assert!((h.scale - H2_SCALE).abs() < 0.001, "h2 escala {}", h.scale);
    }
    let body: Vec<_> = pls.iter().filter(|p| p.text == "Cuerpo").collect();
    assert!(body[0].style.bold == false && (body[0].scale - 1.0).abs() < 0.001);
}

#[test]
fn h3_marker_stripped_bold_unscaled() {
    let mut ts = Typesetter::new(page().font_size, page().line_height);
    let pages = flow_text(&mut ts, "[h3] Sub menor\n\nCuerpo.");
    let pls = &pages[0].placements;
    assert!(!page_text(&pages[0]).contains("[h3]"));
    let h = pls.iter().find(|p| p.text == "Sub").unwrap();
    assert!(h.style.bold && (h.scale - 1.0).abs() < 0.001, "h3 = negrita a tamaño cuerpo");
}

#[test]
fn heading_keeps_with_next_paragraph() {
    // Página de 10 renglones; 9 de relleno + [h2] al renglón 10: el subtítulo NO puede
    // quedar solo al pie — baja entero con su párrafo a la hoja 2 (keep-with-next).
    let mut ts = Typesetter::new(page().font_size, page().line_height);
    let filler: String = (0..9).map(|i| format!("relleno{i}")).collect::<Vec<_>>().join("\n\n");
    let text = format!("{filler}\n\n[h2] Título\n\nCuerpoX del párrafo.");
    let pages = flow_text(&mut ts, &text);
    assert!(pages.len() >= 2);
    let p1 = page_text(&pages[0]);
    let p2 = page_text(&pages[1]);
    assert!(!p1.contains("Título"), "el subtítulo no queda al pie de la hoja 1: {p1}");
    assert!(p2.contains("Título") && p2.contains("CuerpoX"), "subtítulo + párrafo juntos en hoja 2: {p2}");
}

#[test]
fn heading_last_paragraph_no_panic() {
    // [h2] como ÚLTIMO párrafo (sin siguiente): no debe panicar ni perder el texto.
    let mut ts = Typesetter::new(page().font_size, page().line_height);
    let pages = flow_text(&mut ts, "Cuerpo.\n\n[h2] Final");
    let all: String = pages.iter().map(page_text).collect::<Vec<_>>().join(" ");
    assert!(all.contains("Final"));
}

#[test]
fn heading_marker_alone_prints_nothing() {
    let mut ts = Typesetter::new(page().font_size, page().line_height);
    let pages = flow_text(&mut ts, "[h2]\n\nCuerpo.");
    let all: String = pages.iter().map(page_text).collect::<Vec<_>>().join(" ");
    assert!(!all.contains("[h2]") && all.contains("Cuerpo."));
}
