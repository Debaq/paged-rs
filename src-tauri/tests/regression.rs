//! Suite de regresión formal del MOTOR (corre con `cargo test`). Reemplaza a los
//! ejemplos-de-fase manuales: si algo se rompe al embeber en PlumAI, esto avisa.
//!
//! Garantía central: CONTINUIDAD — el flujo no pierde ni reordena texto (reconstruir los
//! placements, deshaciendo los guiones blandos, devuelve la fuente token a token).

use paged_rs::engine::{ChapterFlow, FlowConfig, InsertGeom, PageLayout, Typesetter};
use paged_rs::hyphen::DocLang;
use paged_rs::layout::{
    image_rect, line_segments, place_image, CaptionSide, FrameSpec, FrameStyle, Gutter, ImageMode,
    ImageSpec, Margins, ObjectFit, PageConfig, Rectf,
};
use paged_rs::silhouette::{BlockMode, SilMode, Silhouette};

const BODY: &str = "La paginación tipográfica del otorrinolaringólogo exige una justificación \
impecable: el electroencefalografista anticonstitucionalmente meticuloso comprueba que el \
paralelepípedo esternocleidomastoideo y el desoxirribonucleico no desbordan la columna ni abren \
ríos de espacio entre las palabras de cada renglón del párrafo en Constantinopla.";

fn page() -> PageConfig {
    PageConfig { width: 620.0, height: 820.0, margin: 56.0, font_size: 18.0, line_height: 26.0, margins: Default::default() }
}
fn cfg(hyphenate: bool) -> FlowConfig {
    FlowConfig { justify: true, hyphenate, left_min: 2, right_min: 3, max_consec_hyphen: 2, widow_orphan_min: 2, indent: 0.0, para_gap: 11.7, smart_quotes: false, hanging_punct: false, baseline_grid: false }
}
fn no_frame() -> FrameSpec {
    FrameSpec { style: FrameStyle::None, offset: 0.0, thin: 1.5, thick: 4.0, sep: 3.0, thick_outside: true, bracket_len: 40.0, color: [0, 0, 0] }
}
fn box_spec(pos: u8, w: f32, h: f32) -> ImageSpec {
    ImageSpec { mode: ImageMode::Box, position: pos, w, h, pad_x: 0.0, pad_y: 0.0, gutter: Gutter::uniform(12.0), frame: no_frame(), caption_side: CaptionSide::None, object_fit: ObjectFit::Fill, stack_dir: Default::default(), stack_gap: 16.0 }
}
fn chapter(text: &str) -> ChapterFlow {
    ChapterFlow { text: text.to_string(), lang: DocLang::Es, first_page_body_top: page().printable_top(), capital_hole: None, scaps: None, runs: vec![] }
}

/// Reconstruye el texto desde los placements (deshace los guiones blandos del guionado).
fn reconstruct(pages: &[PageLayout]) -> Vec<String> {
    let mut toks = Vec::new();
    let mut buf = String::new();
    for pg in pages {
        for p in &pg.placements {
            if p.soft_hyphen {
                buf.push_str(&p.text[..p.text.len() - 1]);
            } else {
                buf.push_str(&p.text);
                toks.push(std::mem::take(&mut buf));
            }
        }
    }
    if !buf.is_empty() {
        toks.push(buf);
    }
    toks
}
fn source(text: &str) -> Vec<String> {
    text.split_whitespace().map(|s| s.to_string()).collect()
}
fn decode(name: &str) -> (u32, u32, Vec<u8>) {
    let path = format!("{}/../{}", env!("CARGO_MANIFEST_DIR"), name);
    let pm = tiny_skia::Pixmap::decode_png(&std::fs::read(&path).expect("read png")).expect("decode");
    (pm.width(), pm.height(), pm.data().to_vec())
}
fn flow(ts: &mut Typesetter, geom: &[InsertGeom], cfg: FlowConfig, text: &str) -> Vec<PageLayout> {
    let p = page();
    ts.flow_document(&p, geom, cfg, p.printable_top(), p.printable_bottom(), &[chapter(text)], &[], &paged_rs::engine::SceneBreakConfig::default(), false, 1)
}

// --- CONTINUIDAD en cada modo del motor ---

#[test]
fn continuity_plain() {
    let mut ts = Typesetter::new(18.0, 26.0);
    let text = vec![BODY; 6].join("\n\n");
    let pages = flow(&mut ts, &[], cfg(true), &text);
    assert_eq!(reconstruct(&pages), source(&text));
    assert!(pages.len() >= 2, "el texto largo debe ocupar varias hojas");
}

