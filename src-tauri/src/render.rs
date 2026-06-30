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

use crate::engine::{Canvas, ChapterFlow, FlowConfig, HoleSource, InsertGeom, PageLayout, Placement, SceneBreakConfig, Typesetter};
use crate::layout::{is_stackable, place_image, place_stack};
use std::collections::HashMap;
use crate::folio::{self, Chapter, FolioConfig, FolioLine, HAlign, PageMeta};
use crate::hyphen::DocLang;
use crate::layout::{line_segments, FrameSpec, FrameStyle, ImagePlacement, ImageSpec, PageConfig, Rectf};
use crate::opening::{self, Align, CapAlign, ElemKind, ElemStyle, LabelElement, OpeningConfig, ScapsScope};
use crate::running::RunningInsert;
use crate::silhouette::{BlockMode, SilMode, Silhouette};
use crate::special::{self, SpecialPage, TocLeader};

/// Re-export: los metadatos del PDF viven en `pdf` pero se configuran a nivel documento
/// junto al resto de `render` (el frontend manda `meta` en el mismo `RenderReq`).
pub use crate::pdf::DocMeta;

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
    /// Matter (prólogo/epílogo/otros libros): el rótulo muestra solo el título, sin
    /// número ni "Capítulo N". Ver `Chapter.opening_unnumbered`.
    unnumbered: bool,
    lang: DocLang,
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
    /// Sangría de primera línea de párrafo (px). 0 = sin sangría.
    pub paragraph_indent: f32,
    /// Espacio entre párrafos, en EM del cuerpo (× font_size). Default editorial ~0.4.
    pub para_spacing_em: f32,
    /// Comillas tipográficas (“ ” ‘ ’).
    pub smart_quotes: bool,
    /// Separador de escena (detección de ***/--- → ornamento/espacio). Default: None.
    pub scene_break: SceneBreakConfig,
    /// Apariencia de impresión: color de papel + marcas de imprenta. Default: papel
    /// blanco, sin marcas.
    pub print: PrintConfig,
    /// Viñeta del separador de escena (`SceneStyle::Image`): píxeles RGBA de la imagen a
    /// dibujar centrada en cada corte. `None` = sin viñeta (la banda queda en blanco).
    pub scene_image: Option<SceneImage>,
    /// Folio decorado: viñetas (una por arco) que se dibujan centradas DETRÁS del número
    /// de página, con el número encima (en su hueco). Se elige por `Chapter.group_label`.
    /// Vacío = folio normal sin decorado.
    pub folio_ornaments: Vec<FolioOrnament>,
    /// Puntuación colgante / márgenes ópticos (la puntuación sobresale del bloque para que
    /// el borde se vea recto). Default false.
    pub hanging_punct: bool,
    /// Rejilla de base: engancha las baselines a una grilla de paso `line_height` para que
    /// las líneas coincidan entre páginas enfrentadas. Default false.
    pub baseline_grid: bool,
    /// Medianil (margen interior) AUTOMÁTICO según el recuento de páginas (tabla KDP tapa
    /// blanda). Opt-in: `None` deja el medianil manual de `PageConfig.margins.inner`.
    /// Cuando es `Some`, `paginate`/`render_document_pdf` calculan el recuento, eligen el
    /// medianil del tramo y re-paginan hasta estabilizar (ver `resolve_kdp_gutter`).
    pub auto_gutter: Option<KdpGutter>,
}

/// Medianil (margen interior) automático según el recuento de páginas, siguiendo la tabla
/// de KDP (tapa blanda). El medianil crece a más páginas porque el lomo "se come" más
/// interior. El engine es AGNÓSTICO de unidades: `units_per_inch` convierte las pulgadas
/// de la tabla KDP a las unidades de `PageConfig` (p.ej. un trim de 6" con `width=760` →
/// `760/6 ≈ 126.7`). Solo afecta `margins.inner`; el exterior/sup/inf no dependen del
/// recuento (la tabla los fija como mínimos constantes).
#[derive(Clone, Copy, Debug, serde::Deserialize)]
pub struct KdpGutter {
    pub units_per_inch: f32,
}

/// Medianil KDP en PULGADAS según el nº de páginas (tapa blanda). Constante por tramos:
/// 24–150 → 0,375"; 151–300 → 0,5"; 301–500 → 0,625"; 501–700 → 0,75"; 701–828 → 0,875".
fn kdp_gutter_inches(pages: usize) -> f32 {
    match pages {
        0..=150 => 0.375,
        151..=300 => 0.5,
        301..=500 => 0.625,
        501..=700 => 0.75,
        _ => 0.875,
    }
}

/// Imagen OWNED (RGBA premultiplicado) para decoraciones a nivel documento (p.ej. la
/// viñeta del separador de escena). Owned para no atar un lifetime a `RenderOpts`.
#[derive(Clone, Debug)]
pub struct SceneImage {
    pub rgba: Vec<u8>,
    pub w: u32,
    pub h: u32,
}

/// Decorado del folio para un arco: una viñeta + su tamaño en página, centrada en la
/// posición del número de página. `group_label` la asocia al arco (vacío = arco sin
/// etiqueta / fallback). El número se dibuja encima, centrado en el hueco de la viñeta.
#[derive(Clone, Debug)]
pub struct FolioOrnament {
    pub group_label: String,
    pub image: SceneImage,
    /// Tamaño dibujado en página (pt). La imagen encaja dentro (contain), centrada.
    pub width: f32,
    pub height: f32,
}

/// Elige el decorado de folio para un arco: coincidencia exacta de `group_label`, o el de
/// etiqueta vacía como fallback.
fn ornament_for<'a>(group: &str, orns: &'a [FolioOrnament]) -> Option<&'a FolioOrnament> {
    orns.iter().find(|o| o.group_label == group).or_else(|| orns.iter().find(|o| o.group_label.is_empty()))
}

/// Rect destino del decorado de folio: caja `orn.width×height` centrada sobre el número
/// de página (según su banda y alineación). `ts` mide el ancho del número para el centro.
fn folio_ornament_rect(ts: &mut Typesetter, num: &FolioLine, orn: &FolioOrnament) -> Rectf {
    let w = ts.measure_text(&num.text);
    let cx = match num.align {
        HAlign::Left => num.band.x + w / 2.0,
        HAlign::Center => num.band.x + num.band.w / 2.0,
        HAlign::Right => num.band.right() - w / 2.0,
    };
    let cy = num.band.y + num.band.h / 2.0;
    Rectf { x: cx - orn.width / 2.0, y: cy - orn.height / 2.0, w: orn.width, h: orn.height }
}

/// Decorado de folio (imagen + rect destino) para una hoja, según su arco. `None` si no
/// hay decorado para ese arco o la hoja no muestra número.
fn folio_ornament_for_page<'a>(ts: &mut Typesetter, folio: &FolioConfig, page: &PageConfig, meta: &folio::PageMeta, group: &str, orns: &'a [FolioOrnament]) -> Option<(&'a SceneImage, Rectf)> {
    if orns.is_empty() {
        return None;
    }
    let orn = ornament_for(group, orns)?;
    let num = folio::page_number_line(folio, page, meta)?;
    let (ffs, flh) = folio_metrics(folio, page);
    Some((&orn.image, ts.with_metrics(ffs, flh, |ts| folio_ornament_rect(ts, &num, orn))))
}

/// Crema editorial típica (marfil cálido): descansa la vista en novela. Preset para
/// `PrintConfig.paper_color`; es lo que KDP llama "papel crema" frente a "blanco".
pub const PAPER_CREAM: [u8; 3] = [250, 244, 229];

/// Apariencia de impresión a nivel documento (no geométrica). `#[serde(default)]` a
/// nivel struct ⇒ todo campo ausente cae a `Default` (papel blanco, sin marcas).
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(default)]
pub struct PrintConfig {
    /// Color de fondo del papel (RGB). Default blanco `[255,255,255]`. Crema: `PAPER_CREAM`.
    pub paper_color: [u8; 3],
    /// Marcas de imprenta (sangrado/corte/registro/barras/slug). Solo afectan al PDF.
    pub marks: PrintMarks,
}

impl Default for PrintConfig {
    fn default() -> Self {
        Self { paper_color: [255, 255, 255], marks: PrintMarks::default() }
    }
}

/// Marcas de imprenta profesional (KDP/offset). Viven FUERA del trim, en el margen de
/// medios; por eso solo el PDF las dibuja (el PNG es preview del trim). Al activarlas el
/// PDF crece: `media = trim + 2·(bleed + crop_len)`, el contenido se desplaza y las
/// marcas se dibujan en el borde.
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(default)]
pub struct PrintMarks {
    pub enabled: bool,
    /// Sangrado por lado (pt). El contenido a sangre debe llegar hasta aquí.
    pub bleed: f32,
    /// Largo de las marcas de corte (crop marks), hacia afuera del trim.
    pub crop_len: f32,
    /// Grosor de las líneas (marcas de corte/registro).
    pub line_w: f32,
    /// Marcas de registro (diana) centradas en cada lado.
    pub registration: bool,
    /// Barra de control de color (muestras) en el margen inferior.
    pub color_bars: bool,
    /// Texto del slug (nombre/fecha) fuera del trim. Vacío = sin slug.
    pub slug: String,
}

impl Default for PrintMarks {
    fn default() -> Self {
        Self { enabled: false, bleed: 9.0, crop_len: 18.0, line_w: 0.5, registration: true, color_bars: true, slug: String::new() }
    }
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

/// Una página especial lista para render: su config (`SpecialPage`) + los píxeles de su
/// imagen full-page (opcional). Empareja en el render lo que el frontend manda por
/// separado (config deserializable + buffer decodificado), igual que `InsertInput`.
pub struct SpecialInput<'a> {
    pub page: SpecialPage,
    pub image: Option<ImageData<'a>>,
}

/// Un motivo repetido listo para render: su config (`RunningInsert`) + los píxeles de su
/// imagen. Emparéja en el render lo que el frontend manda por separado (config + buffer).
pub struct RunningInput<'a> {
    pub cfg: RunningInsert,
    pub image: Option<ImageData<'a>>,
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

/// Tamaño/leading efectivos a partir de un `size` opcional (0 = usa el del cuerpo). El
/// leading conserva la razón line_height/font_size del cuerpo.
fn scaled_metrics(size: f32, page: &PageConfig) -> (f32, f32) {
    if size > 0.0 {
        (size, page.line_height * size / page.font_size)
    } else {
        (page.font_size, page.line_height)
    }
}
/// Métricas efectivas de los folios (header/footer/lateral).
fn folio_metrics(folio: &FolioConfig, page: &PageConfig) -> (f32, f32) {
    scaled_metrics(folio.folio_size, page)
}
/// Métricas efectivas de las entradas del índice (ToC). La interlínea se multiplica por
/// `toc_leading_mult` (1.0 = sin cambio); todo el resto del ToC (capacidad por hoja,
/// posición de entradas) deriva de esta `lh`, así que el espaciado queda consistente.
fn toc_metrics(sp: &SpecialPage, page: &PageConfig) -> (f32, f32) {
    let (fs, lh) = scaled_metrics(sp.toc_size, page);
    let mult = if sp.toc_leading_mult > 0.0 { sp.toc_leading_mult } else { 1.0 };
    (fs, lh * mult)
}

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

