//! Rich text: runs con estilo (bold/italic/underline/strike) + catálogo de fuentes
//! exclusivo (AmazonEndure). Continuidad con runs, medición por face, y dibujo de
//! underline/strike.

use paged_rs::engine::{ChapterFlow, FlowConfig, PageLayout, RunStyle, StyledRun, Typesetter};
use paged_rs::hyphen::DocLang;
use paged_rs::layout::PageConfig;
use tiny_skia::Pixmap;

fn page() -> PageConfig {
    PageConfig { width: 620.0, height: 820.0, margin: 56.0, font_size: 18.0, line_height: 26.0, margins: Default::default() }
}
fn cfg() -> FlowConfig {
    FlowConfig { justify: true, hyphenate: true, left_min: 2, right_min: 3, max_consec_hyphen: 2, widow_orphan_min: 2, indent: 0.0, para_gap: 11.7, smart_quotes: false, hanging_punct: false, baseline_grid: false }
}
fn run(text: &str, bold: bool, italic: bool, underline: bool, strike: bool) -> StyledRun {
    StyledRun { text: text.to_string(), style: RunStyle { bold, italic, underline, strike, ..Default::default() } }
}
fn flow_runs(ts: &mut Typesetter, runs: Vec<StyledRun>) -> Vec<PageLayout> {
    let p = page();
    let ch = ChapterFlow {
        text: String::new(),
        lang: DocLang::Es,
        first_page_body_top: p.printable_top(),
        capital_hole: None,
        scaps: None,
        runs,
    };
    ts.flow_document(&p, &[], cfg(), p.printable_top(), p.printable_bottom(), &[ch], &[], &paged_rs::engine::SceneBreakConfig::default(), false, 1)
}

/// Reconstruye la CADENA visible desde los placements: junta con espacio solo donde
/// `space_before` (los "glued" no llevan espacio), y deshace los guiones blandos.
fn reconstruct_string(pages: &[PageLayout]) -> String {
    let mut s = String::new();
    let mut first = true;
    let mut pending_hyphen = false;
    for pg in pages {
        for p in &pg.placements {
            let piece = if p.soft_hyphen { &p.text[..p.text.len() - 1] } else { &p.text[..] };
            if !first && p.space_before && !pending_hyphen {
                s.push(' ');
            }
            s.push_str(piece);
            pending_hyphen = p.soft_hyphen;
            first = false;
        }
    }
    s
}

#[test]
fn continuity_with_mixed_runs() {
    let mut ts = Typesetter::new(18.0, 26.0);
    // Mezcla de las 4 marcas + normal, con espacios normales entre runs.
    let runs = vec![
        run("El otorrinolaringologo ", false, false, false, false),
        run("anticonstitucionalmente", true, false, false, false),
        run(" celebre ", false, false, false, false),
        run("paralelepipedo", false, true, false, false),
        run(" esternocleidomastoideo ", false, false, true, false),
        run("desoxirribonucleico", false, false, false, true),
        run(" no desborda la columna ni abre rios de espacio entre las palabras del renglon en Constantinopla repetidas veces para cruzar varias lineas y forzar guionado del flujo.", false, false, false, false),
    ];
    let visible: String = runs.iter().map(|r| r.text.as_str()).collect::<String>();
    let want = visible.split_whitespace().collect::<Vec<_>>().join(" ");

    let pages = flow_runs(&mut ts, runs);
    assert_eq!(reconstruct_string(&pages), want, "continuidad rota con runs mezclados");
}

#[test]
fn midword_style_glued_no_space() {
    let mut ts = Typesetter::new(18.0, 26.0);
    // "un" regular + "creible" en negrita, SIN espacio entre runs → una sola palabra.
    let runs = vec![run("un", false, false, false, false), run("creible", true, false, false, false)];
    let pages = flow_runs(&mut ts, runs);
    assert_eq!(reconstruct_string(&pages), "uncreible", "glued no debe insertar espacio");
    // Y son 2 placements (mono-estilo cada uno) pegados.
    let n: usize = pages.iter().map(|p| p.placements.len()).sum();
    assert_eq!(n, 2);
}

