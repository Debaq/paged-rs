//! Cortes manuales y keep-together: salto de columna ([columnbreak]) y bloque keep
//! ([keep] … [endkeep]). El salto de página ([pagebreak]) ya existía; aquí se cubren los
//! nuevos. Markers de un solo token en su propio párrafo (entre líneas en blanco).

use paged_rs::engine::{ChapterFlow, FlowConfig, InsertGeom, PageLayout, SceneBreakConfig, Typesetter};
use paged_rs::hyphen::DocLang;
use paged_rs::layout::{PageConfig, Rectf};

// Página de 10 renglones de cuerpo: printable = 372-2·56 = 260 = 10·26.
fn page() -> PageConfig {
    PageConfig { width: 620.0, height: 372.0, margin: 56.0, font_size: 18.0, line_height: 26.0, margins: Default::default() }
}
fn cfg() -> FlowConfig {
    FlowConfig {
        justify: false, hyphenate: false, left_min: 2, right_min: 3, max_consec_hyphen: 2,
        widow_orphan_min: 0, indent: 0.0, para_gap: 0.0, smart_quotes: false,
        hanging_punct: false, baseline_grid: false,
    }
}
fn flow(ts: &mut Typesetter, text: &str, inserts: &[InsertGeom]) -> Vec<PageLayout> {
    let p = page();
    let ch = ChapterFlow {
        text: text.to_string(),
        lang: DocLang::Es,
        first_page_body_top: p.printable_top(),
        capital_hole: None,
        scaps: None,
        runs: vec![],
    };
    ts.flow_document(&p, inserts, cfg(), p.printable_top(), p.printable_bottom(), &[ch], &[], &SceneBreakConfig::default(), false, 1)
}

/// Texto visible de una hoja (junta los placements; suficiente para buscar centinelas).
fn page_text(pg: &PageLayout) -> String {
    pg.placements.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join(" ")
}
fn pages_with(pages: &[PageLayout], needle: &str) -> usize {
    pages.iter().filter(|pg| page_text(pg).contains(needle)).count()
}

#[test]
fn keep_block_not_split_across_pages() {
    // 8 párrafos de relleno (1 renglón c/u) + bloque keep de 4 renglones. La hoja tiene 10
    // renglones: sin keep, 2 del bloque caben al pie y 2 pasan a la 2ª hoja (se parte).
    let filler: String = (0..8).map(|i| format!("rellenoX{i}")).collect::<Vec<_>>().join("\n\n");
    let zebra: String = (0..4).map(|i| format!("ZEBRA{i}")).collect::<Vec<_>>().join("\n\n");

    let mut ts = Typesetter::new(page().font_size, page().line_height);

    // Sin marcadores keep: el bloque se parte → ZEBRA aparece en 2 hojas.
    let plain = format!("{filler}\n\n{zebra}");
    let off = flow(&mut ts, &plain, &[]);
    assert_eq!(pages_with(&off, "ZEBRA"), 2, "sin keep, el bloque se reparte en 2 hojas");

    // Con [keep]…[endkeep]: el bloque no entra entero al pie → baja completo a la 2ª hoja.
    let kept = format!("{filler}\n\n[keep]\n\n{zebra}\n\n[endkeep]");
    let on = flow(&mut ts, &kept, &[]);
    assert_eq!(pages_with(&on, "ZEBRA"), 1, "con keep, el bloque queda íntegro en una hoja");
    // Y la 1ª hoja conserva solo el relleno (el bloque se empujó).
    assert!(!page_text(&on[0]).contains("ZEBRA"), "la 1ª hoja no debe tener parte del bloque keep");
    // Los marcadores no se imprimen.
    assert!(!on.iter().any(|pg| page_text(pg).contains("keep")), "los marcadores [keep] no se renderizan");
}

#[test]
fn keep_block_larger_than_page_still_splits() {
    // Un bloque keep más alto que la hoja (12 renglones > 10) DEBE partirse: no hay forma de
    // mantenerlo junto. Arranca al tope de su hoja y se permite el corte.
    let zebra: String = (0..12).map(|i| format!("BIG{i}")).collect::<Vec<_>>().join("\n\n");
    let text = format!("[keep]\n\n{zebra}\n\n[endkeep]");
    let mut ts = Typesetter::new(page().font_size, page().line_height);
    let pages = flow(&mut ts, &text, &[]);
    assert!(pages.len() >= 2, "12 renglones no caben en 10 → ≥2 hojas");
    assert_eq!(pages_with(&pages, "BIG"), pages.len(), "el bloque sobre-alto se reparte en todas las hojas");
}

#[test]
fn column_break_jumps_to_next_column() {
    // Modo columnas: un inserto rectangular centrado parte la banda en 2 columnas. Un
    // [columnbreak] tras la 1ª palabra debe mandar el resto a la columna derecha.
    let p = page();
    // Hueco central que deja 2 columnas a los lados, en toda la altura del cuerpo.
    let hole = Rectf { x: p.width / 2.0 - 60.0, y: p.printable_top(), w: 120.0, h: p.printable_bottom() - p.printable_top() };
    let ins = [InsertGeom { page: 1, exclusion: hole, silhouette: None, columns: true }];

    let text = "izquierda\n\n[columnbreak]\n\nderecha";
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let pages = flow(&mut ts, &text, &ins);

    // Ambas palabras en la 1ª hoja, pero "derecha" arranca a la derecha del hueco.
    let lx = pages[0].placements.iter().find(|p| p.text == "izquierda").expect("izquierda colocada").x;
    let rx = pages[0].placements.iter().find(|p| p.text == "derecha").expect("derecha colocada").x;
    assert!(rx > hole.x + hole.w - 1.0, "tras [columnbreak], 'derecha' cae en la columna derecha (x={rx})");
    assert!(lx < hole.x, "'izquierda' quedó en la columna izquierda (x={lx})");
    // El marcador no se imprime.
    assert!(!pages.iter().any(|pg| page_text(pg).contains("columnbreak")), "el marcador no se renderiza");
}
