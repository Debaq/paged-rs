//! Composición de la escena y salida PNG (una imagen por hoja).
//!
//! Dibujamos todo a mano en un `Canvas` RGBA opaco (engine.rs) y solo usamos
//! tiny-skia para encodear a PNG. Como el lienzo es siempre opaco, los bytes
//! straight coinciden con los premultiplicados que espera `Pixmap::from_vec`.
//!
//! Capas: cuerpo (engine, dentro de [body_top, body_bottom]) + imagen + marco +
//! caption + FOLIOS (en las bandas header/footer reservadas). El motor no sabe de
//! folios: solo recibe la banda de cuerpo encogida. Todo overlay es puro render.

use tiny_skia::{IntSize, Pixmap};

use crate::engine::{Canvas, ChapterFlow, FlowConfig, HoleSource, InsertGeom, PageLayout, Placement, Typesetter};
use crate::layout::place_image;
use crate::folio::{self, Chapter, FolioConfig, FolioLine, HAlign, PageMeta};
use crate::hyphen::DocLang;
use crate::layout::{line_segments, FrameSpec, FrameStyle, ImagePlacement, ImageSpec, PageConfig, Rectf};
use crate::opening::{self, Align, CapAlign, ElemKind, ElemStyle, OpeningConfig, ScapsScope};
use crate::silhouette::{BlockMode, SilMode, Silhouette};

/// Píxeles de una imagen a DIBUJAR (independiente de si tiene silueta o no).
///
/// CONTRATO: `rgba` DEBE ser **RGBA premultiplicado, 4 canales** (`len == w*h*4`),
/// con alfa EXPLÍCITO. Para imágenes opacas (p.ej. PNG RGB sin canal alfa), el
/// llamador debe expandir a RGBA con alfa=255 ANTES de pasar el buffer; el motor
/// no infiere alfa. Si llega un buffer más corto, el blit recorta sin panic
/// (defensivo), pero el resultado será incorrecto: el contrato es 4 canales.
#[derive(Clone, Copy)]
pub struct ImageData<'a> {
    pub rgba: &'a [u8],
    pub w: u32,
    pub h: u32,
}

/// Parámetros de SILUETA — afectan SOLO la exclusión del texto (el wrap por
/// contorno). Ya NO llevan píxeles: el alfa se lee de `InsertInput.image`.
pub struct SilParams {
    pub threshold: u8,
    pub swap: f32,
    /// Camino A (polígono, suave) o B (muestreo, escalonado).
    pub mode: SilMode,
    /// Epsilon de Douglas-Peucker (px) — solo Camino A.
    pub epsilon: f32,
    /// false = casco macizo (default); true = multi-tramo (Camino B).
    pub infiltrate: bool,
    /// Lado bloqueado (bahía rellena hasta el margen): auto/izq/der/ninguno.
    pub block: BlockMode,
}

/// Datos de apertura ya resueltos para UNA hoja (la primera de un capítulo).
struct OpeningPage<'a> {
    cfg: &'a OpeningConfig,
    title: &'a str,
    number: usize,
    capital_letter: Option<&'a str>,
    capital_hole: Option<Rectf>,
}

const LABEL_INK: (u8, u8, u8) = (25, 25, 30);
const C_CAPITAL: [u8; 4] = [200, 120, 70, 200]; // hueco de capital en debug (ámbar/teja)

/// Una hoja renderizada: bytes PNG + metadata para el índice de capítulos.
pub struct PageImage {
    pub png: Vec<u8>,
    pub placed: usize,
    pub chapter_index: usize,
    pub is_chapter_start: bool,
    pub is_blank: bool,
    pub has_image: bool,
}

/// Opciones de render no-geométricas (nivel documento).
pub struct RenderOpts {
    pub justify: bool,
    pub hyphenate: bool,
    pub widows: bool,
    pub debug: bool,
}

/// Un inserto a colocar: página destino, geometría/estilo, caption, sus PÍXELES
/// (opcional) y su SILUETA (opcional). Píxeles y silueta son ortogonales:
///   image:Some + sil:None → dibuja imagen + exclusión RECTANGULAR.
///   image:Some + sil:Some → dibuja imagen + exclusión por SILUETA (del alfa).
///   image:None + sil:None → caja vacía (fill+marco placeholder).
pub struct InsertInput<'a> {
    pub page: usize,
    pub spec: ImageSpec,
    pub caption: String,
    /// Flujo del hueco: false = interrumpido (default), true = columnas. POR INSERTO.
    pub columns: bool,
    /// Píxeles a dibujar. None = sin imagen (placeholder).
    pub image: Option<ImageData<'a>>,
    /// Silueta para el wrap. Lee el alfa de `image`; si `image` es None se ignora.
    pub sil: Option<SilParams>,
}

/// Override por hoja física (nivel página).
pub struct PageOverride {
    pub page: usize,
    pub no_folio: bool,
}

/// Inserto resuelto: geometría + silueta + caption ya compuesto.
struct Resolved<'a> {
    page: usize,
    placement: ImagePlacement,
    columns: bool,
    image: Option<ImageData<'a>>,
    object_fit: crate::layout::ObjectFit,
    silhouette: Option<Silhouette>,
    caption_pls: Vec<Placement>,
}

// Paleta del overlay: celeste/translúcido.
const C_PRINT: [u8; 4] = [70, 150, 220, 210];
const C_SIL_SPAN: [u8; 4] = [90, 170, 235, 95]; // tramos opacos detectados (silueta)
const C_POLY: [u8; 4] = [230, 70, 140, 235]; // polígono del contorno (Camino A)
const C_VISUAL: [u8; 4] = [90, 170, 235, 80];
const C_FRAME_RECT: [u8; 4] = [60, 195, 200, 200];
const C_EXCL: [u8; 4] = [70, 150, 220, 220];
const C_SEG: [u8; 4] = [90, 175, 240, 55];
const C_ZONE_FILL: [u8; 4] = [90, 170, 235, 22];
const C_ZONE_EDGE: [u8; 4] = [90, 170, 235, 150];
const C_CAP: [u8; 4] = [120, 90, 200, 150];
const C_FOLIO_EDGE: [u8; 4] = [200, 150, 60, 170]; // bandas de folio (ámbar, distinto)
const C_BASE: [u8; 4] = [70, 150, 220, 170];
const C_ARROW: [u8; 4] = [40, 120, 205, 235];
const C_GAP_FILL: [u8; 4] = [210, 90, 150, 26]; // ragged bottom (magenta tenue)
const C_GAP_EDGE: [u8; 4] = [210, 90, 150, 150];