#[test]
fn faces_differ_by_style() {
    let mut ts = Typesetter::new(18.0, 26.0);
    let t = "Constantinopla";
    let reg = ts.measure_run(t, RunStyle::default());
    let bold = ts.measure_run(t, RunStyle { bold: true, ..Default::default() });
    let ital = ts.measure_run(t, RunStyle { italic: true, ..Default::default() });
    let bi = ts.measure_run(t, RunStyle { bold: true, italic: true, ..Default::default() });
    // El catálogo mapeó 4 faces distintas: bold (SemiBold) es más ancho que regular,
    // y los 4 anchos no son todos iguales.
    assert!(bold > reg, "bold (SemiBold) debe medir > regular: {bold} vs {reg}");
    assert!((ital - reg).abs() > 0.01 || (bi - bold).abs() > 0.01, "italic debe diferir de regular");
    assert!(reg > 0.0, "el catálogo debe medir algo (fuente cargada)");
}

#[test]
fn underline_and_strike_draw_lines() {
    use paged_rs::engine::Canvas;
    let mut ts = Typesetter::new(20.0, 28.0);
    // Una palabra subrayada y otra tachada, en una banda conocida.
    let runs = vec![run("Subrayado", false, false, true, false), run("Tachado", false, false, false, true)];
    // Render manual: pinta los placements en un canvas blanco y busca las líneas.
    let pages = {
        let p = PageConfig { width: 400.0, height: 120.0, margin: 20.0, font_size: 20.0, line_height: 28.0, margins: Default::default() };
        let ch = ChapterFlow { text: String::new(), lang: DocLang::Es, first_page_body_top: p.printable_top(), capital_hole: None, scaps: None, runs };
        ts.flow_document(&p, &[], cfg(), p.printable_top(), p.printable_bottom(), &[ch], &[], &paged_rs::engine::SceneBreakConfig::default(), false, 1)
    };
    let mut canvas = Canvas::new(400, 120, 255, 255, 255);
    ts.paint(&mut canvas, &pages[0].placements);

    // Busca, en las columnas de cada palabra, una fila con muchos píxeles de tinta
    // contiguos (la línea de underline/strike) que NO sea parte de un glifo.
    let has_long_horizontal_ink = |canvas: &Canvas| -> bool {
        for y in 0..canvas.h {
            let mut runlen = 0u32;
            let mut maxrun = 0u32;
            for x in 0..canvas.w {
                let i = ((y * canvas.w + x) * 4) as usize;
                let dark = canvas.px[i] < 120 && canvas.px[i + 1] < 120 && canvas.px[i + 2] < 120;
                if dark {
                    runlen += 1;
                    maxrun = maxrun.max(runlen);
                } else {
                    runlen = 0;
                }
            }
            if maxrun >= 60 {
                return true; // una línea horizontal larga = underline o strike
            }
        }
        false
    };
    assert!(has_long_horizontal_ink(&canvas), "deben dibujarse las líneas de underline/strike");
}

#[test]
fn plain_text_still_works() {
    // Sin runs (runs vacío) → camino plain, idéntico a antes.
    let mut ts = Typesetter::new(18.0, 26.0);
    let p = page();
    let ch = ChapterFlow {
        text: "El paralelepipedo esternocleidomastoideo conserva su flujo normal sin estilos en linea ninguno.".into(),
        lang: DocLang::Es,
        first_page_body_top: p.printable_top(),
        capital_hole: None,
        scaps: None,
        runs: vec![],
    };
    let pages = ts.flow_document(&p, &[], cfg(), p.printable_top(), p.printable_bottom(), &[ch], &[], &paged_rs::engine::SceneBreakConfig::default(), false, 1);
    assert!(!pages.is_empty());
    assert!(pages[0].placements.iter().all(|pl| pl.style == RunStyle::default()));
    let _ = Pixmap::new(1, 1); // (tiny_skia importado)
}