/// Dibuja una pila de elementos componibles (rótulo de apertura o página especial)
/// desde `top`, alineando dentro de `area` (cuerpo o imprimible). `number`/`title`
/// solo los usan los elementos que los referencian (Roman/Arabic/Labeled/Name).
fn draw_elements(canvas: &mut Canvas, ts: &mut Typesetter, elements: &[LabelElement], top: f32, area: &Rectf, number: usize, title: &str, lang: DocLang, unnumbered: bool) {
    let mut y = top;
    for elem in elements {
        y += elem.space_before;
        let line_h = opening::elem_line_height(elem.font_size);
        let text = opening::element_text(elem, number, title, lang, unnumbered);
        if elem.kind == ElemKind::Rule && text.trim().is_empty() {
            // Filete: línea fina centrada (30% del ancho).
            let rw = area.w * 0.30;
            canvas.fill_rect(area.x + (area.w - rw) / 2.0, y + line_h * 0.5, rw, 1.6, LABEL_INK.0, LABEL_INK.1, LABEL_INK.2);
        } else if !text.trim().is_empty() {
            let italic = elem.style == ElemStyle::Italic;
            let upper = elem.style == ElemStyle::SmallCaps;
            let draw_text = if upper { text.to_uppercase() } else { text };
            let wdt = ts.measure_styled(&draw_text, elem.font_size, italic);
            let x = match elem.align {
                Align::Left => area.x,
                Align::Center => area.x + (area.w - wdt) / 2.0,
                Align::Right => area.x + area.w - wdt,
            };
            ts.draw_styled(canvas, &draw_text, x, y, elem.font_size, italic, LABEL_INK);
        }
        y += line_h + elem.space_after;
    }
}

/// Dibuja el rótulo de apertura desde `rotulo_top` (alinea al imprimible).
fn draw_rotulo(canvas: &mut Canvas, ts: &mut Typesetter, page: &PageConfig, rotulo_top: f32, op: &OpeningPage) {
    draw_elements(canvas, ts, &op.cfg.elements, rotulo_top, &page.printable_rect(), op.number, op.title, op.lang, op.unnumbered);
}

/// Rasteriza una PÁGINA ESPECIAL (front/back matter): pila de elementos anclada
/// (arriba/centro/abajo del cuerpo) + folio opcional (romano/árabe/ninguno).
fn render_special_png(ts: &mut Typesetter, page: &PageConfig, sp: &SpecialPage, img: Option<ImageData>, number: i32, recto: bool, draw_folio: bool, paper: [u8; 3]) -> Result<Vec<u8>, String> {
    let w = page.width.round() as u32;
    let h = page.height.round() as u32;
    if w == 0 || h == 0 {
        return Err("tamaño de página inválido".into());
    }
    let mut canvas = Canvas::new(w, h, paper[0], paper[1], paper[2]);
    if sp.is_blank() {
        return finish_png(canvas, w, h);
    }
    let body = page.body_rect(recto);
    // Imagen full-page DEBAJO de los elementos (a sangre o dentro del cuerpo).
    if let Some(im) = img {
        let target = if sp.image_bleed { Rectf { x: 0.0, y: 0.0, w: page.width, h: page.height } } else { body };
        canvas.blit_image_fit(&target, im.rgba, im.w, im.h, sp.image_fit);
    }
    let stack = special::stack_height(&sp.elements);
    let top = special::block_top(sp.block, &body, stack);
    draw_elements(&mut canvas, ts, &sp.elements, top, &body, 0, "", DocLang::from_code(&sp.lang), false);
    if draw_folio {
        if let Some(txt) = special::folio_text(sp.folio, number) {
            let fw = ts.measure_text(&txt);
            let fx = body.x + (body.w - fw) / 2.0;
            let fy = page.printable_bottom() - page.line_height;
            let pls = ts.layout_line_at(&txt, fx, fy);
            ts.paint_color(&mut canvas, &pls, FOLIO_INK);
        }
    }
    finish_png(canvas, w, h)
}

/// Encodea un `Canvas` opaco a PNG (comparte el cierre raster de `render_one`).
fn finish_png(canvas: Canvas, w: u32, h: u32) -> Result<Vec<u8>, String> {
    let size = IntSize::from_wh(w, h).ok_or("dimensiones inválidas para Pixmap")?;
    let pixmap = Pixmap::from_vec(canvas.px, size).ok_or("no se pudo crear Pixmap")?;
    pixmap.encode_png().map_err(|e| format!("encode PNG: {e}"))
}