#[test]
fn continuity_no_hyphen() {
    let mut ts = Typesetter::new(18.0, 26.0);
    let text = format!("{BODY}\n\n{BODY}");
    let pages = flow(&mut ts, &[], cfg(false), &text);
    assert_eq!(reconstruct(&pages), source(&text));
}

#[test]
fn continuity_box_hole_pos5() {
    let mut ts = Typesetter::new(18.0, 26.0);
    let text = format!("{BODY}\n\n{BODY}");
    let pl = place_image(&page(), &box_spec(5, 200.0, 200.0), true);
    let geom = [InsertGeom { page: 1, exclusion: pl.exclusion, silhouette: None, columns: false }];
    let pages = flow(&mut ts, &geom, cfg(true), &text);
    assert_eq!(reconstruct(&pages), source(&text));
}

#[test]
fn continuity_columns_pos5() {
    let mut ts = Typesetter::new(18.0, 26.0);
    let text = format!("{BODY}\n\n{BODY}");
    let pl = place_image(&page(), &box_spec(5, 200.0, 230.0), true);
    let geom = [InsertGeom { page: 1, exclusion: pl.exclusion, silhouette: None, columns: true }];
    let pages = flow(&mut ts, &geom, cfg(true), &text);
    assert_eq!(reconstruct(&pages), source(&text));
}

#[test]
fn continuity_silhouette_and_multi_insert() {
    let mut ts = Typesetter::new(18.0, 26.0);
    let text = format!("{BODY}\n\n{BODY}\n\n{BODY}");
    let p = page();
    let box_pl = place_image(&p, &box_spec(1, 160.0, 140.0), true);
    let sil_spec = box_spec(6, 220.0, 220.0);
    let sil_pl = place_image(&p, &sil_spec, true);
    let (w, h, rgba) = decode("e785d71c-6a99-4dad-8819-03be096f8ab7.png");
    let alpha: Vec<u8> = rgba.chunks_exact(4).map(|px| px[3]).collect();
    let sil = Silhouette::new(&alpha, w, h, sil_pl.visual, 128, 10.0, SilMode::A, false, BlockMode::Auto, 2.0, p.printable_left(), p.printable_right());
    let geom = [
        InsertGeom { page: 1, exclusion: box_pl.exclusion, silhouette: None, columns: false },
        InsertGeom { page: 1, exclusion: sil_pl.exclusion, silhouette: Some(&sil), columns: false },
    ];
    let pages = flow(&mut ts, &geom, cfg(true), &text);
    assert_eq!(reconstruct(&pages), source(&text), "continuidad con caja + silueta");
}

// --- INVARIANTES de line_segments (geometría, rápida) ---

#[test]
fn segments_no_hole_is_full_width() {
    let segs = line_segments(50.0, 550.0, 100.0, 126.0, &[], 8.0);
    assert_eq!(segs.len(), 1);
    assert_eq!((segs[0].start, segs[0].end), (50.0, 550.0));
}

#[test]
fn segments_centered_hole_splits_in_two() {
    let hole = Rectf { x: 250.0, y: 50.0, w: 100.0, h: 400.0 };
    let segs = line_segments(50.0, 550.0, 100.0, 126.0, &[hole], 8.0);
    assert_eq!(segs.len(), 2);
}

#[test]
fn segments_two_holes_give_three() {
    // Dos huecos separados (p.ej. dos insertos) en la banda -> 3 tramos libres.
    let a = Rectf { x: 150.0, y: 0.0, w: 60.0, h: 400.0 };
    let b = Rectf { x: 350.0, y: 0.0, w: 60.0, h: 400.0 };
    let segs = line_segments(50.0, 550.0, 100.0, 126.0, &[a, b], 8.0);
    assert_eq!(segs.len(), 3);
}

// --- ANCLAJE 9 posiciones (geometría) ---

#[test]
fn anchor_corners() {
    let p = page();
    let p1 = image_rect(&p, ImageMode::Box, 1, 100.0, 80.0, 0.0, 0.0, true);
    assert_eq!((p1.x, p1.y), (p.printable_left(), p.printable_top()));
    let p9 = image_rect(&p, ImageMode::Box, 9, 100.0, 80.0, 0.0, 0.0, true);
    assert!((p9.right() - p.printable_right()).abs() < 0.5);
    assert!((p9.bottom() - p.printable_bottom()).abs() < 0.5);
}

