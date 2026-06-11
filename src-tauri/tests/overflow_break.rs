//! #16 Palabra más ancha que la columna + robustez de palabras larguísimas.
//! - Una palabra que cabe en una línea COMPLETA nunca se parte por la fuerza (se mueve
//!   entera); solo se parte por carácter la que no entra ni en una línea llena (URL gigante).
//! - Palabras de >45 bytes ya no panican (hypher con feature `alloc`).

use paged_rs::engine::{ChapterFlow, FlowConfig, PageLayout, SceneBreakConfig, Typesetter};
use paged_rs::hyphen::DocLang;
use paged_rs::layout::PageConfig;

fn page(width: f32) -> PageConfig {
    PageConfig { width, height: 820.0, margin: 20.0, font_size: 18.0, line_height: 26.0, margins: Default::default() }
}
fn cfg(hyphenate: bool) -> FlowConfig {
    FlowConfig {
        justify: false, hyphenate, left_min: 2, right_min: 3, max_consec_hyphen: 2,
        widow_orphan_min: 0, indent: 0.0, para_gap: 0.0, smart_quotes: false,
        hanging_punct: false, baseline_grid: false,
    }
}
fn flow(ts: &mut Typesetter, p: &PageConfig, cfg: FlowConfig, text: &str) -> Vec<PageLayout> {
    let ch = ChapterFlow {
        text: text.to_string(), lang: DocLang::Es, first_page_body_top: p.printable_top(),
        capital_hole: None, scaps: None, runs: vec![],
    };
    ts.flow_document(p, &[], cfg, p.printable_top(), p.printable_bottom(), &[ch], &[], &SceneBreakConfig::default(), false, 1)
}
fn all_texts(pages: &[PageLayout]) -> Vec<String> {
    pages.iter().flat_map(|pg| pg.placements.iter()).map(|p| p.text.clone()).collect()
}

#[test]
fn word_fitting_full_line_is_not_force_broken() {
    // "dientes" cabe de sobra en una línea de ~150 px → un solo placement, sin partir.
    let p = page(190.0); // body = 150
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let pages = flow(&mut ts, &p, cfg(false), "dientes");
    let texts = all_texts(&pages);
    assert_eq!(texts, vec!["dientes".to_string()], "una palabra que cabe no se parte (fue {texts:?})");
}

#[test]
fn overlong_word_is_force_broken_to_fit() {
    // Token único sin guionado (hyphenate=false) más ancho que la columna → corte forzado
    // por carácter: varios trozos, cada uno ≤ ancho de columna, sin guion, y su unión == token.
    let p = page(120.0); // body = 100
    let body_w = p.body_right(true) - p.body_left(true);
    let word = "supercalifragilisticoespialidosoextralargoluegoaunmas";
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let pages = flow(&mut ts, &p, cfg(false), word);
    let texts = all_texts(&pages);

    assert!(texts.len() >= 2, "la palabra sobre-ancha debe partirse en ≥2 trozos (fue {texts:?})");
    assert_eq!(texts.concat(), word, "la unión de los trozos reconstruye la palabra");
    for pg in &pages {
        for pl in &pg.placements {
            assert!(!pl.soft_hyphen, "el corte forzado no añade guion (URL-safe)");
            let w = ts.measure_text(&pl.text);
            assert!(w <= body_w + 1.0, "cada trozo cabe en la columna ({} > {})", w, body_w);
        }
    }
}

#[test]
fn very_long_word_does_not_panic() {
    // >45 bytes: antes panicaba (hypher sin `alloc`). Ahora compone sin crashear.
    let p = page(400.0);
    let word = "a".repeat(300);
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let pages = flow(&mut ts, &p, cfg(true), &word);
    assert!(!pages.is_empty(), "compone la palabra larguísima sin panic");
    assert_eq!(all_texts(&pages).concat(), word, "no pierde ni duplica caracteres");
}