const FOLIO_INK: (u8, u8, u8) = (30, 30, 36);

fn out(r: &Rectf, v: f32) -> Rectf {
    Rectf { x: r.x - v, y: r.y - v, w: r.w + 2.0 * v, h: r.h + 2.0 * v }
}

// ---- Marcos ----
//
// Genéricos sobre `RectSink` para reusar EXACTAMENTE la misma geometría de marco en
// los dos backends: el `Canvas` raster (PNG) y un `Vec<RectFill>` (PDF/krilla).

/// Sumidero de rectángulos opacos. Lo implementan el `Canvas` (raster) y `Vec<RectFill>`.
trait RectSink {
    fn fill(&mut self, x: f32, y: f32, w: f32, h: f32, c: [u8; 3]);
}

impl RectSink for Canvas {
    fn fill(&mut self, x: f32, y: f32, w: f32, h: f32, c: [u8; 3]) {
        self.fill_rect(x, y, w, h, c[0], c[1], c[2]);
    }
}

impl RectSink for Vec<crate::pdf::RectFill> {
    fn fill(&mut self, x: f32, y: f32, w: f32, h: f32, c: [u8; 3]) {
        self.push(crate::pdf::RectFill { x, y, w, h, color: [c[0], c[1], c[2], 255] });
    }
}

fn draw_ring<S: RectSink>(sink: &mut S, inner: &Rectf, t: f32, c: [u8; 3]) {
    if t <= 0.0 {
        return;
    }
    let w = inner.w + 2.0 * t;
    sink.fill(inner.x - t, inner.y - t, w, t, c);
    sink.fill(inner.x - t, inner.bottom(), w, t, c);
    sink.fill(inner.x - t, inner.y, t, inner.h, c);
    sink.fill(inner.right(), inner.y, t, inner.h, c);
}

fn draw_mitre<S: RectSink>(sink: &mut S, inner: &Rectf, t: f32, c: [u8; 3]) {
    let o = out(inner, t);
    let ti = t.round().max(1.0) as i32;
    for d in 0..ti {
        let d = d as f32;
        sink.fill(o.x + d, o.y + d, o.w - 2.0 * d, 1.0, c);
        sink.fill(o.x + d, o.bottom() - 1.0 - d, o.w - 2.0 * d, 1.0, c);
        sink.fill(o.x + d, o.y + d, 1.0, o.h - 2.0 * d, c);
        sink.fill(o.right() - 1.0 - d, o.y + d, 1.0, o.h - 2.0 * d, c);
    }
}

fn draw_brackets<S: RectSink>(sink: &mut S, inner: &Rectf, t: f32, len: f32, c: [u8; 3]) {
    let o = out(inner, t);
    let len = len.max(t);
    let corners = [
        (o.x, o.y, 1.0_f32, 1.0_f32),
        (o.right() - len, o.y, -1.0, 1.0),
        (o.x, o.bottom() - t, 1.0, -1.0),
        (o.right() - len, o.bottom() - t, -1.0, -1.0),
    ];
    for (hx, hy, sx, sy) in corners {
        sink.fill(hx, hy, len, t, c);
        let vx = if sx > 0.0 { o.x } else { o.right() - t };
        let vy = if sy > 0.0 { o.y } else { o.bottom() - len };
        sink.fill(vx, vy, t, len, c);
    }
}

fn draw_frame<S: RectSink>(sink: &mut S, f: &Rectf, fr: &FrameSpec) {
    let c = fr.color;
    match fr.style {
        FrameStyle::None => {}
        FrameStyle::Single => draw_ring(sink, f, fr.thin, c),
        FrameStyle::DoubleRule => {
            draw_ring(sink, f, fr.thin, c);
            draw_ring(sink, &out(f, fr.thin + fr.sep), fr.thin, c);
        }
        FrameStyle::Scotch => {
            if fr.thick_outside {
                draw_ring(sink, f, fr.thin, c);
                draw_ring(sink, &out(f, fr.thin + fr.sep), fr.thick, c);
            } else {
                draw_ring(sink, f, fr.thick, c);
                draw_ring(sink, &out(f, fr.thick + fr.sep), fr.thin, c);
            }
        }
        FrameStyle::Triple => {
            draw_ring(sink, f, fr.thin, c);
            draw_ring(sink, &out(f, fr.thin + fr.sep), fr.thick, c);
            draw_ring(sink, &out(f, fr.thin + fr.sep + fr.thick + fr.sep), fr.thin, c);
        }
        FrameStyle::Mitre => draw_mitre(sink, f, fr.thin, c),
        FrameStyle::Brackets => draw_brackets(sink, f, fr.thin, fr.bracket_len, c),
    }
}

// ---- Folios ----

/// Coloca las líneas de folio (calcula x según alineación y centra en la banda).
fn layout_folio(ts: &mut Typesetter, lh: f32, lines: &[FolioLine]) -> Vec<Placement> {
    let mut out = Vec::new();
    for fl in lines {
        let w = ts.measure_text(&fl.text);
        let x = match fl.align {
            HAlign::Left => fl.band.x,
            HAlign::Right => fl.band.x + fl.band.w - w,
            HAlign::Center => fl.band.x + (fl.band.w - w) / 2.0,
        };
        let y = fl.band.y + ((fl.band.h - lh) / 2.0).max(0.0);
        out.extend(ts.layout_line_at(&fl.text, x, y));
    }
    out
}

// ---- Overlay de debug ----

