//! CAPA 2c del motor: blit de píxeles DESACOPLADO de la silueta + object-fit.
//! Píxeles (image) y silueta (sil) son ortogonales:
//!   image:Some + sil:None → dibuja imagen + exclusión RECTANGULAR.
//!   image:Some + sil:Some → dibuja imagen + exclusión por SILUETA.
//! Además: object-fit Fill/Contain/Cover, y robustez con imagen opaca (alfa 255).

use paged_rs::engine::{Canvas, Typesetter};
use paged_rs::folio::{BandConfig, Chapter, FieldKind, FolioConfig};
use paged_rs::layout::{
    place_image, CaptionSide, FrameSpec, FrameStyle, Gutter, ImageMode, ImageSpec, ObjectFit,
    PageConfig, Rectf,
};
use paged_rs::opening::{CapAlign, CapitalConfig, OpeningConfig, ScapsScope};
use paged_rs::render::{render_document, ImageData, InsertInput, RenderOpts, SilParams};
use paged_rs::silhouette::{BlockMode, SilMode};
use tiny_skia::Pixmap;

const PLACEHOLDER: (u8, u8, u8) = (70, 130, 180); // el azul de "sin imagen"

/// Imagen RGBA sólida (alfa explícito). a=255 → opaca.
fn solid(w: u32, h: u32, r: u8, g: u8, b: u8, a: u8) -> Vec<u8> {
    let mut v = Vec::with_capacity((w * h * 4) as usize);
    for _ in 0..(w * h) {
        v.extend_from_slice(&[r, g, b, a]);
    }
    v
}

// --- Helpers nivel canvas: leer un píxel ---
fn px_at(c: &Canvas, x: u32, y: u32) -> (u8, u8, u8) {
    let i = ((y * c.w + x) * 4) as usize;
    (c.px[i], c.px[i + 1], c.px[i + 2])
}
fn pm_at(pm: &Pixmap, x: u32, y: u32) -> (u8, u8, u8) {
    let i = ((y * pm.width() + x) * 4) as usize;
    let d = pm.data();
    (d[i], d[i + 1], d[i + 2])
}

// --- Helpers nivel render_document ---
fn page() -> PageConfig {
    PageConfig { width: 400.0, height: 500.0, margin: 40.0, font_size: 16.0, line_height: 22.0, margins: Default::default() }
}
fn folio_off() -> FolioConfig {
    let b = BandConfig { left: FieldKind::None, center: FieldKind::None, right: FieldKind::None, mirror: false };
    FolioConfig {
        enabled: false, header_h: 0.0, footer_h: 0.0, number_start: 1, folio_size: 0.0,
        book_title: String::new(), author: String::new(), fixed_text: String::new(),
        chapter_start_recto: false, hide_header_on_chapter_start: false, hide_footer_on_chapter_start: false,
        header: b, footer: b, uppercase: false, fixed_recto: String::new(), fixed_verso: String::new(), side: Default::default(),
    }
}
fn opening_off() -> OpeningConfig {
    OpeningConfig {
        enabled: false, sink: 0.0, label_gap: 0.0, show_folio: true, elements: vec![],
        capital: CapitalConfig { enabled: false, lines: 3, align: CapAlign::Drop, gutter: 8.0, font_size: 60.0, small_caps: ScapsScope::None },
    }
}
fn box_spec() -> ImageSpec {
    let frame = FrameSpec { style: FrameStyle::None, offset: 0.0, thin: 1.5, thick: 4.0, sep: 3.0, thick_outside: true, bracket_len: 40.0, color: [0, 0, 0] };
    // pos 1 = arriba-izquierda; caja 120×120 px.
    ImageSpec { mode: ImageMode::Box, position: 1, w: 120.0, h: 120.0, pad_x: 0.0, pad_y: 0.0, gutter: Gutter::uniform(10.0), frame, caption_side: CaptionSide::None, object_fit: ObjectFit::Fill, stack_dir: Default::default(), stack_gap: 16.0 }
}
const BODY: &str = "El motor dibuja los pixeles reales de la imagen sin depender de la silueta. \
Este parrafo rodea la caja y baja por la pagina para que haya suficiente texto que fluya alrededor \
del inserto rectangular colocado arriba a la izquierda de la mancha tipografica de la hoja.";