#[allow(clippy::too_many_arguments)]
fn render_one(
    ts: &mut Typesetter,
    page: &PageConfig,
    folio: &FolioConfig,
    page_inserts: &[&Resolved],
    opts: &RenderOpts,
    main_pls: &[Placement],
    rules: &[Rectf],
    scene_imgs: &[Rectf],
    folio_ornament: Option<(&SceneImage, Rectf)>,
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

    let paper = opts.print.paper_color;
    let mut canvas = Canvas::new(w, h, paper[0], paper[1], paper[2]);
    let pr = page.body_rect(recto);
    canvas.stroke_rect(pr.x, pr.y, pr.w, pr.h, 210, 210, 210);

    // Cada inserto de la hoja: si tiene píxeles, los dibuja (con su object-fit),
    // INDEPENDIENTE de si tiene silueta. Sin píxeles → relleno+marco placeholder.
    // Recorte al área imprimible: lo que la imagen/caja excede los márgenes queda
    // oculto (vale para todos los modos, incluido bleed). Se restaura tras el loop
    // para no afectar texto/folio.
    canvas.clip = Some(page.printable_rect());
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
    canvas.clip = None;

    ts.paint(&mut canvas, main_pls);
    // Filetes de separador de escena (SceneStyle::Line): reglas finas centradas.
    for r in rules {
        canvas.fill_rect(r.x, r.y, r.w, r.h, BODY_INK[0], BODY_INK[1], BODY_INK[2]);
    }
    // Viñetas de separador (SceneStyle::Image): imagen centrada en su banda (contain).
    if let Some(img) = &opts.scene_image {
        for band in scene_imgs {
            canvas.blit_image_fit(band, &img.rgba, img.w, img.h, crate::layout::ObjectFit::Contain);
        }
    }
    for ins in page_inserts {
        if !ins.caption_pls.is_empty() {
            ts.paint(&mut canvas, &ins.caption_pls);
        }
    }
    // Folio decorado: viñeta detrás del número (antes de pintar el folio → el nº encima).
    if let Some((img, dst)) = folio_ornament {
        canvas.blit_image_fit(&dst, &img.rgba, img.w, img.h, crate::layout::ObjectFit::Contain);
    }
    if !folio_pls.is_empty() {
        let (ffs, flh) = folio_metrics(folio, page);
        ts.with_metrics(ffs, flh, |ts| ts.paint_color(&mut canvas, folio_pls, FOLIO_INK));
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

    finish_png(canvas, w, h)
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
#[derive(Clone, serde::Deserialize)]
pub struct ChapterSpan {
    pub chapter_index: usize,
    /// Folio MOSTRADO (display) de la 1ª hoja del span: romano en front matter,
    /// árabigo en el cuerpo (numeración dual, ver `display_numbers`).
    pub start_number: i32,
    /// Número FÍSICO de la 1ª hoja (1-based + number_start). Desacoplado de
    /// `start_number` para la paridad recto/verso cuando hay numeración dual.
    pub start_physical: i32,
    /// Hojas del span (incluye el blank de "arranca en recto" si aplica).
    pub page_count: usize,
    /// Hojas BLANCAS de cabecera del span (p.ej. la que inserta "arranca en recto"
    /// antes de la apertura). La apertura real del capítulo está en la hoja local
    /// `lead_blanks` (0-based). 0 = la apertura es la 1ª hoja del span.
    pub lead_blanks: usize,
    /// `Some(i)` = este span es la página especial `i` (front/back matter), NO un
    /// capítulo de cuerpo. `None` = capítulo (o blank de capítulo). El llamador
    /// rinde los specials con `render_special_pdf` y los capítulos con `render_chapter_pdf`.
    pub special: Option<usize>,
    /// `first_node` de cada hoja local del span, en orden. Parallelo a `page_count`:
    /// `node_starts[i]` = nodo de flow (párrafo) que arranca la hoja local `i` dentro
    /// del capítulo. PlumAi lo usa para mapear pg-N → flowNodeIdx del cap al que
    /// pertenece y poder insertar `forcePageBreakBefore` en el corte. `[0]` para
    /// specials y blanks de cabecera.
    #[serde(default)]
    pub node_starts: Vec<usize>,
}

// ===================== ÍNDICE (ToC) auto-generado =====================
//
// El motor es agnóstico: una `SpecialPage` de kind `Toc` NO trae texto estático; el
// render la RELLENA con las entradas derivadas de los spans (folio real de cada
// capítulo). Agrupación genérica vía `Chapter.group_label` (capítulos consecutivos con
// la misma etiqueta → un encabezado de grupo). Multipágina: el special se expande a
// tantas hojas como haga falta (`SpecialPage.page_span`), repartidas en `ranges`.
//
// Estabilidad: el folio ÁRABE del cuerpo reinicia (numeración dual), así que es
// independiente del largo del ToC → las entradas se calculan en UNA pasada previa y no
// requieren iterar. (El ToC vive en front matter; listarlo a mitad de cuerpo no está
// soportado.)

/// Una entrada del índice. `level` 0 = encabezado de grupo (sin folio); 1 = capítulo.
pub struct TocEntry {
    pub level: u8,
    pub text: String,
    pub folio: Option<String>,
    /// Capítulo al que apunta (solo `level==1`). Lo usa el PDF para el enlace interno
    /// clicable de la línea del índice. `None` en encabezados de grupo.
    pub chapter: Option<usize>,
}

/// Plan del ToC resuelto: qué `SpecialInput` es, sus entradas y el reparto por hoja.
struct TocPlan {
    idx: usize,
    entries: Vec<TocEntry>,
    /// `[start,end)` de `entries` que se dibujan en cada hoja del special.
    ranges: Vec<(usize, usize)>,
}

impl TocPlan {
    fn page_span(&self) -> usize {
        self.ranges.len().max(1)
    }
}

/// Construye las entradas del índice desde los capítulos y el folio (display) de la
/// PRIMERA hoja de texto de cada capítulo. Solo capítulos de cuerpo; agrega un
/// encabezado cuando cambia `group_label` (no vacío).
fn build_toc(chapters: &[Chapter], folio_of: &HashMap<usize, i32>) -> Vec<TocEntry> {
    let mut out = Vec::new();
    let mut cur_group = String::new();
    for (i, ch) in chapters.iter().enumerate() {
        if !ch.show_in_toc {
            continue; // capítulo excluido del índice (p.ej. matter sin "incluir matter")
        }
        let g = ch.group_label.trim();
        if !g.is_empty() && g != cur_group {
            cur_group = g.to_string();
            out.push(TocEntry { level: 0, text: g.to_string(), folio: None, chapter: None });
        }
        out.push(TocEntry { level: 1, text: ch.title.clone(), folio: folio_of.get(&i).map(|n| n.to_string()), chapter: Some(i) });
    }
    out
}

/// Cuántas entradas (una por línea) caben por hoja del ToC y su reparto. La hoja 0
/// reserva el alto del encabezado (los `elements` del special); las siguientes, todo el
/// cuerpo. Devuelve un rango `[start,end)` por hoja (mínimo 1 hoja).
fn toc_ranges(entries_len: usize, page: &PageConfig, sp: &SpecialPage) -> Vec<(usize, usize)> {
    let body = page.body_rect(true); // alto igual en recto/verso
    let lh = toc_metrics(sp, page).1.max(1.0);
    let header_h = special::stack_height(&sp.elements);
    let gap = lh * 0.5;
    let cap0 = (((body.h - header_h - gap).max(0.0)) / lh).floor().max(1.0) as usize;
    let cap_n = ((body.h / lh).floor()).max(1.0) as usize;

    let mut ranges = Vec::new();
    let mut i = 0usize;
    let take = cap0.min(entries_len.saturating_sub(i));
    ranges.push((i, i + take));
    i += take;
    while i < entries_len {
        let take = cap_n.min(entries_len - i);
        ranges.push((i, i + take));
        i += take;
    }
    ranges
}

/// Resuelve el plan del ToC: pasada previa de paginación (con el ToC en 1 hoja) para
/// conocer el folio de cada capítulo, arma entradas y calcula el reparto/`page_span`.
/// `None` si no hay ninguna `SpecialPage` de kind `Toc`.
fn toc_plan(
    ts: &mut Typesetter,
    page: &PageConfig,
    opts: &RenderOpts,
    chapters: &[Chapter],
    folio: &FolioConfig,
    opening: &OpeningConfig,
    specials: &[SpecialInput],
    inserts: &[InsertInput],
) -> Option<TocPlan> {
    let idx = specials.iter().position(|s| s.page.kind == crate::special::SpecialKind::Toc)?;
    let sp_pages: Vec<SpecialPage> = specials.iter().map(|s| s.page.clone()).collect(); // ToC en page_span=1
    let pages = flow_pages(ts, page, opts, chapters, folio, opening, &sp_pages, inserts);
    // Folio (display) de la PRIMERA hoja de TEXTO de cada capítulo (ni blank ni special).
    let nums = display_numbers(&pages, folio.number_start);
    let mut folio_of: HashMap<usize, i32> = HashMap::new();
    for (i, pl) in pages.iter().enumerate() {
        if pl.special.is_none() && !pl.is_blank {
            folio_of.entry(pl.chapter_index).or_insert(nums[i]);
        }
    }
    let entries = build_toc(chapters, &folio_of);
    let ranges = toc_ranges(entries.len(), page, &specials[idx].page);
    Some(TocPlan { idx, entries, ranges })
}

/// `sp_pages` desde los specials, con el `page_span` del ToC ya fijado según `plan`.
fn sp_pages_with_toc(specials: &[SpecialInput], plan: &Option<TocPlan>) -> Vec<SpecialPage> {
    let mut sp: Vec<SpecialPage> = specials.iter().map(|s| s.page.clone()).collect();
    if let Some(t) = plan {
        sp[t.idx].page_span = t.page_span();
    }
    sp
}

/// `FlowConfig` desde las opciones de render (compartido). El `para_gap` se resuelve en
/// px = `para_spacing_em × font_size` (la tipografía es por documento, la geometría px).
fn flow_cfg(opts: &RenderOpts, page: &PageConfig) -> FlowConfig {
    FlowConfig {
        justify: opts.justify,
        hyphenate: opts.hyphenate,
        left_min: 2,
        right_min: 3,
        max_consec_hyphen: 2,
        widow_orphan_min: if opts.widows { 2 } else { 0 },
        indent: opts.paragraph_indent,
        para_gap: opts.para_spacing_em * page.font_size,
        smart_quotes: opts.smart_quotes,
        hanging_punct: opts.hanging_punct,
        baseline_grid: opts.baseline_grid,
    }
}

/// Quita el PRIMER carácter (la capital ya extraída como letra capital) del contenido de
/// los runs y recorta los espacios iniciales que queden, preservando el estilo de cada run.
/// Es el espejo, para el camino con runs, de `c.text[cap.len()..].trim_start()`: garantiza
/// que la 1ª letra no aparezca dos veces (capital + cuerpo). `cap_len` = bytes de la capital.
fn strip_capital_from_runs(runs: &[crate::engine::StyledRun], cap_len: usize) -> Vec<crate::engine::StyledRun> {
    let mut skip = cap_len; // bytes de la capital aún por saltar (puede cruzar runs)
    let mut trimming = true; // tras la capital, comerse el espacio inicial
    let mut out = Vec::with_capacity(runs.len());
    for r in runs {
        let mut s = r.text.as_str();
        if skip > 0 {
            let take = skip.min(s.len());
            s = &s[take..];
            skip -= take;
        }
        if trimming {
            s = s.trim_start();
            if !s.is_empty() {
                trimming = false;
            }
        }
        out.push(crate::engine::StyledRun { text: s.to_string(), style: r.style });
    }
    out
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
    // PLACEHOLDER de paridad: aquí no se conoce en qué hoja (recto/verso) abrirá cada
    // capítulo, así que `capital_hole.x` se fija al borde recto. Los consumidores que SÍ
    // conocen la paridad de la hoja de apertura reposicionan x = body_left(recto):
    // el motor (engine::flow_document), rasterize_pages y pdfize_pages.
    let body_left = page.body_left(true);
    let rot_h = opening::rotulo_height(opening);

    let mut preps: Vec<ChapterPrep> = Vec::with_capacity(chapters.len());
    let mut chapflows: Vec<ChapterFlow> = Vec::with_capacity(chapters.len());
    for c in chapters {
        let mut flow_text = c.text.clone();
        let mut flow_runs = c.runs.clone();
        let mut capital_letter = None;
        let mut capital_hole = None;
        let mut scaps = None;
        let mut first_page_body_top = body_top;
        if opening.enabled {
            first_page_body_top = body_top + opening.sink + rot_h + opening.label_gap;
            if opening.capital.enabled && c.allow_capital {
                if let Some(ch) = c.text.chars().next() {
                    let cap = ch.to_string();
                    flow_text = c.text[cap.len()..].trim_start().to_string();
                    // Con runs (estilos en línea) el contenido NO sale de `text`: hay que
                    // quitarles la capital también, o la 1ª letra se duplica (capital + run
                    // completo → "[E]El…", muy visible en versalitas). Espejo de `flow_text`.
                    if !flow_runs.is_empty() {
                        flow_runs = strip_capital_from_runs(&c.runs, cap.len());
                    }
                    let cap_w = ts.capital_width(&cap, opening.capital.font_size);
                    // Capital ELEVADA (no drop): el hueco es de 1 sola línea — solo la 1ª
                    // línea del cuerpo reserva el ancho de la mayúscula; las demás NO se
                    // afectan. La letra crece hacia arriba (la dibuja draw_capital), fuera
                    // del flujo. `capital.lines` ya no define el alto del hueco.
                    let hh = page.line_height;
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
        chapflows.push(ChapterFlow { text: flow_text, lang: DocLang::from_code(&c.lang), first_page_body_top, capital_hole, scaps, runs: flow_runs });
    }
    (preps, chapflows, body_top, body_bottom)
}

/// Resuelve insertos: rect visual + silueta (caption se compone tras el flujo).
/// `number_start` = folio de la 1ª hoja del slice; la paridad de cada inserto sale de
/// su página física (`number_is_recto(number_start + page - 1)`), igual que el motor.
/// Así imagen, exclusión y silueta se espejan en verso (no quedan ancladas a recto).
fn resolve_inserts<'a>(page: &PageConfig, inserts: &'a [InsertInput<'a>], number_start: i32) -> Vec<Resolved<'a>> {
    // 1) Geometría por inserto. Los box-like que comparten (page, position) se apilan
    //    como un grupo (place_stack) para que no se solapen; el resto va suelto.
    let recto_of = |p: usize| crate::folio::number_is_recto(number_start + p as i32 - 1);
    let mut placements: Vec<Option<crate::layout::ImagePlacement>> = vec![None; inserts.len()];
    let mut groups: HashMap<(usize, u8), Vec<usize>> = HashMap::new();
    for (i, ins) in inserts.iter().enumerate() {
        if is_stackable(ins.spec.mode) {
            groups.entry((ins.page.max(1), ins.spec.position)).or_default().push(i);
        }
    }
    for ((p, _pos), idxs) in &groups {
        let recto = recto_of(*p);
        if idxs.len() == 1 {
            placements[idxs[0]] = Some(place_image(page, &inserts[idxs[0]].spec, recto));
        } else {
            let specs: Vec<_> = idxs.iter().map(|&i| inserts[i].spec).collect();
            let pls = place_stack(page, &specs, recto);
            for (k, &i) in idxs.iter().enumerate() {
                placements[i] = Some(pls[k]);
            }
        }
    }

    // 2) Construir los Resolved en orden, con la silueta anclada al visual ya resuelto.
    inserts
        .iter()
        .enumerate()
        .map(|(i, ins)| {
            let p = ins.page.max(1);
            let recto = recto_of(p);
            let placement = placements[i].unwrap_or_else(|| place_image(page, &ins.spec, recto));
            let silhouette = match (ins.image.as_ref(), ins.sil.as_ref()) {
                (Some(img), Some(s)) => {
                    let alpha: Vec<u8> = img.rgba.chunks_exact(4).map(|p| p[3]).collect();
                    Some(Silhouette::new(&alpha, img.w, img.h, placement.visual, s.threshold, s.swap, s.mode, s.infiltrate, s.block, s.epsilon, page.body_left(recto), page.body_right(recto)))
                }
                _ => None,
            };
            Resolved { page: p, placement, columns: ins.columns, image: ins.image, object_fit: ins.spec.object_fit, silhouette, caption_pls: Vec::new() }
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
/// Numeración DUAL: front matter en romanos (reinicia), cuerpo + back matter en árabes
/// desde `number_start`. Devuelve, por hoja, el valor del contador que le toca (romano o
/// árabe); el FORMATO lo decide quien dibuja (los folios de capítulo siempre árabe, las
/// especiales según su `FolioMode`). La paridad recto/verso NO sale de aquí (es física):
/// esto es solo el número MOSTRADO. El cuerpo arranca en la 1ª hoja real de capítulo.
fn display_numbers(pages: &[PageLayout], number_start: i32) -> Vec<i32> {
    let mut roman = 1;
    let mut arabic = number_start;
    let mut body = false;
    let mut out = Vec::with_capacity(pages.len());
    for pl in pages {
        if pl.special.is_none() && !pl.is_blank {
            body = true;
        }
        if body {
            out.push(arabic);
            arabic += 1;
        } else {
            out.push(roman);
            roman += 1;
        }
    }
    out
}

/// Sintetiza los motivos repetidos que caen en ESTA hoja como insertos `Resolved`
/// (decoración: sin silueta, sin caption, no participan del flujo). Se dibujan en la
/// misma capa de imágenes que los insertos normales. Vacío en hojas en blanco.
fn running_for_page<'a>(running: &'a [RunningInput<'a>], page: &PageConfig, pl: &PageLayout, physical: usize, recto: bool) -> Vec<Resolved<'a>> {
    if pl.is_blank {
        return Vec::new();
    }
    running
        .iter()
        .filter(|ru| ru.cfg.scope.includes(pl.chapter_index) && !(ru.cfg.skip_chapter_start && pl.is_chapter_start))
        .map(|ru| Resolved {
            page: physical,
            placement: place_image(page, &ru.cfg.spec, recto),
            columns: false,
            image: ru.image,
            object_fit: ru.cfg.spec.object_fit,
            silhouette: None,
            caption_pls: Vec::new(),
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn rasterize_pages(
    ts: &mut Typesetter,
    page: &PageConfig,
    opts: &RenderOpts,
    chapters: &[Chapter],
    folio: &FolioConfig,
    opening: &OpeningConfig,
    specials: &[SpecialInput],
    running: &[RunningInput],
    preps: &[ChapterPrep],
    chapflows: &[ChapterFlow],
    resolved: &[Resolved],
    pages: &[PageLayout],
    number_start: i32,
    page_overrides: &[PageOverride],
    body_top: f32,
    toc: Option<&TocPlan>,
) -> Result<Vec<PageImage>, String> {
    let no_folio: std::collections::HashSet<usize> =
        page_overrides.iter().filter(|o| o.no_folio).map(|o| o.page).collect();
    let nums = display_numbers(pages, number_start);

    let mut out = Vec::with_capacity(pages.len());
    for (idx, pl) in pages.iter().enumerate() {
        let physical = idx + 1;
        // Paridad de ESTA hoja física (no del número mostrado): fuente única.
        let recto = folio::number_is_recto(idx as i32 + number_start);
        // Página especial (front/back matter): se dibuja aparte (sin flujo de cuerpo).
        if let Some(si) = pl.special {
            let si_in = &specials[si];
            let draw_folio = !no_folio.contains(&physical);
            let is_toc = toc.map(|t| t.idx == si).unwrap_or(false);
            let png = if let (true, Some(t)) = (is_toc, toc) {
                render_toc_png(ts, page, &si_in.page, toc_slice(t, pl.special_ofs), pl.special_ofs, nums[idx], recto, draw_folio, opts.print.paper_color)?
            } else {
                render_special_png(ts, page, &si_in.page, si_in.image, nums[idx], recto, draw_folio, opts.print.paper_color)?
            };
            out.push(PageImage { png, placed: 0, chapter_index: pl.chapter_index, is_chapter_start: false, is_blank: false, has_image: si_in.image.is_some() });
            continue;
        }
        let title = chapters.get(pl.chapter_index).map(|c| c.title.as_str()).unwrap_or("");
        let section = chapters.get(pl.chapter_index).map(|c| c.section_title.as_str()).unwrap_or("");
        let meta = PageMeta {
            number: nums[idx],
            recto,
            chapter_title: title.to_string(),
            section_title: section.to_string(),
            is_chapter_start: pl.is_chapter_start,
            is_blank: pl.is_blank,
        };
        let is_opening = opening.enabled && pl.is_chapter_start && !pl.is_blank;
        let mut flines = folio::folio_lines(folio, page, &meta);
        if (is_opening && !opening.show_folio) || no_folio.contains(&physical) {
            flines.clear();
        }
        let (ffs, flh) = folio_metrics(folio, page);
        let folio_pls = ts.with_metrics(ffs, flh, |ts| layout_folio(ts, flh, &flines));

        let prep = &preps[pl.chapter_index];
        let ch = &chapters[pl.chapter_index];
        let op = if is_opening {
            Some(OpeningPage {
                cfg: opening,
                title,
                // Número MOSTRADO: el que mandó el doc por capítulo, o fallback a la posición
                // (compat). Antes era SIEMPRE `chapter_index + 1`, que contaba el matter
                // (prólogo/epílogo/otros libros) y desfasaba la numeración de capítulos.
                number: ch.opening_number.map(|n| n.max(0) as usize).unwrap_or(pl.chapter_index + 1),
                unnumbered: ch.opening_unnumbered,
                lang: chapflows[pl.chapter_index].lang,
                capital_letter: prep.capital_letter.as_deref(),
                // x según paridad de la hoja de apertura (placeholder recto de prepare_chapters).
                capital_hole: prep.capital_hole.map(|mut h| { h.x = page.body_left(recto); h }),
            })
        } else {
            None
        };
        let body_top_pg = if pl.is_chapter_start && !pl.is_blank {
            chapflows[pl.chapter_index].first_page_body_top
        } else {
            body_top
        };
        // Motivos repetidos primero (capa de fondo), luego los insertos de la hoja.
        let running_res = running_for_page(running, page, pl, physical, recto);
        let mut page_inserts: Vec<&Resolved> = running_res.iter().collect();
        if !pl.is_blank {
            page_inserts.extend(resolved.iter().filter(|r| r.page == physical));
        }
        let has_image = !page_inserts.is_empty();

        let group = chapters.get(pl.chapter_index).map(|c| c.group_label.as_str()).unwrap_or("");
        let fo = folio_ornament_for_page(ts, folio, page, &meta, group, &opts.folio_ornaments);
        let png = render_one(ts, page, folio, &page_inserts, opts, &pl.placements, &pl.rules, &pl.scene_images, fo, &folio_pls, pl.bottom_gap, op.as_ref(), body_top_pg, recto)?;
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
    specials: &[SpecialInput],
    inserts: &[InsertInput],
    page_overrides: &[PageOverride],
    running: &[RunningInput],
) -> Result<Vec<PageImage>, String> {
    let cfg = flow_cfg(opts, page);
    let toc = toc_plan(ts, page, opts, chapters, folio, opening, specials, inserts);
    let sp_pages = sp_pages_with_toc(specials, &toc);
    let (preps, chapflows, body_top, body_bottom) = prepare_chapters(ts, page, chapters, folio, opening);
    let mut resolved = resolve_inserts(page, inserts, folio.number_start);
    let pages = {
        let geom = geom_of(&resolved);
        ts.flow_document(page, &geom, cfg, body_top, body_bottom, &chapflows, &sp_pages, &opts.scene_break, folio.chapter_start_recto, folio.number_start, None)
    };
    layout_captions(ts, page, inserts, &mut resolved);
    rasterize_pages(ts, page, opts, chapters, folio, opening, specials, running, &preps, &chapflows, &resolved, &pages, folio.number_start, page_overrides, body_top, toc.as_ref())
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
    // Resaltado: puente entre palabras contiguas con el mismo color (igual que el raster).
    let mut hl_prev: Option<(f32, f32, [u8; 3])> = None;
    for p in pls {
        let scaled = (p.scale - 1.0).abs() > 0.001;
        // Color de tinta del run (override aditivo; None = color del llamador).
        let col = p.style.color.unwrap_or(color);
        // Resaltado (marcador) DEBAJO del texto → under_rects (capa de fondo).
        if let Some(hl) = p.style.highlight {
            let w = if scaled || p.upper {
                ts.measure_run_at(&p.text, body_fs * p.scale, p.style)
            } else {
                ts.measure_run(&p.text, p.style)
            };
            let x0 = match hl_prev {
                Some((px, py, pc)) if pc == hl && (py - p.y).abs() < 0.5 && px < p.x => px,
                _ => p.x - 1.0,
            };
            ops.under_rects.push(RectFill { x: x0, y: p.y, w: (p.x + w + 1.0) - x0, h: body_fs * 1.3, color: [hl[0], hl[1], hl[2], 255] });
            hl_prev = Some((p.x + w + 1.0, p.y, hl));
        } else {
            hl_prev = None;
        }
        if p.upper {
            // Versalitas (folios/apertura): regular, sin underline/strike (igual que raster).
            let size = body_fs * p.scale;
            let top = p.y + 0.8 * (body_fs - size); // alinea baseline con el cuerpo
            ops.texts.push(TextRun { text: p.text.to_uppercase(), x: p.x, baseline: top + ASCENT_RATIO * size, size, bold: false, italic: false, color: col, fallback: false, clip: None });
        } else if scaled {
            // Super/subíndices y subtítulos escalados: face REAL del run (igual que raster).
            let size = body_fs * p.scale;
            let top = p.y + 0.8 * (body_fs - size);
            ops.texts.push(TextRun { text: p.text.clone(), x: p.x, baseline: top + ASCENT_RATIO * size, size, bold: p.style.bold, italic: p.style.italic, color: col, fallback: false, clip: None });
        } else {
            // Glifos que el catálogo no cubre → tramos con la fuente de respaldo (mismo
            // archivo que el PNG). `pdf_coverage_runs` da (tramo, dx, es_fallback); sin
            // respaldo configurado devuelve un único tramo primario (sin cambios).
            let baseline = p.y + ASCENT_RATIO * body_fs;
            for (piece, dx, fb) in ts.pdf_coverage_runs(&p.text, p.style) {
                ops.texts.push(TextRun {
                    text: piece, x: p.x + dx, baseline,
                    size: body_fs, bold: p.style.bold, italic: p.style.italic, color: col, fallback: fb, clip: None,
                });
            }
            // Subrayado / tachado: en raster eran fill_rect; en PDF, rects vectoriales finos
            // en la MISMA posición. Ancho = avance del run (mismo que mide el motor).
            if p.style.underline || p.style.strike {
                let w = ts.measure_run(&p.text, p.style);
                let c4 = [col[0], col[1], col[2], 255];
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

/// 4 rects finos (1px) que dibujan el borde del rect imprimible (guía gris). Solo
/// preview: el PDF de exportar a imprenta no lleva guías.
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
fn insert_to_ops(ins: &Resolved, page: &PageConfig, ops: &mut PageOps) {
    let v = ins.placement.visual;
    // Recorte al área imprimible: la parte de la caja/imagen fuera de los márgenes
    // queda oculta (todos los modos, incl. bleed). Intersecta la caja con el rect
    // imprimible; si no hay solape, no se dibuja.
    let pr = page.printable_rect();
    let clip_box = |r: Rectf| -> Option<(f32, f32, f32, f32)> {
        let x0 = r.x.max(pr.x);
        let y0 = r.y.max(pr.y);
        let x1 = (r.x + r.w).min(pr.x + pr.w);
        let y1 = (r.y + r.h).min(pr.y + pr.h);
        if x1 <= x0 || y1 <= y0 { None } else { Some((x0, y0, x1 - x0, y1 - y0)) }
    };
    match &ins.image {
        Some(img) => {
            use crate::layout::ObjectFit;
            let dst = match ins.object_fit {
                // Encaja entero respetando aspecto (letterbox).
                ObjectFit::Contain => fit_inside(&v, img.w, img.h),
                // Estira al rect completo (histórico).
                ObjectFit::Fill => v,
                // Llena la caja respetando aspecto: escala para cubrir y centra.
                ObjectFit::Cover => {
                    let scale = (v.w / img.w as f32).max(v.h / img.h as f32);
                    let (dw, dh) = (img.w as f32 * scale, img.h as f32 * scale);
                    Rectf { x: v.x + (v.w - dw) / 2.0, y: v.y + (v.h - dh) / 2.0, w: dw, h: dh }
                }
            };
            // El clip recorta el cover sobrante Y lo que excede el imprimible a la vez.
            if let Some(clip) = clip_box(v) {
                ops.images.push(crate::pdf::ImageDraw {
                    x: dst.x, y: dst.y, w: dst.w, h: dst.h,
                    rgba: unpremultiply(img.rgba), iw: img.w, ih: img.h, clip: Some(clip),
                });
            }
        }
        None => {
            if let Some((cx, cy, cw, ch)) = clip_box(v) {
                ops.under_rects.push(RectFill { x: cx, y: cy, w: cw, h: ch, color: PLACEHOLDER_INK });
            }
        }
    }
    // Marco encima de la imagen (mismo trazado que el camino PNG, vía RectSink).
    draw_frame(&mut ops.over_rects, &ins.placement.frame_rect, &ins.placement.frame);
}

/// Pila de elementos componibles → TextRuns + filetes (RectFill). Réplica vectorial
/// de `draw_elements`. Alinea dentro de `area`.
fn elements_to_ops(ts: &mut Typesetter, elements: &[LabelElement], top: f32, area: &Rectf, number: usize, title: &str, lang: DocLang, unnumbered: bool, ops: &mut PageOps) {
    let ink3 = [LABEL_INK.0, LABEL_INK.1, LABEL_INK.2];
    let mut y = top;
    for elem in elements {
        y += elem.space_before;
        let line_h = opening::elem_line_height(elem.font_size);
        let text = opening::element_text(elem, number, title, lang, unnumbered);
        if elem.kind == ElemKind::Rule && text.trim().is_empty() {
            // Filete: línea fina centrada (30% del ancho) — vectorial en PDF.
            let rw = area.w * 0.30;
            ops.over_rects.push(RectFill { x: area.x + (area.w - rw) / 2.0, y: y + line_h * 0.5, w: rw, h: 1.6, color: [ink3[0], ink3[1], ink3[2], 255] });
        } else if !text.trim().is_empty() {
            let italic = elem.style == ElemStyle::Italic;
            let upper = elem.style == ElemStyle::SmallCaps;
            let draw_text = if upper { text.to_uppercase() } else { text };
            let wdt = ts.measure_styled(&draw_text, elem.font_size, italic);
            let x = match elem.align {
                Align::Left => area.x,
                Align::Center => area.x + (area.w - wdt) / 2.0,
                Align::Right => area.x + area.w - wdt,
            };
            ops.texts.push(TextRun { text: draw_text, x, baseline: y + ASCENT_RATIO * elem.font_size, size: elem.font_size, bold: false, italic, color: ink3, fallback: false, clip: None });
        }
        y += line_h + elem.space_after;
    }
}

/// Rótulo de apertura → TextRuns + filete. Réplica de `draw_rotulo`.
fn rotulo_to_ops(ts: &mut Typesetter, page: &PageConfig, rotulo_top: f32, op: &OpeningPage, ops: &mut PageOps) {
    elements_to_ops(ts, &op.cfg.elements, rotulo_top, &page.printable_rect(), op.number, op.title, op.lang, op.unnumbered, ops);
}

/// Página especial → `PageOps` (vectorial). Réplica de `render_special_png`.
fn special_to_ops(ts: &mut Typesetter, page: &PageConfig, sp: &SpecialPage, img: Option<ImageData>, number: i32, recto: bool, draw_folio: bool, paper: [u8; 3]) -> PageOps {
    let mut ops = PageOps::default();
    ops.under_rects.push(RectFill { x: 0.0, y: 0.0, w: page.width, h: page.height, color: [paper[0], paper[1], paper[2], 255] });
    if sp.is_blank() {
        return ops;
    }
    let body = page.body_rect(recto);
    // Imagen full-page (a sangre o dentro del cuerpo), con su object-fit. Misma lógica
    // de encaje/clip que `insert_to_ops`.
    if let Some(im) = img {
        use crate::layout::ObjectFit;
        let target = if sp.image_bleed { Rectf { x: 0.0, y: 0.0, w: page.width, h: page.height } } else { body };
        let (dst, clip) = match sp.image_fit {
            ObjectFit::Contain => (fit_inside(&target, im.w, im.h), None),
            ObjectFit::Fill => (target, None),
            ObjectFit::Cover => {
                let scale = (target.w / im.w as f32).max(target.h / im.h as f32);
                let (dw, dh) = (im.w as f32 * scale, im.h as f32 * scale);
                let cover = Rectf { x: target.x + (target.w - dw) / 2.0, y: target.y + (target.h - dh) / 2.0, w: dw, h: dh };
                (cover, Some((target.x, target.y, target.w, target.h)))
            }
        };
        ops.images.push(crate::pdf::ImageDraw { x: dst.x, y: dst.y, w: dst.w, h: dst.h, rgba: unpremultiply(im.rgba), iw: im.w, ih: im.h, clip });
    }
    let stack = special::stack_height(&sp.elements);
    let top = special::block_top(sp.block, &body, stack);
    elements_to_ops(ts, &sp.elements, top, &body, 0, "", DocLang::from_code(&sp.lang), false, &mut ops);
    if draw_folio {
        if let Some(txt) = special::folio_text(sp.folio, number) {
            let fw = ts.measure_text(&txt);
            let fx = body.x + (body.w - fw) / 2.0;
            let fy = page.printable_bottom() - page.line_height;
            ops.texts.push(TextRun { text: txt, x: fx, baseline: fy + ASCENT_RATIO * page.font_size, size: page.font_size, bold: false, italic: false, color: PDF_FOLIO_INK, fallback: false, clip: None });
        }
    }
    ops
}

/// Un trozo de texto del ToC ya posicionado (title / líderes / folio / encabezado).
struct TocSpan {
    text: String,
    x: f32,
    y: f32, // tope de la línea (baseline = y + ASCENT_RATIO·fs)
    /// Caja de recorte (x,y,w,h) para este span. Solo el líder de puntos la usa: se
    /// sobre-llena y se recorta a `[g0,g1]` para que el ancho renderizado por krilla (que
    /// puede diferir del medido por cosmic con fuentes embebidas) nunca cruce el folio.
    clip: Option<Rectf>,
}

/// Recorta `text` añadiendo elipsis para que su ancho medido no exceda `max_w`. Mide con
/// la métrica ACTIVA del typesetter (la del ToC, vía `with_metrics`). Si ya entra, lo
/// devuelve intacto. Recorta por carácter (no por byte) para no partir un grafema UTF-8.
fn truncate_to_width(ts: &mut Typesetter, text: &str, max_w: f32) -> String {
    if max_w <= 0.0 {
        return String::new();
    }
    if ts.measure_text(text) <= max_w {
        return text.to_string();
    }
    let ell = "…";
    let ell_w = ts.measure_text(ell);
    if ell_w > max_w {
        return String::new();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut n = chars.len();
    while n > 0 {
        n -= 1;
        let head: String = chars[..n].iter().collect::<String>().trim_end().to_string();
        if ts.measure_text(&head) + ell_w <= max_w {
            return format!("{head}{ell}");
        }
    }
    ell.to_string()
}

/// Posiciona las entradas de UNA hoja del ToC: título a la izquierda, folio a la
/// derecha, líderes de puntos rellenando el medio; encabezados de grupo en mayúsculas
/// centrados. `y_start` = tope de la primera línea de entradas. Una entrada = una línea.
fn toc_entry_spans(ts: &mut Typesetter, _page: &PageConfig, body: &Rectf, entries: &[TocEntry], y_start: f32, fs: f32, lh: f32, sp: &SpecialPage) -> (Vec<TocSpan>, Vec<Rectf>) {
    let dot_w = ts.measure_text(".").max(1.0);
    let pad = fs * 0.4;
    let indent = sp.toc_indent.max(0.0); // sangría de entradas de capítulo (level 1)
    let mut spans = Vec::new();
    let mut rects = Vec::new(); // líderes de LÍNEA (los de puntos van como texto)
    let mut y = y_start;
    for e in entries {
        if e.level == 0 {
            let t = e.text.to_uppercase();
            let w = ts.measure_text(&t);
            spans.push(TocSpan { text: t, x: body.x + (body.w - w) / 2.0, y, clip: None });
        } else {
            let ex = body.x + indent;
            // Folio + líder solo si el folio está visible y existe para esta entrada.
            let folio_here = if sp.toc_show_folio { e.folio.as_ref() } else { None };
            // Ancho máximo del título: hasta la columna del folio (si lo hay) o el borde
            // derecho del cuerpo, con `pad` de respiro. Recorta con elipsis para que el
            // título NO invada el folio ni se salga del ancho — el síntoma que aparecía al
            // achicar la página o subir el tamaño del índice (antes se dibujaba sin límite).
            let (fx, max_title_w) = match folio_here {
                Some(folio) => {
                    let fx = body.right() - ts.measure_text(folio);
                    (Some(fx), (fx - pad - ex).max(0.0))
                }
                None => (None, (body.right() - ex).max(0.0)),
            };
            let title = truncate_to_width(ts, &e.text, max_title_w);
            let title_w = ts.measure_text(&title);
            spans.push(TocSpan { text: title, x: ex, y, clip: None });
            if let (Some(folio), Some(fx)) = (folio_here, fx) {
                {
                    spans.push(TocSpan { text: folio.clone(), x: fx, y, clip: None });
                    let g0 = ex + title_w + pad;
                    let g1 = fx - pad;
                    if g1 > g0 {
                        match sp.toc_leader {
                            TocLeader::Dots => {
                                // Sobre-llenar (+2) y RECORTAR a [g0,g1]: el ancho renderizado del
                                // "." (krilla) puede superar el medido (cosmic) con fuentes
                                // embebidas y el leader cruzaba el folio hasta el borde de página.
                                // El clip lo corta exacto antes del folio sin depender del shaper.
                                let n = ((g1 - g0) / dot_w).ceil() as usize + 2;
                                if n > 0 {
                                    let dots = ".".repeat(n);
                                    spans.push(TocSpan {
                                        text: dots,
                                        x: g0,
                                        y,
                                        clip: Some(Rectf { x: g0, y, w: g1 - g0, h: lh }),
                                    });
                                }
                            }
                            TocLeader::Line => {
                                // Línea fina cerca de la base de la línea de texto.
                                let ly = y + fs * 0.82;
                                rects.push(Rectf { x: g0, y: ly, w: g1 - g0, h: (fs * 0.05).max(0.6) });
                            }
                            TocLeader::None => {}
                        }
                    }
                }
            }
        }
        y += lh;
    }
    (spans, rects)
}

/// Y del tope de las entradas en una hoja del ToC: bajo el encabezado en la hoja 0,
/// arriba del cuerpo en las siguientes.
fn toc_entries_top(ts: &mut Typesetter, _page: &PageConfig, body: &Rectf, sp: &SpecialPage, ofs: usize, lh: f32) -> f32 {
    let _ = ts;
    if ofs == 0 {
        body.y + special::stack_height(&sp.elements) + lh * 0.5
    } else {
        body.y
    }
}

/// Rasteriza (PNG) una hoja del ToC: papel + encabezado (hoja 0) + entradas + folio.
#[allow(clippy::too_many_arguments)]
fn render_toc_png(ts: &mut Typesetter, page: &PageConfig, sp: &SpecialPage, entries: &[TocEntry], ofs: usize, number: i32, recto: bool, draw_folio: bool, paper: [u8; 3]) -> Result<Vec<u8>, String> {
    let w = page.width.round() as u32;
    let h = page.height.round() as u32;
    if w == 0 || h == 0 {
        return Err("tamaño de página inválido".into());
    }
    let mut canvas = Canvas::new(w, h, paper[0], paper[1], paper[2]);
    let body = page.body_rect(recto);
    if ofs == 0 && !sp.elements.is_empty() {
        draw_elements(&mut canvas, ts, &sp.elements, body.y, &body, 0, "", DocLang::from_code(&sp.lang), false);
    }
    let (tfs, tlh) = toc_metrics(sp, page);
    let top = toc_entries_top(ts, page, &body, sp, ofs, tlh);
    let ink = (BODY_INK[0], BODY_INK[1], BODY_INK[2]);
    ts.with_metrics(tfs, tlh, |ts| {
        let (spans, rects) = toc_entry_spans(ts, page, &body, entries, top, tfs, tlh, sp);
        for s in spans {
            let pls = ts.layout_line_at(&s.text, s.x, s.y);
            // Líder de puntos: recortar a su caja para que no cruce el folio (ver TocSpan.clip).
            let prev_clip = canvas.clip;
            if let Some(c) = s.clip {
                canvas.clip = Some(c);
            }
            ts.paint_color(&mut canvas, &pls, ink);
            canvas.clip = prev_clip;
        }
        for r in &rects {
            canvas.fill_rect(r.x, r.y, r.w, r.h, ink.0, ink.1, ink.2); // líder de línea
        }
    });
    if draw_folio {
        if let Some(txt) = special::folio_text(sp.folio, number) {
            let fw = ts.measure_text(&txt);
            let fx = body.x + (body.w - fw) / 2.0;
            let fy = page.printable_bottom() - page.line_height;
            let pls = ts.layout_line_at(&txt, fx, fy);
            ts.paint_color(&mut canvas, &pls, FOLIO_INK);
        }
    }
    finish_png(canvas, w, h)
}

/// Vectorial (PDF) de una hoja del ToC. Réplica de `render_toc_png`.
#[allow(clippy::too_many_arguments)]
/// Devuelve los ops de dibujo de la hoja del ToC y, por entrada de capítulo (`level==1`),
/// el rect de su línea (coords del trim) emparejado con el índice del capítulo destino —
/// para que el PDF arme el enlace interno clicable.
fn toc_to_ops(ts: &mut Typesetter, page: &PageConfig, sp: &SpecialPage, entries: &[TocEntry], ofs: usize, number: i32, recto: bool, draw_folio: bool, paper: [u8; 3]) -> (PageOps, Vec<(usize, Rectf)>) {
    let mut ops = PageOps::default();
    ops.under_rects.push(RectFill { x: 0.0, y: 0.0, w: page.width, h: page.height, color: [paper[0], paper[1], paper[2], 255] });
    let body = page.body_rect(recto);
    if ofs == 0 && !sp.elements.is_empty() {
        elements_to_ops(ts, &sp.elements, body.y, &body, 0, "", DocLang::from_code(&sp.lang), false, &mut ops);
    }
    let (tfs, tlh) = toc_metrics(sp, page);
    let top = toc_entries_top(ts, page, &body, sp, ofs, tlh);
    let ink = [BODY_INK[0], BODY_INK[1], BODY_INK[2]];
    let (spans, rects) = ts.with_metrics(tfs, tlh, |ts| toc_entry_spans(ts, page, &body, entries, top, tfs, tlh, sp));
    for s in spans {
        let clip = s.clip.map(|c| (c.x, c.y, c.w, c.h));
        ops.texts.push(TextRun { text: s.text, x: s.x, baseline: s.y + ASCENT_RATIO * tfs, size: tfs, bold: false, italic: false, color: ink, fallback: false, clip });
    }
    for r in rects {
        ops.over_rects.push(RectFill { x: r.x, y: r.y, w: r.w, h: r.h, color: [ink[0], ink[1], ink[2], 255] }); // líder de línea
    }
    // Rect de cada línea de capítulo (misma progresión `y` que `toc_entry_spans`: arranca en
    // `top` y avanza `line_height` por entrada) → enlace interno a su capítulo.
    let mut links = Vec::new();
    let lh = tlh;
    let mut y = top;
    for e in entries {
        if let (1, Some(ch)) = (e.level, e.chapter) {
            links.push((ch, Rectf { x: body.x, y, w: body.w, h: lh }));
        }
        y += lh;
    }
    if draw_folio {
        if let Some(txt) = special::folio_text(sp.folio, number) {
            let fw = ts.measure_text(&txt);
            let fx = body.x + (body.w - fw) / 2.0;
            let fy = page.printable_bottom() - page.line_height;
            ops.texts.push(TextRun { text: txt, x: fx, baseline: fy + ASCENT_RATIO * page.font_size, size: page.font_size, bold: false, italic: false, color: PDF_FOLIO_INK, fallback: false, clip: None });
        }
    }
    (ops, links)
}

/// Slice de entradas que toca a la hoja `ofs` del ToC (vacío si fuera de rango).
fn toc_slice<'a>(plan: &'a TocPlan, ofs: usize) -> &'a [TocEntry] {
    match plan.ranges.get(ofs) {
        Some(&(a, b)) => &plan.entries[a..b],
        None => &[],
    }
}

/// Letra capital → TextRun. Réplica de `Typesetter::draw_capital` (drop/colgante).
/// La baseline se deriva directo: drop = base de la línea N; colgante = tope + cap-height.
fn capital_to_ops(letter: &str, hole: &Rectf, drop: bool, font_size: f32, body_line_height: f32, ops: &mut PageOps) {
    let cap_h = font_size * 0.70;
    let baseline = if drop { hole.bottom() - body_line_height * 0.22 } else { hole.y + cap_h };
    ops.texts.push(TextRun { text: letter.to_string(), x: hole.x, baseline, size: font_size, bold: false, italic: false, color: [LABEL_INK.0, LABEL_INK.1, LABEL_INK.2], fallback: false, clip: None });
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
    specials: &[SpecialInput],
    inserts: &[InsertInput],
    page_overrides: &[PageOverride],
    running: &[RunningInput],
    meta: &crate::pdf::DocMeta,
) -> Result<Vec<u8>, String> {
    // Medianil KDP automático (opt-in): resuelve el interior contra el recuento real con
    // una pasada de sizing del ToC, y a partir de ahí todo usa la página ya ajustada.
    let page_owned;
    let page: &PageConfig = if let Some(kdp) = opts.auto_gutter {
        let toc0 = toc_plan(ts, page, opts, chapters, folio, opening, specials, inserts);
        let sp0 = sp_pages_with_toc(specials, &toc0);
        page_owned = resolve_kdp_gutter(ts, page, opts, chapters, folio, opening, &sp0, inserts, kdp);
        &page_owned
    } else {
        page
    };
    let cfg = flow_cfg(opts, page);
    let toc = toc_plan(ts, page, opts, chapters, folio, opening, specials, inserts);
    let sp_pages = sp_pages_with_toc(specials, &toc);
    let (preps, chapflows, body_top, body_bottom) = prepare_chapters(ts, page, chapters, folio, opening);
    let mut resolved = resolve_inserts(page, inserts, folio.number_start);
    let pages = {
        let geom = geom_of(&resolved);
        ts.flow_document(page, &geom, cfg, body_top, body_bottom, &chapflows, &sp_pages, &opts.scene_break, folio.chapter_start_recto, folio.number_start, None)
    };
    layout_captions(ts, page, inserts, &mut resolved);

    pdfize_pages(ts, page, chapters, folio, opening, specials, running, &preps, &resolved, &pages, folio.number_start, folio.number_start, page_overrides, &opts.print, toc.as_ref(), opts.scene_image.as_ref(), &opts.folio_ornaments, Some(meta), true)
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
    start_physical: i32,
) -> Result<Vec<u8>, String> {
    let cfg = flow_cfg(opts, page);
    let chapters = std::slice::from_ref(chapter);
    let (preps, chapflows, body_top, body_bottom) = prepare_chapters(ts, page, chapters, folio, opening);
    let mut resolved = resolve_inserts(page, inserts, start_physical);
    let pages = {
        let geom = geom_of(&resolved);
        // Paridad/blank-recto desde el nº FÍSICO; folio mostrado desde `start_number`.
        ts.flow_document(page, &geom, cfg, body_top, body_bottom, &chapflows, &[], &opts.scene_break, folio.chapter_start_recto, start_physical, None)
    };
    layout_captions(ts, page, inserts, &mut resolved);
    pdfize_pages(ts, page, chapters, folio, opening, &[], &[], &preps, &resolved, &pages, start_number, start_physical, &[], &opts.print, None, opts.scene_image.as_ref(), &opts.folio_ornaments, None, false)
}

/// Renderiza UNA página especial (front/back matter) a su propio PDF de 1 hoja, como
/// si fuera la hoja física `start_physical` (paridad → área imprimible espejada) y con
/// el folio mostrado `start_number` (romano/árabigo según `sp.page.folio`). Base del
/// render incremental de specials: PlumAI obtiene ambos números de `paginate`.
///
/// LIMITACIÓN: no inserta el blank de `force_recto` (el camino incremental lo desactiva;
/// el blank, de existir, vendría como su propio span). El whole-doc (`render_document`)
/// sí lo soporta.
pub fn render_special_pdf(
    ts: &mut Typesetter,
    page: &PageConfig,
    sp: &SpecialInput,
    start_number: i32,
    start_physical: i32,
    // Color de papel (crema/blanco). El llamador lo trae de `RenderOpts.print` para
    // que los specials del preview incremental coincidan con los capítulos.
    paper: [u8; 3],
) -> Result<Vec<u8>, String> {
    let recto = folio::number_is_recto(start_physical);
    let img = sp.image.as_ref().map(|im| ImageData { rgba: im.rgba, w: im.w, h: im.h });
    // El camino incremental de specials no maneja MARCAS de imprenta (vienen del
    // documento entero), pero sí respeta el papel para no romper el tono crema.
    let ops = special_to_ops(ts, page, &sp.page, img, start_number, recto, true, paper);
    let catalog = ts.catalog().clone();
    let fb_path = ts.fallback_path().map(|p| p.to_path_buf());
    crate::pdf::build_pdf(page.width, page.height, vec![ops], &catalog, paper, None, &crate::pdf::PdfExtras::default(), fb_path.as_deref())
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
    specials: &[SpecialInput],
    running: &[RunningInput],
    preps: &[ChapterPrep],
    resolved: &[Resolved],
    pages: &[PageLayout],
    number_start: i32,
    physical_start: i32,
    page_overrides: &[PageOverride],
    print: &PrintConfig,
    toc: Option<&TocPlan>,
    scene_image: Option<&SceneImage>,
    folio_ornaments: &[FolioOrnament],
    meta: Option<&crate::pdf::DocMeta>,
    // true = PDF de EXPORTAR a imprenta: papel blanco forzado y SIN guías del área
    // imprimible. false = PDF de PREVIEW (canvas vía pdf.js): respeta el papel crema y
    // dibuja la guía gris del área. Mismo pipeline, distinta presentación.
    for_print: bool,
) -> Result<Vec<u8>, String> {
    // Imprenta ignora el crema (siempre blanco); el preview lo respeta.
    let paper = if for_print { [255u8, 255, 255] } else { print.paper_color };
    // Mapa capítulo → (índice de hoja, y del cuerpo) de su PRIMERA hoja de arranque. Base
    // del outline (marcadores) y del destino de los enlaces del índice. Pre-pasada: el ToC
    // (front matter) se dibuja antes que los capítulos a los que apunta.
    let mut chap_page: std::collections::HashMap<usize, (usize, f32)> = std::collections::HashMap::new();
    if meta.is_some() {
        for (idx, pl) in pages.iter().enumerate() {
            if pl.special.is_none() && !pl.is_blank && pl.is_chapter_start {
                let recto = folio::number_is_recto(idx as i32 + physical_start);
                let y = page.body_rect(recto).y;
                chap_page.entry(pl.chapter_index).or_insert((idx, y));
            }
        }
    }
    let mut links: Vec<crate::pdf::Link> = Vec::new();
    let no_folio: std::collections::HashSet<usize> =
        page_overrides.iter().filter(|o| o.no_folio).map(|o| o.page).collect();
    let nums = display_numbers(pages, number_start);

    let body_fs = page.font_size;
    let mut page_ops: Vec<PageOps> = Vec::with_capacity(pages.len());

    for (idx, pl) in pages.iter().enumerate() {
        let physical = idx + 1;
        // Paridad de ESTA hoja física → área imprimible espejada en verso. Usa el
        // número físico (no el mostrado) para que la numeración dual no la altere.
        let recto = folio::number_is_recto(idx as i32 + physical_start);
        // Página especial (front/back matter): se dibuja aparte (sin flujo de cuerpo).
        if let Some(si) = pl.special {
            let si_in = &specials[si];
            let draw_folio = !no_folio.contains(&physical);
            let is_toc = toc.map(|t| t.idx == si).unwrap_or(false);
            let ops = if let (true, Some(t)) = (is_toc, toc) {
                let (ops, toc_links) = toc_to_ops(ts, page, &si_in.page, toc_slice(t, pl.special_ofs), pl.special_ofs, nums[idx], recto, draw_folio, paper);
                // Enlace interno por línea de capítulo del índice → su hoja de arranque.
                for (ch, r) in toc_links {
                    if let Some(&(to_page, to_y)) = chap_page.get(&ch) {
                        links.push(crate::pdf::Link { from_page: idx, rect: (r.x, r.y, r.w, r.h), to_page, to_y });
                    }
                }
                ops
            } else {
                special_to_ops(ts, page, &si_in.page, si_in.image, nums[idx], recto, draw_folio, paper)
            };
            page_ops.push(ops);
            continue;
        }
        let pr = page.body_rect(recto);
        let mut ops = PageOps::default();
        // Fondo de papel (toda la hoja) + guía del área imprimible (solo preview).
        ops.under_rects.push(RectFill { x: 0.0, y: 0.0, w: page.width, h: page.height, color: [paper[0], paper[1], paper[2], 255] });
        if !for_print {
            border_rects(&pr, &mut ops.under_rects);
        }

        // Motivos repetidos (fondo) + insertos de esta hoja. Las blancas no llevan.
        let running_res = running_for_page(running, page, pl, physical, recto);
        let mut page_inserts: Vec<&Resolved> = running_res.iter().collect();
        if !pl.is_blank {
            page_inserts.extend(resolved.iter().filter(|r| r.page == physical));
        }
        for ins in &page_inserts {
            insert_to_ops(ins, page, &mut ops);
        }

        // Folios: se omiten en apertura (si !show_folio) y en hojas con override no_folio.
        let title = chapters.get(pl.chapter_index).map(|c| c.title.as_str()).unwrap_or("");
        let section = chapters.get(pl.chapter_index).map(|c| c.section_title.as_str()).unwrap_or("");
        let is_opening = opening.enabled && pl.is_chapter_start && !pl.is_blank;
        let meta = PageMeta {
            number: nums[idx],
            recto,
            chapter_title: title.to_string(),
            section_title: section.to_string(),
            is_chapter_start: pl.is_chapter_start,
            is_blank: pl.is_blank,
        };
        let mut flines = folio::folio_lines(folio, page, &meta);
        let folio_cleared = (is_opening && !opening.show_folio) || no_folio.contains(&physical);
        if folio_cleared {
            flines.clear();
        }
        let (ffs, flh) = folio_metrics(folio, page);
        let folio_pls = ts.with_metrics(ffs, flh, |ts| layout_folio(ts, flh, &flines));

        // Folio decorado: viñeta del arco bajo el número (capa de imágenes → bajo el texto).
        if !folio_cleared {
            let group = chapters.get(pl.chapter_index).map(|c| c.group_label.as_str()).unwrap_or("");
            if let Some((img, dst)) = folio_ornament_for_page(ts, folio, page, &meta, group, folio_ornaments) {
                let fit = fit_inside(&dst, img.w, img.h);
                ops.images.push(crate::pdf::ImageDraw { x: fit.x, y: fit.y, w: fit.w, h: fit.h, rgba: unpremultiply(&img.rgba), iw: img.w, ih: img.h, clip: None });
            }
        }

        // Texto: cuerpo + captions + folios.
        runs_from_placements(ts, &pl.placements, body_fs, BODY_INK, &mut ops);
        for ins in &page_inserts {
            runs_from_placements(ts, &ins.caption_pls, body_fs, BODY_INK, &mut ops);
        }
        ts.with_metrics(ffs, flh, |ts| runs_from_placements(ts, &folio_pls, ffs, PDF_FOLIO_INK, &mut ops));
        // Filetes de separador de escena (SceneStyle::Line): reglas finas vectoriales.
        for r in &pl.rules {
            ops.over_rects.push(RectFill { x: r.x, y: r.y, w: r.w, h: r.h, color: [BODY_INK[0], BODY_INK[1], BODY_INK[2], 255] });
        }
        // Viñetas de separador (SceneStyle::Image): imagen centrada en su banda (contain).
        if let Some(img) = scene_image {
            for band in &pl.scene_images {
                let dst = fit_inside(band, img.w, img.h);
                ops.images.push(crate::pdf::ImageDraw { x: dst.x, y: dst.y, w: dst.w, h: dst.h, rgba: unpremultiply(&img.rgba), iw: img.w, ih: img.h, clip: None });
            }
        }

        // Apertura de capítulo: rótulo + capital (sobre el cuerpo, como en el camino PNG).
        if is_opening {
            let ch = &chapters[pl.chapter_index];
            let op = OpeningPage {
                cfg: opening,
                title,
                // Número MOSTRADO por capítulo (o fallback a la posición). Ver la nota en
                // `rasterize_pages`: `chapter_index + 1` contaba el matter como capítulos.
                number: ch.opening_number.map(|n| n.max(0) as usize).unwrap_or(pl.chapter_index + 1),
                unnumbered: ch.opening_unnumbered,
                lang: DocLang::from_code(&ch.lang),
                capital_letter: preps[pl.chapter_index].capital_letter.as_deref(),
                // x según paridad de la hoja (placeholder recto de prepare_chapters).
                capital_hole: preps[pl.chapter_index].capital_hole.map(|mut h| { h.x = page.body_left(recto); h }),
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
    let fb_path = ts.fallback_path().map(|p| p.to_path_buf());
    let m = &print.marks;
    let marks = if m.enabled {
        Some(crate::pdf::Marks {
            bleed: m.bleed, crop_len: m.crop_len, line_w: m.line_w,
            registration: m.registration, color_bars: m.color_bars, slug: m.slug.clone(),
        })
    } else {
        None
    };

    // Extras a nivel documento (solo libro entero): metadatos + outline + enlaces del índice.
    let extras = if let Some(dm) = meta {
        let mut bookmarks: Vec<crate::pdf::Bookmark> = Vec::new();
        let mut cur_group = String::new();
        for (i, ch) in chapters.iter().enumerate() {
            let Some(&(pidx, y)) = chap_page.get(&i) else { continue };
            let g = ch.group_label.trim();
            if g.is_empty() {
                cur_group.clear();
                bookmarks.push(crate::pdf::Bookmark { level: 0, title: ch.title.clone(), page: pidx, y });
            } else {
                if g != cur_group {
                    cur_group = g.to_string();
                    bookmarks.push(crate::pdf::Bookmark { level: 0, title: g.to_string(), page: pidx, y });
                }
                bookmarks.push(crate::pdf::Bookmark { level: 1, title: ch.title.clone(), page: pidx, y });
            }
        }
        crate::pdf::PdfExtras { meta: dm.clone(), bookmarks, links }
    } else {
        crate::pdf::PdfExtras::default()
    };

    crate::pdf::build_pdf(page.width, page.height, page_ops, &catalog, paper, marks.as_ref(), &extras, fb_path.as_deref())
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
    specials: &[SpecialInput],
    inserts: &[InsertInput],
) -> Vec<ChapterSpan> {
    // Pasada previa para el ToC (si lo hay) → fija su `page_span`; luego pagina final.
    let plan = toc_plan(ts, page, opts, chapters, folio, opening, specials, inserts);
    let sp_pages = sp_pages_with_toc(specials, &plan);
    // Medianil KDP automático (opt-in): ajusta `margins.inner` al recuento real.
    let resolved_page = match opts.auto_gutter {
        Some(kdp) => resolve_kdp_gutter(ts, page, opts, chapters, folio, opening, &sp_pages, inserts, kdp),
        None => *page,
    };
    flow_and_spans(ts, &resolved_page, opts, chapters, folio, opening, &sp_pages, inserts)
}

/// Resuelve, por cada marcador `[anchor:ID]` del texto, la HOJA FÍSICA global donde cae su
/// párrafo. `inserts` debe traer SOLO los huecos FIJOS (no los anclados), para que la
/// medición sea determinista: la página resultante se congela y se le asigna al inserto
/// anclado en el render final → no hay realimentación hueco↔texto que oscile (sin loop).
/// Mismo preámbulo que `paginate` (ToC + medianil KDP) para alinear la geometría de página.
pub fn resolve_anchors(
    ts: &mut Typesetter,
    page: &PageConfig,
    opts: &RenderOpts,
    chapters: &[Chapter],
    folio: &FolioConfig,
    opening: &OpeningConfig,
    specials: &[SpecialInput],
    inserts: &[InsertInput],
) -> Vec<(String, usize)> {
    let plan = toc_plan(ts, page, opts, chapters, folio, opening, specials, inserts);
    let sp_pages = sp_pages_with_toc(specials, &plan);
    let resolved_page = match opts.auto_gutter {
        Some(kdp) => resolve_kdp_gutter(ts, page, opts, chapters, folio, opening, &sp_pages, inserts, kdp),
        None => *page,
    };
    let cfg = flow_cfg(opts, &resolved_page);
    let (_preps, chapflows, body_top, body_bottom) = prepare_chapters(ts, &resolved_page, chapters, folio, opening);
    let resolved = resolve_inserts(&resolved_page, inserts, folio.number_start);
    let geom = geom_of(&resolved);
    let mut anchors: Vec<(String, usize)> = Vec::new();
    ts.flow_document(&resolved_page, &geom, cfg, body_top, body_bottom, &chapflows, &sp_pages, &opts.scene_break, folio.chapter_start_recto, folio.number_start, Some(&mut anchors));
    anchors
}

/// Resuelve el medianil KDP por ITERACIÓN: el medianil cambia el ancho de cuerpo, que
/// cambia el recuento de páginas, que cambia el tramo de la tabla (dependencia circular,
/// igual que el flujo de 2 pasos de Word/KDP). Itera hasta punto fijo o tope de pasadas.
/// Devuelve una COPIA de `page` con `margins.inner` fijado. Cada pasada es un flujo
/// completo (barato, sin rasterizar) — por eso es opt-in.
#[allow(clippy::too_many_arguments)]
fn resolve_kdp_gutter(
    ts: &mut Typesetter,
    page: &PageConfig,
    opts: &RenderOpts,
    chapters: &[Chapter],
    folio: &FolioConfig,
    opening: &OpeningConfig,
    sp_pages: &[SpecialPage],
    inserts: &[InsertInput],
    kdp: KdpGutter,
) -> PageConfig {
    let mut p = *page;
    let mut last = f32::NAN;
    // 6 pasadas bastan: la tabla tiene 5 tramos; tope evita oscilar en un borde de tramo.
    for _ in 0..6 {
        let count = flow_pages(ts, &p, opts, chapters, folio, opening, sp_pages, inserts).len();
        let gutter = kdp_gutter_inches(count) * kdp.units_per_inch;
        if (gutter - last).abs() < 0.5 {
            break;
        }
        last = gutter;
        p.margins.inner = Some(gutter);
    }
    p
}

/// Flujo del documento → lista de `PageLayout`, con la lista de `SpecialPage` YA
/// resuelta. Base común de `flow_and_spans`/`paginate`/`toc_plan`.
#[allow(clippy::too_many_arguments)]
fn flow_pages(
    ts: &mut Typesetter,
    page: &PageConfig,
    opts: &RenderOpts,
    chapters: &[Chapter],
    folio: &FolioConfig,
    opening: &OpeningConfig,
    sp_pages: &[SpecialPage],
    inserts: &[InsertInput],
) -> Vec<PageLayout> {
    let cfg = flow_cfg(opts, page);
    let (_preps, chapflows, body_top, body_bottom) = prepare_chapters(ts, page, chapters, folio, opening);
    let resolved = resolve_inserts(page, inserts, folio.number_start);
    let geom = geom_of(&resolved);
    ts.flow_document(page, &geom, cfg, body_top, body_bottom, &chapflows, sp_pages, &opts.scene_break, folio.chapter_start_recto, folio.number_start, None)
}

/// Núcleo de paginación: flujo + tally de spans, con la lista de `SpecialPage` YA
/// resuelta (incluido el `page_span` del ToC). Lo comparten `paginate` y `toc_plan`
/// (este último con el ToC en 1 hoja, para la pasada previa).
#[allow(clippy::too_many_arguments)]
fn flow_and_spans(
    ts: &mut Typesetter,
    page: &PageConfig,
    opts: &RenderOpts,
    chapters: &[Chapter],
    folio: &FolioConfig,
    opening: &OpeningConfig,
    sp_pages: &[SpecialPage],
    inserts: &[InsertInput],
) -> Vec<ChapterSpan> {
    let pages = flow_pages(ts, page, opts, chapters, folio, opening, sp_pages, inserts);

    // Numeración dual: romanos en front matter, árabigos en cuerpo (idéntico al
    // render). La paridad usa el número FÍSICO, no el mostrado.
    let nums = display_numbers(&pages, folio.number_start);

    // Tally por UNIDAD de render: cada página especial es su propio span (la rinde
    // `render_special_pdf`); las hojas de un capítulo (incl. su blank de recto) se
    // agrupan por `chapter_index` (las rinde `render_chapter_pdf`).
    let mut spans: Vec<ChapterSpan> = Vec::new();
    for (idx, pl) in pages.iter().enumerate() {
        let physical = idx as i32 + folio.number_start;
        let merge = match spans.last() {
            Some(s) => {
                s.special == pl.special && (pl.special.is_some() || s.chapter_index == pl.chapter_index)
            }
            None => false,
        };
        // Dos specials distintas nunca se fusionan (cada una es 1 página). Una special
        // multipágina (ToC) SÍ fusiona sus hojas en un span (mismo índice).
        if merge {
            let s = spans.last_mut().unwrap();
            // Blank de cabecera (p.ej. el de "arranca en recto"): si TODAS las hojas del
            // span hasta ahora fueron blancas, esta blanca sigue siendo de cabecera.
            if pl.is_blank && s.lead_blanks == s.page_count {
                s.lead_blanks += 1;
            }
            s.page_count += 1;
            s.node_starts.push(pl.first_node);
        } else {
            spans.push(ChapterSpan {
                chapter_index: pl.chapter_index,
                start_number: nums[idx],
                start_physical: physical,
                page_count: 1,
                special: pl.special,
                lead_blanks: if pl.is_blank && pl.special.is_none() { 1 } else { 0 },
                node_starts: vec![pl.first_node],
            });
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
    let cfg = flow_cfg(opts, page);
    let chapters = std::slice::from_ref(chapter);
    let (preps, chapflows, body_top, body_bottom) = prepare_chapters(ts, page, chapters, folio, opening);
    let mut resolved = resolve_inserts(page, inserts, start_number);
    let pages = {
        let geom = geom_of(&resolved);
        // number_start = start_number → la paridad/blank del capítulo usan su offset real.
        ts.flow_document(page, &geom, cfg, body_top, body_bottom, &chapflows, &[], &opts.scene_break, folio.chapter_start_recto, start_number, None)
    };
    layout_captions(ts, page, inserts, &mut resolved);
    rasterize_pages(ts, page, opts, chapters, folio, opening, &[], &[], &preps, &chapflows, &resolved, &pages, start_number, &[], body_top, None)
}

#[cfg(test)]
mod tests {
    use super::strip_capital_from_runs;
    use crate::engine::{RunStyle, StyledRun};

    #[test]
    fn kdp_gutter_tiers() {
        use super::kdp_gutter_inches as g;
        // Bordes de cada tramo de la tabla KDP (tapa blanda).
        assert_eq!(g(24), 0.375);
        assert_eq!(g(150), 0.375);
        assert_eq!(g(151), 0.5);
        assert_eq!(g(300), 0.5);
        assert_eq!(g(301), 0.625);
        assert_eq!(g(500), 0.625);
        assert_eq!(g(501), 0.75);
        assert_eq!(g(700), 0.75);
        assert_eq!(g(701), 0.875);
        assert_eq!(g(828), 0.875);
    }

    fn r(t: &str, italic: bool) -> StyledRun {
        StyledRun { text: t.to_string(), style: RunStyle { italic, ..Default::default() } }
    }
    fn join(runs: &[StyledRun]) -> String {
        runs.iter().map(|x| x.text.as_str()).collect()
    }

    #[test]
    fn strips_capital_within_first_run() {
        // "Erase" → capital "E", el cuerpo NO debe repetir la E.
        let runs = vec![r("Erase ", false), r("una vez", true)];
        let out = strip_capital_from_runs(&runs, "E".len());
        assert_eq!(join(&out), "rase una vez", "la 1ª letra no debe duplicarse");
        assert!(out[1].style.italic, "el estilo de los runs se preserva");
    }

    #[test]
    fn skips_leading_whitespace_after_capital() {
        // Capital pegada y luego espacio: el cuerpo arranca sin espacio inicial.
        let runs = vec![r("E", false), r("  rase", false)];
        let out = strip_capital_from_runs(&runs, "E".len());
        assert_eq!(join(&out), "rase", "se come la capital + el whitespace que quede");
    }

    #[test]
    fn capital_spanning_into_second_run() {
        // 1er run = solo la capital (1 char) → el salto cruza al 2º run y se trimea.
        let runs = vec![r("E", true), r(" l bosque", false)];
        let out = strip_capital_from_runs(&runs, "E".len());
        assert_eq!(join(&out), "l bosque");
    }

    #[test]
    fn multibyte_capital() {
        // Capital acentuada (2 bytes en UTF-8): se salta por bytes correctamente.
        let runs = vec![r("Árbol genealógico", false)];
        let out = strip_capital_from_runs(&runs, "Á".len());
        assert_eq!(join(&out), "rbol genealógico");
    }

    #[test]
    fn non_silhouette_exclusion_image_independent() {
        // Garantía que habilita el skip-decode de PlumAi: para insertos NO-silueta la
        // exclusión (el hueco que ve la paginación) sale de place_image(page, spec, recto)
        // y NO depende de los píxeles. `resolve_inserts` con image:Some vs image:None →
        // misma exclusión + sin silueta. Si alguien hace que el placement dependa de la
        // imagen, este test lo caza.
        use super::{resolve_inserts, ImageData, InsertInput};
        use crate::layout::{
            CaptionSide, FrameSpec, FrameStyle, Gutter, ImageMode, ImageSpec, ObjectFit,
            PageConfig, StackDir,
        };

        let page = PageConfig {
            width: 400.0,
            height: 600.0,
            margin: 40.0,
            font_size: 12.0,
            line_height: 16.0,
            margins: Default::default(),
        };
        let spec = ImageSpec {
            mode: ImageMode::Box,
            position: 5,
            w: 40.0,
            h: 30.0,
            pad_x: 0.0,
            pad_y: 0.0,
            gutter: Gutter::uniform(4.0),
            frame: FrameSpec {
                style: FrameStyle::None,
                offset: 0.0,
                thin: 0.0,
                thick: 0.0,
                sep: 0.0,
                thick_outside: false,
                bracket_len: 0.0,
                color: [0, 0, 0],
            },
            caption_side: CaptionSide::None,
            object_fit: ObjectFit::default(),
            stack_dir: StackDir::default(),
            stack_gap: 16.0,
        };
        let pixels = vec![0u8; 4 * 4 * 4]; // RGBA dummy 4x4
        let img = ImageData { rgba: &pixels, w: 4, h: 4 };
        let with_img = vec![InsertInput {
            page: 1,
            spec,
            caption: String::new(),
            columns: false,
            image: Some(img),
            sil: None,
        }];
        let without_img = vec![InsertInput {
            page: 1,
            spec,
            caption: String::new(),
            columns: false,
            image: None,
            sil: None,
        }];

        let a = resolve_inserts(&page, &with_img, 1);
        let b = resolve_inserts(&page, &without_img, 1);
        assert_eq!(a.len(), 1);
        assert_eq!(a.len(), b.len());
        let (ea, eb) = (a[0].placement.exclusion, b[0].placement.exclusion);
        assert_eq!(
            (ea.x, ea.y, ea.w, ea.h),
            (eb.x, eb.y, eb.w, eb.h),
            "la exclusión de un inserto no-silueta no debe depender de la imagen",
        );
        assert_eq!(a[0].page, b[0].page);
        assert!(
            a[0].silhouette.is_none() && b[0].silhouette.is_none(),
            "un inserto no-silueta no debe generar silueta"
        );
    }
}