fn draw_debug_overlay(
    canvas: &mut Canvas,
    page: &PageConfig,
    folio: &FolioConfig,
    page_inserts: &[&Resolved],
    capital_hole: Option<Rectf>,
    body_top_pg: f32,
    recto: bool,
) {
    let pr = page.printable_rect();
    // Huecos de la banda = rects de insertos no-silueta + capital + siluetas.
    let mut rects: Vec<Rectf> = Vec::new();
    let mut sils: Vec<&Silhouette> = Vec::new();
    for ins in page_inserts {
        match ins.silhouette.as_ref() {
            Some(s) => sils.push(s),
            None => rects.push(ins.placement.exclusion),
        }
    }
    if let Some(c) = capital_hole {
        rects.push(c);
    }
    let holes = HoleSource { rects, silhouettes: sils };

    // Segmentos por banda + tramos opacos (silueta) que trazan el contorno.
    let (left, right) = (pr.x, pr.x + pr.w);
    let (lh, min_seg) = (page.line_height, page.font_size);
    let bb = folio.body_bottom(page);
    let mut bh: Vec<Rectf> = Vec::new();
    let mut y = body_top_pg;
    let any_sil = !holes.silhouettes.is_empty();
    while y + lh <= bb + 0.5 {
        holes.band(y, y + lh, &mut bh);
        if any_sil {
            for hr in &bh {
                canvas.fill_rect_blend(hr.x, hr.y, hr.w, hr.h, C_SIL_SPAN);
            }
        }
        for seg in line_segments(left, right, y, y + lh, &bh, min_seg) {
            canvas.stroke_rect_blend(seg.start, y, seg.end - seg.start, lh, 1.0, C_SEG);
        }
        y += lh;
    }

    // Polígono (Camino A) de cada silueta.
    for ins in page_inserts {
        if let Some(s) = ins.silhouette.as_ref() {
            let poly = s.outline();
            for seg in poly.windows(2) {
                canvas.line_blend(seg[0].0, seg[0].1, seg[1].0, seg[1].1, C_POLY);
            }
            if poly.len() > 2 {
                let (a, b) = (poly[poly.len() - 1], poly[0]);
                canvas.line_blend(a.0, a.1, b.0, b.1, C_POLY);
            }
        }
    }

    // Bandas de folio.
    if folio.enabled {
        for band in [folio.header_band(page, recto), folio.footer_band(page, recto)] {
            if band.h > 0.0 {
                canvas.fill_rect_blend(band.x, band.y, band.w, band.h, C_ZONE_FILL);
                canvas.dashed_rect_blend(band.x, band.y, band.w, band.h, C_FOLIO_EDGE);
            }
        }
    } else {
        for z in [page.header_zone(), page.footer_zone()] {
            canvas.fill_rect_blend(z.x, z.y, z.w, z.h, C_ZONE_FILL);
            canvas.dashed_rect_blend(z.x, z.y, z.w, z.h, C_ZONE_EDGE);
        }
    }
    canvas.stroke_rect_blend(pr.x, pr.y, pr.w, pr.h, 1.5, C_PRINT);

    // Cada inserto: visual + exclusión/marco + caption + vector de padding.
    for ins in page_inserts {
        let p = &ins.placement;
        let v = p.visual;
        if ins.silhouette.is_some() {
            canvas.stroke_rect_blend(v.x, v.y, v.w, v.h, 1.0, C_FRAME_RECT);
            continue;
        }
        canvas.fill_rect_blend(v.x, v.y, v.w, v.h, C_VISUAL);
        if p.frame.style != FrameStyle::None {
            canvas.stroke_rect_blend(p.frame_rect.x, p.frame_rect.y, p.frame_rect.w, p.frame_rect.h, 1.0, C_FRAME_RECT);
        }
        canvas.dashed_rect_blend(p.exclusion.x, p.exclusion.y, p.exclusion.w, p.exclusion.h, C_EXCL);
        if let Some(c) = p.caption {
            canvas.fill_rect_blend(c.x, c.y, c.w, c.h, C_ZONE_FILL);
            canvas.dashed_rect_blend(c.x, c.y, c.w, c.h, C_CAP);
        }
        let (dx, dy) = (v.x - p.base.x, v.y - p.base.y);
        if dx.hypot(dy) > 1.5 {
            canvas.dashed_rect_blend(p.base.x, p.base.y, p.base.w, p.base.h, C_BASE);
            canvas.arrow_blend(p.base.x + p.base.w / 2.0, p.base.y + p.base.h / 2.0, v.x + v.w / 2.0, v.y + v.h / 2.0, C_ARROW);
        }
    }

    if let Some(c) = capital_hole {
        canvas.fill_rect_blend(c.x, c.y, c.w, c.h, [200, 120, 70, 60]);
        canvas.dashed_rect_blend(c.x, c.y, c.w, c.h, C_CAPITAL);
    }
}

/// Dibuja el rótulo de apertura (pila de elementos componibles) desde `rotulo_top`.
fn draw_rotulo(canvas: &mut Canvas, ts: &mut Typesetter, page: &PageConfig, rotulo_top: f32, op: &OpeningPage) {
    let pr = page.printable_rect();
    let mut y = rotulo_top;
    for elem in &op.cfg.elements {
        y += elem.space_before;
        let line_h = opening::elem_line_height(elem.font_size);
        let text = opening::element_text(elem, op.number, op.title);
        if elem.kind == ElemKind::Rule && text.trim().is_empty() {
            // Filete: línea fina centrada (30% del ancho).
            let rw = pr.w * 0.30;
            canvas.fill_rect(pr.x + (pr.w - rw) / 2.0, y + line_h * 0.5, rw, 1.6, LABEL_INK.0, LABEL_INK.1, LABEL_INK.2);
        } else if !text.trim().is_empty() {
            let italic = elem.style == ElemStyle::Italic;
            let upper = elem.style == ElemStyle::SmallCaps;
            let draw_text = if upper { text.to_uppercase() } else { text };
            let wdt = ts.measure_styled(&draw_text, elem.font_size, italic);
            let x = match elem.align {
                Align::Left => pr.x,
                Align::Center => pr.x + (pr.w - wdt) / 2.0,
                Align::Right => pr.x + pr.w - wdt,
            };
            ts.draw_styled(canvas, &draw_text, x, y, elem.font_size, italic, LABEL_INK);
        }
        y += line_h + elem.space_after;
    }
}