/// Renderiza UNA hoja con un solo inserto y devuelve (pixmap, rect visual).
fn render_one_insert(image: Option<ImageData>, sil: Option<SilParams>) -> (Pixmap, Rectf) {
    let page = page();
    let spec = box_spec();
    let visual = place_image(&page, &spec, true).visual;
    let mut ts = Typesetter::new(page.font_size, page.line_height);
    let chapters = vec![Chapter { title: "T".into(), text: BODY.into(), lang: "es".into(), runs: vec![], section_title: String::new(), group_label: String::new(), show_in_toc: true, allow_capital: true, opening_number: None, opening_unnumbered: false }];
    let opts = RenderOpts { justify: true, hyphenate: true, widows: true, debug: false, paragraph_indent: 0.0, para_spacing_em: 0.4, smart_quotes: false, scene_break: Default::default(), print: Default::default(), scene_image: None, folio_ornaments: vec![], hanging_punct: false, baseline_grid: false, auto_gutter: None };
    let inserts = vec![InsertInput { page: 1, spec, caption: String::new(), columns: false, image, sil }];
    let pages = render_document(&mut ts, &page, &opts, &chapters, &folio_off(), &opening_off(), &[], &inserts, &[], &[]).unwrap();
    let pm = Pixmap::decode_png(&pages[0].png).unwrap();
    (pm, visual)
}

// =========================================================================

#[test]
fn box_image_real_pixels_rect_wrap() {
    // image:Some + sil:None → dibuja la imagen real (NO el placeholder azul).
    let img = solid(60, 60, 220, 30, 30, 255); // rojo opaco
    let (pm, v) = render_one_insert(Some(ImageData { rgba: &img, w: 60, h: 60 }), None);
    // Píxel en el centro de la caja visual.
    let (cx, cy) = ((v.x + v.w / 2.0) as u32, (v.y + v.h / 2.0) as u32);
    let (r, g, b) = pm_at(&pm, cx, cy);
    assert!(r > 180 && g < 80 && b < 80, "esperaba rojo de la imagen, fue ({r},{g},{b})");
    assert_ne!((r, g, b), PLACEHOLDER, "no debe ser el placeholder azul");
}

#[test]
fn silhouette_still_draws_pixels() {
    // image:Some + sil:Some → la imagen IGUAL se dibuja (antes solo el path sil pintaba).
    let img = solid(60, 60, 30, 200, 30, 255); // verde opaco (alfa pleno → silueta = rect)
    let sil = SilParams { threshold: 128, swap: 0.0, mode: SilMode::A, epsilon: 2.0, infiltrate: false, block: BlockMode::Auto };
    let (pm, v) = render_one_insert(Some(ImageData { rgba: &img, w: 60, h: 60 }), Some(sil));
    let (cx, cy) = ((v.x + v.w / 2.0) as u32, (v.y + v.h / 2.0) as u32);
    let (r, g, b) = pm_at(&pm, cx, cy);
    assert!(g > 150 && r < 100 && b < 100, "con silueta la imagen debe dibujarse igual, fue ({r},{g},{b})");
}

#[test]
fn image_without_alpha_opaque() {
    // Buffer con alfa 255 → píxel idéntico al color fuente (opaco, sin mezcla con blanco).
    let mut c = Canvas::new(20, 20, 255, 255, 255); // fondo blanco
    let img = solid(4, 4, 200, 50, 50, 255);
    c.blit_image_fit(&Rectf { x: 0.0, y: 0.0, w: 20.0, h: 20.0 }, &img, 4, 4, ObjectFit::Fill);
    assert_eq!(px_at(&c, 10, 10), (200, 50, 50), "alfa 255 debe quedar opaco exacto");
}

#[test]
fn object_fit_contain_letterboxes() {
    // Imagen cuadrada (1:1) en caja 2:1 con CONTAIN → centrada, con letterbox a los lados.
    let mut c = Canvas::new(40, 20, 255, 255, 255);
    let img = solid(4, 4, 0, 0, 0, 255); // negro
    c.blit_image_fit(&Rectf { x: 0.0, y: 0.0, w: 40.0, h: 20.0 }, &img, 4, 4, ObjectFit::Contain);
    // Cuadrado en 40×20 ocupa 20×20 centrado (x 10..30). Borde izq (x=2) = fondo; centro = negro.
    assert_eq!(px_at(&c, 2, 10), (255, 255, 255), "letterbox izquierdo debe ser fondo");
    assert_eq!(px_at(&c, 20, 10), (0, 0, 0), "centro debe ser la imagen");
}

#[test]
fn object_fit_cover_fills() {
    // Misma imagen cuadrada en caja 2:1 con COVER → llena toda la caja (recorta), sin letterbox.
    let mut c = Canvas::new(40, 20, 255, 255, 255);
    let img = solid(4, 4, 0, 0, 0, 255);
    c.blit_image_fit(&Rectf { x: 0.0, y: 0.0, w: 40.0, h: 20.0 }, &img, 4, 4, ObjectFit::Cover);
    // Sin letterbox: las esquinas también deben ser negras.
    assert_eq!(px_at(&c, 1, 1), (0, 0, 0), "cover no debe dejar fondo en la esquina");
    assert_eq!(px_at(&c, 38, 18), (0, 0, 0), "cover debe llenar toda la caja");
}