// --- CAPA 2a: márgenes por lado + espejo recto/verso del cuerpo de texto ---

/// Página con inner≠outer (encuadernado): lomo 80, corte 20. top/bottom caen al
/// margen uniforme (None → 56).
fn mirrored_page() -> PageConfig {
    PageConfig {
        width: 620.0,
        height: 820.0,
        margin: 56.0,
        font_size: 18.0,
        line_height: 26.0,
        margins: Margins { top: None, bottom: None, inner: Some(80.0), outer: Some(20.0) },
    }
}

fn long_text() -> String {
    // Suficiente para cruzar de recto (p1) a verso (p2).
    [BODY; 8].join(" ")
}

#[test]
fn mirror_inner_outer_recto_verso() {
    let p = mirrored_page();
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let text = long_text();
    let ch = ChapterFlow {
        text: text.clone(),
        lang: DocLang::Es,
        first_page_body_top: p.printable_top(),
        capital_hole: None,
        scaps: None,
        runs: vec![],
    };
    // number_start = 1 → hoja 1 = nº 1 (impar = RECTO), hoja 2 = nº 2 (par = VERSO).
    let pages = ts.flow_document(&p, &[], cfg(true), p.printable_top(), p.printable_bottom(), &[ch], &[], &paged_rs::engine::SceneBreakConfig::default(), false, 1);
    assert!(pages.len() >= 2, "se necesitan ≥2 hojas para ver recto y verso");

    // El cuerpo no tiene sangría: la 1ª palabra arranca EXACTO en el margen izq.
    let x_recto = pages[0].placements.first().unwrap().x; // RECTO → izq = inner (80)
    let x_verso = pages[1].placements.first().unwrap().x; // VERSO → izq = outer (20), espejado

    assert!((x_recto - p.body_left(true)).abs() < 0.5, "recto debe arrancar en inner (80), fue {x_recto}");
    assert!((x_verso - p.body_left(false)).abs() < 0.5, "verso debe arrancar en outer (20), fue {x_verso}");
    // Espejo real: el bloque se corre al lado opuesto según paridad.
    assert!(x_recto > x_verso, "inner debe quedar a la derecha de outer (espejo): recto={x_recto} verso={x_verso}");
    assert!(((x_recto - x_verso) - (80.0 - 20.0)).abs() < 0.5, "el corrimiento debe ser inner-outer");
}

#[test]
fn continuity_across_mirrored_margins() {
    let p = mirrored_page();
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let text = long_text();
    let ch = ChapterFlow {
        text: text.clone(),
        lang: DocLang::Es,
        first_page_body_top: p.printable_top(),
        capital_hole: None,
        scaps: None,
        runs: vec![],
    };
    let pages = ts.flow_document(&p, &[], cfg(true), p.printable_top(), p.printable_bottom(), &[ch], &[], &paged_rs::engine::SceneBreakConfig::default(), false, 1);
    assert!(pages.len() >= 2, "se necesitan ≥2 hojas (recto→verso) para el test");
    // El ancho de caja cambia entre recto y verso, pero el flujo no pierde texto.
    assert_eq!(reconstruct(&pages), source(&text), "continuidad rota al espejar márgenes entre páginas");
}

#[test]
fn scene_image_emits_band() {
    use paged_rs::engine::{SceneBreakConfig, SceneStyle};
    let mut ts = Typesetter::new(18.0, 26.0);
    let p = page();
    let scene = SceneBreakConfig { style: SceneStyle::Image, glyph: String::new(), space_before: 8.0, space_after: 8.0, rule_width_frac: 0.30, image_h: 40.0, image_src: String::new() };
    let text = format!("{BODY}\n\n***\n\n{BODY}");
    let pages = ts.flow_document(&p, &[], cfg(true), p.printable_top(), p.printable_bottom(), &[chapter(&text)], &[], &scene, false, 1);
    // El separador con imagen deja una banda (rect) para que el render dibuje la viñeta.
    let bands: usize = pages.iter().map(|pg| pg.scene_images.len()).sum();
    assert_eq!(bands, 1, "un '***' con style=image debe emitir una banda de viñeta");
    // El '***' NO queda como texto: el cuerpo reconstruido es el de los dos párrafos, sin separador.
    assert_eq!(reconstruct(&pages), source(&format!("{BODY}\n\n{BODY}")), "el '***' no se maqueta como texto");
}