#[allow(clippy::too_many_arguments)]
fn render_one(
    ts: &mut Typesetter,
    page: &PageConfig,
    folio: &FolioConfig,
    page_inserts: &[&Resolved],
    opts: &RenderOpts,
    main_pls: &[Placement],
    folio_pls: &[Placement],
    bottom_gap: f32,
    opening_page: Option<&OpeningPage>,
    body_top_pg: f32,
    recto: bool,
) -> Result<Vec<u8>, String> {
    let w = page.width.round() as u32;
    let h = page.height.round() as u32;
    if w == 0 || h == 0 {
        return Err("tamaño de página inválido".into());
    }

    let mut canvas = Canvas::new(w, h, 255, 255, 255);
    let pr = page.printable_rect();
    canvas.stroke_rect(pr.x, pr.y, pr.w, pr.h, 210, 210, 210);

    // Cada inserto de la hoja: si tiene píxeles, los dibuja (con su object-fit),
    // INDEPENDIENTE de si tiene silueta. Sin píxeles → relleno+marco placeholder.
    for ins in page_inserts {
        let v = ins.placement.visual;
        match ins.image {
            Some(img) => {
                canvas.blit_image_fit(&v, img.rgba, img.w, img.h, ins.object_fit);
                draw_frame(&mut canvas, &ins.placement.frame_rect, &ins.placement.frame);
            }
            None => {
                canvas.fill_rect(v.x, v.y, v.w, v.h, 70, 130, 180);
                draw_frame(&mut canvas, &ins.placement.frame_rect, &ins.placement.frame);
            }
        }
    }

    ts.paint(&mut canvas, main_pls);
    for ins in page_inserts {
        if !ins.caption_pls.is_empty() {
            ts.paint(&mut canvas, &ins.caption_pls);
        }
    }
    if !folio_pls.is_empty() {
        ts.paint_color(&mut canvas, folio_pls, FOLIO_INK);
    }

    if let Some(op) = opening_page {
        let rotulo_top = folio.body_top(page) + op.cfg.sink;
        draw_rotulo(&mut canvas, ts, page, rotulo_top, op);
        if let (Some(letter), Some(hole)) = (op.capital_letter, op.capital_hole) {
            let drop = op.cfg.capital.align == CapAlign::Drop;
            ts.draw_capital(&mut canvas, letter, &hole, drop, op.cfg.capital.font_size, page.line_height, LABEL_INK);
        }
    }

    if opts.debug {
        let cap_hole = opening_page.and_then(|op| op.capital_hole);
        draw_debug_overlay(&mut canvas, page, folio, page_inserts, cap_hole, body_top_pg, recto);
        if bottom_gap > 2.0 {
            let bb = folio.body_bottom(page);
            canvas.fill_rect_blend(pr.x, bb - bottom_gap, pr.w, bottom_gap, C_GAP_FILL);
            canvas.dashed_rect_blend(pr.x, bb - bottom_gap, pr.w, bottom_gap, C_GAP_EDGE);
        }
    }

    let size = IntSize::from_wh(w, h).ok_or("dimensiones inválidas para Pixmap")?;
    let pixmap = Pixmap::from_vec(canvas.px, size).ok_or("no se pudo crear Pixmap")?;
    pixmap.encode_png().map_err(|e| format!("encode PNG: {e}"))
}

/// Preparación por capítulo (letra capital extraída + su hueco).
struct ChapterPrep {
    capital_letter: Option<String>,
    capital_hole: Option<Rectf>,
}

/// Documento (capítulos + apertura + folios) con N INSERTOS (varios por hoja, cada uno
/// con su config) y overrides por página.
#[allow(clippy::too_many_arguments)]
/// Offset y extensión de un capítulo en el libro, SIN rasterizar. Lo produce
/// `paginate` (solo layout) para que el llamador (PlumAI) sepa en qué folio
/// arranca cada capítulo y cuántas hojas ocupa → render incremental por capítulo.
pub struct ChapterSpan {
    pub chapter_index: usize,
    /// Folio (número de página) de la PRIMERA hoja del capítulo (incluye blank si lo hay).
    pub start_number: i32,
    /// Hojas del capítulo (incluye el blank de "arranca en recto" si aplica).
    pub page_count: usize,
}

/// `FlowConfig` desde las opciones de render (compartido).
fn flow_cfg(opts: &RenderOpts) -> FlowConfig {
    FlowConfig {
        justify: opts.justify,
        hyphenate: opts.hyphenate,
        left_min: 2,
        right_min: 3,
        max_consec_hyphen: 2,
        widow_orphan_min: if opts.widows { 2 } else { 0 },
    }
}

/// Prep por capítulo: capital + body_top de apertura. Compartido por render_document,
/// render_chapter y paginate. Devuelve (preps, chapflows, body_top, body_bottom).
fn prepare_chapters(
    ts: &mut Typesetter,
    page: &PageConfig,
    chapters: &[Chapter],
    folio: &FolioConfig,
    opening: &OpeningConfig,
) -> (Vec<ChapterPrep>, Vec<ChapterFlow>, f32, f32) {
    let body_top = folio.body_top(page);
    let body_bottom = folio.body_bottom(page);
    let body_left = page.printable_left();
    let rot_h = opening::rotulo_height(opening);

    let mut preps: Vec<ChapterPrep> = Vec::with_capacity(chapters.len());
    let mut chapflows: Vec<ChapterFlow> = Vec::with_capacity(chapters.len());
    for c in chapters {
        let mut flow_text = c.text.clone();
        let mut capital_letter = None;
        let mut capital_hole = None;
        let mut scaps = None;
        let mut first_page_body_top = body_top;
        if opening.enabled {
            first_page_body_top = body_top + opening.sink + rot_h + opening.label_gap;
            if opening.capital.enabled {
                if let Some(ch) = c.text.chars().next() {
                    let cap = ch.to_string();
                    flow_text = c.text[cap.len()..].trim_start().to_string();
                    let cap_w = ts.capital_width(&cap, opening.capital.font_size);
                    let hh = opening.capital.lines.max(1) as f32 * page.line_height;
                    capital_hole = Some(Rectf { x: body_left, y: first_page_body_top, w: cap_w + opening.capital.gutter, h: hh });
                    capital_letter = Some(cap);
                    scaps = match opening.capital.small_caps {
                        ScapsScope::None => None,
                        s => Some(s),
                    };
                }
            }
        }
        preps.push(ChapterPrep { capital_letter, capital_hole });
        chapflows.push(ChapterFlow { text: flow_text, lang: DocLang::from_code(&c.lang), first_page_body_top, capital_hole, scaps, runs: c.runs.clone() });
    }
    (preps, chapflows, body_top, body_bottom)
}

/// Resuelve insertos: rect visual + silueta (caption se compone tras el flujo).
fn resolve_inserts<'a>(page: &PageConfig, inserts: &'a [InsertInput<'a>]) -> Vec<Resolved<'a>> {
    inserts
        .iter()
        .map(|ins| {
            let placement = place_image(page, &ins.spec);
            let silhouette = match (ins.image.as_ref(), ins.sil.as_ref()) {
                (Some(img), Some(s)) => {
                    let alpha: Vec<u8> = img.rgba.chunks_exact(4).map(|p| p[3]).collect();
                    Some(Silhouette::new(&alpha, img.w, img.h, placement.visual, s.threshold, s.swap, s.mode, s.infiltrate, s.block, s.epsilon, page.printable_left(), page.printable_right()))
                }
                _ => None,
            };
            Resolved { page: ins.page.max(1), placement, columns: ins.columns, image: ins.image, object_fit: ins.spec.object_fit, silhouette, caption_pls: Vec::new() }
        })
        .collect()
}

/// Geometría de huecos para el flujo, desde los insertos resueltos.
fn geom_of<'a>(resolved: &'a [Resolved<'a>]) -> Vec<InsertGeom<'a>> {
    resolved
        .iter()
        .map(|r| InsertGeom { page: r.page, exclusion: r.placement.exclusion, silhouette: r.silhouette.as_ref(), columns: r.columns })
        .collect()
}

/// Compone captions full-page tras el flujo (muta `resolved`).
fn layout_captions(ts: &mut Typesetter, page: &PageConfig, inserts: &[InsertInput], resolved: &mut [Resolved]) {
    for (i, ins) in inserts.iter().enumerate() {
        if let Some(band) = resolved[i].placement.caption {
            if !ins.caption.trim().is_empty() {
                resolved[i].caption_pls = ts.layout_band(&band, page.line_height, &ins.caption);
            }
        }
    }
}

/// Rasteriza `pages` (ya maquetadas) → PNGs. La numeración arranca en `number_start`
/// (folio de la 1ª hoja del slice): `meta.number = number_start + idx_local`. El
/// `physical` (1-based local) filtra insertos y overrides; el llamador rebasa los
/// insertos a páginas locales cuando renderiza un capítulo aislado.
#[allow(clippy::too_many_arguments)]
fn rasterize_pages(
    ts: &mut Typesetter,
    page: &PageConfig,
    opts: &RenderOpts,
    chapters: &[Chapter],
    folio: &FolioConfig,
    opening: &OpeningConfig,
    preps: &[ChapterPrep],
    chapflows: &[ChapterFlow],
    resolved: &[Resolved],
    pages: &[PageLayout],
    number_start: i32,
    page_overrides: &[PageOverride],
    body_top: f32,
) -> Result<Vec<PageImage>, String> {
    let no_folio: std::collections::HashSet<usize> =
        page_overrides.iter().filter(|o| o.no_folio).map(|o| o.page).collect();

    let mut out = Vec::with_capacity(pages.len());
    for (idx, pl) in pages.iter().enumerate() {
        let physical = idx + 1;
        let title = chapters.get(pl.chapter_index).map(|c| c.title.as_str()).unwrap_or("");
        let meta = PageMeta {
            number: idx as i32 + number_start,
            chapter_title: title.to_string(),
            is_chapter_start: pl.is_chapter_start,
            is_blank: pl.is_blank,
        };
        let is_opening = opening.enabled && pl.is_chapter_start && !pl.is_blank;
        let mut flines = folio::folio_lines(folio, page, &meta);
        if (is_opening && !opening.show_folio) || no_folio.contains(&physical) {
            flines.clear();
        }
        let folio_pls = layout_folio(ts, page.line_height, &flines);

        let prep = &preps[pl.chapter_index];
        let op = if is_opening {
            Some(OpeningPage {
                cfg: opening,
                title,
                number: pl.chapter_index + 1,
                capital_letter: prep.capital_letter.as_deref(),
                capital_hole: prep.capital_hole,
            })
        } else {
            None
        };
        let body_top_pg = if pl.is_chapter_start && !pl.is_blank {
            chapflows[pl.chapter_index].first_page_body_top
        } else {
            body_top
        };
        let page_inserts: Vec<&Resolved> = if pl.is_blank {
            Vec::new()
        } else {
            resolved.iter().filter(|r| r.page == physical).collect()
        };
        let has_image = !page_inserts.is_empty();

        let recto = folio::number_is_recto(meta.number);
        let png = render_one(ts, page, folio, &page_inserts, opts, &pl.placements, &folio_pls, pl.bottom_gap, op.as_ref(), body_top_pg, recto)?;
        out.push(PageImage {
            png,
            placed: pl.placements.len(),
            chapter_index: pl.chapter_index,
            is_chapter_start: pl.is_chapter_start,
            is_blank: pl.is_blank,
            has_image,
        });
    }
    Ok(out)
}

/// Renderiza el LIBRO ENTERO (compat: headless, tests, casos chicos).
pub fn render_document(
    ts: &mut Typesetter,
    page: &PageConfig,
    opts: &RenderOpts,
    chapters: &[Chapter],
    folio: &FolioConfig,
    opening: &OpeningConfig,
    inserts: &[InsertInput],
    page_overrides: &[PageOverride],
) -> Result<Vec<PageImage>, String> {
    let cfg = flow_cfg(opts);
    let (preps, chapflows, body_top, body_bottom) = prepare_chapters(ts, page, chapters, folio, opening);
    let mut resolved = resolve_inserts(page, inserts);
    let pages = {
        let geom = geom_of(&resolved);
        ts.flow_document(page, &geom, cfg, body_top, body_bottom, &chapflows, folio.chapter_start_recto, folio.number_start)
    };
    layout_captions(ts, page, inserts, &mut resolved);
    rasterize_pages(ts, page, opts, chapters, folio, opening, &preps, &chapflows, &resolved, &pages, folio.number_start, page_overrides, body_top)
}

// ====================== Salida PDF (krilla) ======================
//
// Mismo pipeline de LAYOUT que `render_document`, pero en vez de rasterizar cada hoja
// a PNG se emite UN PDF vectorial. v1 dibuja: fondo blanco + borde imprimible +
// cuerpo + folios. (Insertos/marcos/captions/apertura/debug → próxima iteración.)

use crate::pdf::{PageOps, RectFill, TextRun};

const BODY_INK: [u8; 3] = [20, 20, 20];
const PDF_FOLIO_INK: [u8; 3] = [FOLIO_INK.0, FOLIO_INK.1, FOLIO_INK.2];
const BORDER_INK: [u8; 4] = [210, 210, 210, 255];
/// Ascendente aproximado (fracción del em) para pasar de "tope de línea" (lo que guarda
/// `Placement.y`) a baseline PDF. Ajustado contra el render PNG de AmazonEndure.
const ASCENT_RATIO: f32 = 0.80;

/// Convierte placements (tope de línea) a `TextRun` con baseline resuelto. Respeta
/// versalitas (upper+scale) igual que `Typesetter::paint_color`.
fn runs_from_placements(ts: &mut Typesetter, pls: &[Placement], body_fs: f32, color: [u8; 3], ops: &mut PageOps) {
    let thick = (body_fs / 14.0).max(1.0);
    for p in pls {
        let scaled = (p.scale - 1.0).abs() > 0.001;
        if p.upper || scaled {
            // Versalitas (folios/apertura): regular, sin underline/strike (igual que raster).
            let size = body_fs * p.scale;
            let top = p.y + 0.8 * (body_fs - size); // alinea baseline con el cuerpo
            let text = if p.upper { p.text.to_uppercase() } else { p.text.clone() };
            ops.texts.push(TextRun { text, x: p.x, baseline: top + ASCENT_RATIO * size, size, bold: false, italic: false, color });
        } else {
            ops.texts.push(TextRun {
                text: p.text.clone(), x: p.x, baseline: p.y + ASCENT_RATIO * body_fs,
                size: body_fs, bold: p.style.bold, italic: p.style.italic, color,
            });
            // Subrayado / tachado: en raster eran fill_rect; en PDF, rects vectoriales finos
            // en la MISMA posición. Ancho = avance del run (mismo que mide el motor).
            if p.style.underline || p.style.strike {
                let w = ts.measure_run(&p.text, p.style);
                let c4 = [color[0], color[1], color[2], 255];
                if p.style.underline {
                    ops.over_rects.push(RectFill { x: p.x, y: p.y + body_fs, w, h: thick, color: c4 });
                }
                if p.style.strike {
                    ops.over_rects.push(RectFill { x: p.x, y: p.y + body_fs * 0.62, w, h: thick, color: c4 });
                }
            }
        }
    }
}

/// 4 rects finos (1px) que dibujan el borde del rect imprimible (guía gris).
fn border_rects(pr: &Rectf, out: &mut Vec<RectFill>) {
    out.push(RectFill { x: pr.x, y: pr.y, w: pr.w, h: 1.0, color: BORDER_INK });
    out.push(RectFill { x: pr.x, y: pr.bottom() - 1.0, w: pr.w, h: 1.0, color: BORDER_INK });
    out.push(RectFill { x: pr.x, y: pr.y, w: 1.0, h: pr.h, color: BORDER_INK });
    out.push(RectFill { x: pr.right() - 1.0, y: pr.y, w: 1.0, h: pr.h, color: BORDER_INK });
}

/// object-fit:contain → mayor rect con aspecto-imagen centrado dentro de `dst`.
/// (Réplica de la función homónima privada de engine.rs, para el camino PDF.)
fn fit_inside(dst: &Rectf, iw: u32, ih: u32) -> Rectf {
    let img_ar = iw as f32 / ih as f32;
    let dst_ar = dst.w / dst.h;
    let (w, h) = if img_ar > dst_ar { (dst.w, dst.w / img_ar) } else { (dst.h * img_ar, dst.h) };
    Rectf { x: dst.x + (dst.w - w) / 2.0, y: dst.y + (dst.h - h) / 2.0, w, h }
}

/// RGBA premultiplicado (lo que entrega tiny-skia/Pixmap) → RGBA straight, que es lo
/// que espera `Image::from_rgba8` de krilla. Sin esto, los bordes semitransparentes de
/// las siluetas saldrían oscurecidos.
fn unpremultiply(rgba: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; rgba.len()];
    for (i, px) in rgba.chunks_exact(4).enumerate() {
        let a = px[3];
        let o = i * 4;
        if a == 0 {
            continue;
        }
        let un = |c: u8| ((c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8;
        out[o] = un(px[0]);
        out[o + 1] = un(px[1]);
        out[o + 2] = un(px[2]);
        out[o + 3] = a;
    }
    out
}

/// Color del placeholder cuando un inserto no trae píxeles (igual que el camino PNG).
const PLACEHOLDER_INK: [u8; 4] = [70, 130, 180, 255];

/// Dibuja un inserto (imagen|placeholder + marco) en las capas PDF de la hoja.
fn insert_to_ops(ins: &Resolved, ops: &mut PageOps) {
    let v = ins.placement.visual;
    match &ins.image {
        Some(img) => {
            use crate::layout::ObjectFit;
            let (dst, clip) = match ins.object_fit {
                // Encaja entero respetando aspecto (letterbox).
                ObjectFit::Contain => (fit_inside(&v, img.w, img.h), None),
                // Estira al rect completo (histórico).
                ObjectFit::Fill => (v, None),
                // Llena la caja respetando aspecto: escala para cubrir, centra y recorta (clip).
                ObjectFit::Cover => {
                    let scale = (v.w / img.w as f32).max(v.h / img.h as f32);
                    let (dw, dh) = (img.w as f32 * scale, img.h as f32 * scale);
                    let cover = Rectf { x: v.x + (v.w - dw) / 2.0, y: v.y + (v.h - dh) / 2.0, w: dw, h: dh };
                    (cover, Some((v.x, v.y, v.w, v.h)))
                }
            };
            ops.images.push(crate::pdf::ImageDraw {
                x: dst.x, y: dst.y, w: dst.w, h: dst.h,
                rgba: unpremultiply(img.rgba), iw: img.w, ih: img.h, clip,
            });
        }
        None => {
            ops.under_rects.push(RectFill { x: v.x, y: v.y, w: v.w, h: v.h, color: PLACEHOLDER_INK });
        }
    }
    // Marco encima de la imagen (mismo trazado que el camino PNG, vía RectSink).
    draw_frame(&mut ops.over_rects, &ins.placement.frame_rect, &ins.placement.frame);
}

/// Rótulo de apertura → TextRuns + filete (RectFill). Réplica de `draw_rotulo`.
fn rotulo_to_ops(ts: &mut Typesetter, page: &PageConfig, rotulo_top: f32, op: &OpeningPage, ops: &mut PageOps) {
    let pr = page.printable_rect();
    let ink3 = [LABEL_INK.0, LABEL_INK.1, LABEL_INK.2];
    let mut y = rotulo_top;
    for elem in &op.cfg.elements {
        y += elem.space_before;
        let line_h = opening::elem_line_height(elem.font_size);
        let text = opening::element_text(elem, op.number, op.title);
        if elem.kind == ElemKind::Rule && text.trim().is_empty() {
            // Filete: línea fina centrada (30% del ancho) — vectorial en PDF.
            let rw = pr.w * 0.30;
            ops.over_rects.push(RectFill { x: pr.x + (pr.w - rw) / 2.0, y: y + line_h * 0.5, w: rw, h: 1.6, color: [ink3[0], ink3[1], ink3[2], 255] });
        } else if !text.trim().is_empty() {
            let italic = elem.style == ElemStyle::Italic;
            let upper = elem.style == ElemStyle::SmallCaps;
            let draw_text = if upper { text.to_uppercase() } else { text };
            let wdt = ts.measure_styled(&draw_text, elem.font_size, italic);
            let x = match elem.align {
                Align::Left => pr.x,
                Align::Center => pr.x + (pr.w - wdt) / 2.0,
                Align::Right => pr.x + pr.w - wdt,
            };
            ops.texts.push(TextRun { text: draw_text, x, baseline: y + ASCENT_RATIO * elem.font_size, size: elem.font_size, bold: false, italic, color: ink3 });
        }
        y += line_h + elem.space_after;
    }
}

/// Letra capital → TextRun. Réplica de `Typesetter::draw_capital` (drop/colgante).
/// La baseline se deriva directo: drop = base de la línea N; colgante = tope + cap-height.
fn capital_to_ops(letter: &str, hole: &Rectf, drop: bool, font_size: f32, body_line_height: f32, ops: &mut PageOps) {
    let cap_h = font_size * 0.70;
    let baseline = if drop { hole.bottom() - body_line_height * 0.22 } else { hole.y + cap_h };
    ops.texts.push(TextRun { text: letter.to_string(), x: hole.x, baseline, size: font_size, bold: false, italic: false, color: [LABEL_INK.0, LABEL_INK.1, LABEL_INK.2] });
}

/// Renderiza el LIBRO ENTERO a UN PDF (vectorial). Reemplaza el camino PNG para el
/// caso a escala (>600 hojas): un archivo, no N imágenes en el DOM.
#[allow(clippy::too_many_arguments)]
pub fn render_document_pdf(
    ts: &mut Typesetter,
    page: &PageConfig,
    opts: &RenderOpts,
    chapters: &[Chapter],
    folio: &FolioConfig,
    opening: &OpeningConfig,
    inserts: &[InsertInput],
    page_overrides: &[PageOverride],
) -> Result<Vec<u8>, String> {
    let cfg = flow_cfg(opts);
    let (preps, chapflows, body_top, body_bottom) = prepare_chapters(ts, page, chapters, folio, opening);
    let mut resolved = resolve_inserts(page, inserts);
    let pages = {
        let geom = geom_of(&resolved);
        ts.flow_document(page, &geom, cfg, body_top, body_bottom, &chapflows, folio.chapter_start_recto, folio.number_start)
    };
    layout_captions(ts, page, inserts, &mut resolved);

    pdfize_pages(ts, page, chapters, folio, opening, &preps, &resolved, &pages, folio.number_start, page_overrides)
}

/// Renderiza UN capítulo a su propio PDF, como si arrancara en el folio `start_number`.
/// Puro/stateless (igual que `render_chapter` del camino PNG): paridad/folios/espejo/
/// blank-recto salen de `start_number`. Esta es la base del re-render INCREMENTAL del
/// editor: editar un capítulo re-renderiza solo sus ~N hojas, no el libro entero.
#[allow(clippy::too_many_arguments)]
pub fn render_chapter_pdf(
    ts: &mut Typesetter,
    page: &PageConfig,
    opts: &RenderOpts,
    chapter: &Chapter,
    folio: &FolioConfig,
    opening: &OpeningConfig,
    inserts: &[InsertInput],
    start_number: i32,
) -> Result<Vec<u8>, String> {
    let cfg = flow_cfg(opts);
    let chapters = std::slice::from_ref(chapter);
    let (preps, chapflows, body_top, body_bottom) = prepare_chapters(ts, page, chapters, folio, opening);
    let mut resolved = resolve_inserts(page, inserts);
    let pages = {
        let geom = geom_of(&resolved);
        ts.flow_document(page, &geom, cfg, body_top, body_bottom, &chapflows, folio.chapter_start_recto, start_number)
    };
    layout_captions(ts, page, inserts, &mut resolved);
    pdfize_pages(ts, page, chapters, folio, opening, &preps, &resolved, &pages, start_number, &[])
}

/// Núcleo de dibujo PDF compartido por libro-entero y por-capítulo: convierte páginas
/// ya maquetadas en un PDF (mismo trazado que el raster, vía las capas de `PageOps`).
/// La numeración arranca en `number_start` (folio de la 1ª hoja del slice).
#[allow(clippy::too_many_arguments)]
fn pdfize_pages(
    ts: &mut Typesetter,
    page: &PageConfig,
    chapters: &[Chapter],
    folio: &FolioConfig,
    opening: &OpeningConfig,
    preps: &[ChapterPrep],
    resolved: &[Resolved],
    pages: &[PageLayout],
    number_start: i32,
    page_overrides: &[PageOverride],
) -> Result<Vec<u8>, String> {
    let no_folio: std::collections::HashSet<usize> =
        page_overrides.iter().filter(|o| o.no_folio).map(|o| o.page).collect();

    let pr = page.printable_rect();
    let body_fs = page.font_size;
    let mut page_ops: Vec<PageOps> = Vec::with_capacity(pages.len());

    for (idx, pl) in pages.iter().enumerate() {
        let physical = idx + 1;
        let mut ops = PageOps::default();
        // Fondo blanco (toda la hoja) + borde imprimible.
        ops.under_rects.push(RectFill { x: 0.0, y: 0.0, w: page.width, h: page.height, color: [255, 255, 255, 255] });
        border_rects(&pr, &mut ops.under_rects);

        // Insertos de esta hoja (imagen|placeholder + marco). Las hojas en blanco no llevan.
        let page_inserts: Vec<&Resolved> = if pl.is_blank {
            Vec::new()
        } else {
            resolved.iter().filter(|r| r.page == physical).collect()
        };
        for ins in &page_inserts {
            insert_to_ops(ins, &mut ops);
        }

        // Folios: se omiten en apertura (si !show_folio) y en hojas con override no_folio.
        let title = chapters.get(pl.chapter_index).map(|c| c.title.as_str()).unwrap_or("");
        let is_opening = opening.enabled && pl.is_chapter_start && !pl.is_blank;
        let meta = PageMeta {
            number: idx as i32 + number_start,
            chapter_title: title.to_string(),
            is_chapter_start: pl.is_chapter_start,
            is_blank: pl.is_blank,
        };
        let mut flines = folio::folio_lines(folio, page, &meta);
        if (is_opening && !opening.show_folio) || no_folio.contains(&physical) {
            flines.clear();
        }
        let folio_pls = layout_folio(ts, page.line_height, &flines);

        // Texto: cuerpo + captions + folios.
        runs_from_placements(ts, &pl.placements, body_fs, BODY_INK, &mut ops);
        for ins in &page_inserts {
            runs_from_placements(ts, &ins.caption_pls, body_fs, BODY_INK, &mut ops);
        }
        runs_from_placements(ts, &folio_pls, body_fs, PDF_FOLIO_INK, &mut ops);

        // Apertura de capítulo: rótulo + capital (sobre el cuerpo, como en el camino PNG).
        if is_opening {
            let op = OpeningPage {
                cfg: opening,
                title,
                number: pl.chapter_index + 1,
                capital_letter: preps[pl.chapter_index].capital_letter.as_deref(),
                capital_hole: preps[pl.chapter_index].capital_hole,
            };
            let rotulo_top = folio.body_top(page) + op.cfg.sink;
            rotulo_to_ops(ts, page, rotulo_top, &op, &mut ops);
            if let (Some(letter), Some(hole)) = (op.capital_letter, op.capital_hole) {
                let drop = op.cfg.capital.align == CapAlign::Drop;
                capital_to_ops(letter, &hole, drop, op.cfg.capital.font_size, page.line_height, &mut ops);
            }
        }

        page_ops.push(ops);
    }

    let catalog = ts.catalog().clone();
    crate::pdf::build_pdf(page.width, page.height, page_ops, &catalog)
}

/// Paginación BARATA del libro (solo layout, sin rasterizar) → offset + nº de hojas
/// por capítulo. PlumAI lo usa para calcular el `start_number` de cada capítulo.
pub fn paginate(
    ts: &mut Typesetter,
    page: &PageConfig,
    opts: &RenderOpts,
    chapters: &[Chapter],
    folio: &FolioConfig,
    opening: &OpeningConfig,
    inserts: &[InsertInput],
) -> Vec<ChapterSpan> {
    let cfg = flow_cfg(opts);
    let (_preps, chapflows, body_top, body_bottom) = prepare_chapters(ts, page, chapters, folio, opening);
    let resolved = resolve_inserts(page, inserts);
    let geom = geom_of(&resolved);
    let pages = ts.flow_document(page, &geom, cfg, body_top, body_bottom, &chapflows, folio.chapter_start_recto, folio.number_start);

    // Tally de páginas por chapter_index, en orden de aparición.
    let mut spans: Vec<ChapterSpan> = Vec::new();
    for (idx, pl) in pages.iter().enumerate() {
        let number = idx as i32 + folio.number_start;
        match spans.last_mut() {
            Some(s) if s.chapter_index == pl.chapter_index => s.page_count += 1,
            _ => spans.push(ChapterSpan { chapter_index: pl.chapter_index, start_number: number, page_count: 1 }),
        }
    }
    spans
}

/// Renderiza UN capítulo como si arrancara en el folio `start_number`. Puro y
/// stateless: paridad/folios/espejo de márgenes/blank-recto salen de `start_number`
/// (vía `number_is_recto`). `inserts` deben venir con `page` LOCAL (1-based dentro
/// del capítulo). PlumAI obtiene `start_number` de `paginate` y cachea el resultado.
pub fn render_chapter(
    ts: &mut Typesetter,
    page: &PageConfig,
    opts: &RenderOpts,
    chapter: &Chapter,
    folio: &FolioConfig,
    opening: &OpeningConfig,
    inserts: &[InsertInput],
    start_number: i32,
) -> Result<Vec<PageImage>, String> {
    let cfg = flow_cfg(opts);
    let chapters = std::slice::from_ref(chapter);
    let (preps, chapflows, body_top, body_bottom) = prepare_chapters(ts, page, chapters, folio, opening);
    let mut resolved = resolve_inserts(page, inserts);
    let pages = {
        let geom = geom_of(&resolved);
        // number_start = start_number → la paridad/blank del capítulo usan su offset real.
        ts.flow_document(page, &geom, cfg, body_top, body_bottom, &chapflows, folio.chapter_start_recto, start_number)
    };
    layout_captions(ts, page, inserts, &mut resolved);
    rasterize_pages(ts, page, opts, chapters, folio, opening, &preps, &chapflows, &resolved, &pages, start_number, &[], body_top)
}
