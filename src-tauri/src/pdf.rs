//! Backend PDF (krilla): emite UN documento PDF con todas las hojas, en vez de un
//! PNG raster por hoja. Recibe datos por hoja YA format-agnostic (`PageOps`) que
//! arma `render.rs` desde el layout real; acá solo se traduce a operaciones krilla.
//!
//! Coordenadas: krilla usa origen arriba-izq, y↓ — igual que nuestro `Canvas`. Las
//! unidades de página (px del motor) se usan tal cual como puntos PDF (1:1, sin flip
//! ni escala): el documento es físicamente más grande pero visualmente idéntico.

use std::sync::Arc;

use krilla::color::rgb;
use krilla::geom::{Path, PathBuilder, Point, Rect, Size, Transform};
use krilla::image::Image;
use krilla::paint::{Fill, FillRule};
use krilla::num::NormalizedF32;
use krilla::page::PageSettings;
use krilla::text::{Font, TextDirection};
use krilla::Document;
use krilla::annotation::{Annotation, LinkAnnotation, Target};
use krilla::destination::XyzDestination;
use krilla::metadata::Metadata;
use krilla::outline::{Outline, OutlineNode};

use crate::engine::FontCatalog;

/// Una palabra/segmento de texto en su posición (x, baseline) — baseline ya resuelto.
/// `fallback` = dibujar con la fuente de respaldo (glifo ausente en el catálogo).
#[derive(Default)]
pub struct TextRun {
    pub text: String,
    pub x: f32,
    pub baseline: f32,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub color: [u8; 3],
    pub fallback: bool,
    /// Caja de recorte (x,y,w,h) en px del trim. `Some` limita el dibujo del run a esa caja
    /// (líder de puntos del ToC: el ancho real del glifo puede exceder lo medido y cruzaría
    /// el folio). `None` = sin recorte (caso normal).
    pub clip: Option<(f32, f32, f32, f32)>,
}

/// Rect relleno (fondo, marco, folio-band, overlay…). Alpha en `color[3]` para blends.
pub struct RectFill {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub color: [u8; 4],
}

/// Imagen a dibujar: RGBA straight escalado a w×h en (x,y). `clip` (x,y,w,h) recorta el
/// dibujo a esa caja — para object-fit:cover (imagen mayor que la caja, recorte centrado).
pub struct ImageDraw {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub rgba: Vec<u8>,
    pub iw: u32,
    pub ih: u32,
    pub clip: Option<(f32, f32, f32, f32)>,
}

/// Todo lo que se pinta en UNA hoja, en orden de capas: rects de fondo → imágenes →
/// texto → rects overlay (debug, encima del texto).
#[derive(Default)]
pub struct PageOps {
    pub under_rects: Vec<RectFill>,
    pub images: Vec<ImageDraw>,
    pub texts: Vec<TextRun>,
    pub over_rects: Vec<RectFill>,
}

/// Las 4 faces cargadas como `Font` de krilla.
struct Faces {
    regular: Font,
    bold: Font,
    italic: Font,
    bold_italic: Font,
}

impl Faces {
    fn pick(&self, bold: bool, italic: bool) -> &Font {
        match (bold, italic) {
            (true, true) => &self.bold_italic,
            (true, false) => &self.bold,
            (false, true) => &self.italic,
            (false, false) => &self.regular,
        }
    }
}

fn load_faces(cat: &FontCatalog) -> Result<Faces, String> {
    let load = |p: &std::path::Path| -> Result<Font, String> {
        let bytes = std::fs::read(p).map_err(|e| format!("leer fuente {p:?}: {e}"))?;
        Font::new(Arc::new(bytes).into(), 0).ok_or_else(|| format!("parsear fuente {p:?}"))
    };
    Ok(Faces {
        regular: load(&cat.regular)?,
        bold: load(&cat.bold)?,
        italic: load(&cat.italic)?,
        bold_italic: load(&cat.bold_italic)?,
    })
}

fn rect_path(x: f32, y: f32, w: f32, h: f32) -> Option<Path> {
    let mut pb = PathBuilder::new();
    pb.push_rect(Rect::from_xywh(x, y, w, h)?);
    pb.finish()
}

fn norm(a: u8) -> NormalizedF32 {
    NormalizedF32::new(a as f32 / 255.0).unwrap_or(NormalizedF32::ONE)
}

fn fill_of(color: [u8; 3], alpha: u8) -> Fill {
    Fill {
        paint: rgb::Color::new(color[0], color[1], color[2]).into(),
        opacity: norm(alpha),
        rule: FillRule::default(),
    }
}

fn draw_rect(surface: &mut krilla::surface::Surface, r: &RectFill) {
    if r.w <= 0.0 || r.h <= 0.0 || r.color[3] == 0 {
        return;
    }
    if let Some(path) = rect_path(r.x, r.y, r.w, r.h) {
        surface.set_fill(Some(fill_of([r.color[0], r.color[1], r.color[2]], r.color[3])));
        surface.draw_path(&path);
    }
}

/// Marcas de imprenta (print pro). Viven FUERA del trim. Al activarlas la página PDF
/// crece a `media = trim + 2·(bleed + crop_len + pad)`; el contenido se desplaza al
/// centro y las marcas se dibujan en el margen resultante.
pub struct Marks {
    pub bleed: f32,
    pub crop_len: f32,
    pub line_w: f32,
    pub registration: bool,
    pub color_bars: bool,
    pub slug: String,
}

/// Pad fijo entre la punta de las crop marks y el borde físico del PDF.
const MARK_PAD: f32 = 6.0;

/// px@96 (unidad interna del motor) → pt@72 (unidad de usuario del PDF). El motor maqueta
/// TODO en px @96dpi (modelo CSS: `MM_TO_PX = 96/25.4`, `PT_TO_PX = 96/72`). Un PDF mide en
/// puntos (1/72"), así que emitir los px como puntos inflaba la página ×96/72 ≈ 1.333 (p.ej.
/// 133.35×203.2 mm salía 178×271 mm). Escalamos el MediaBox y todo el contenido por 0.75.
const PX_TO_PT: f32 = 72.0 / 96.0;

/// Metadatos del documento PDF (info dict + XMP): título/autor(es)/asunto/keywords/idioma.
/// Todo opcional — un campo vacío se omite. `#[serde(default)]` ⇒ cualquier campo ausente
/// en el JSON cae a vacío. El productor ("paged-rs") se fija siempre.
#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(default)]
pub struct DocMeta {
    pub title: String,
    pub authors: Vec<String>,
    /// Asunto/descripción del documento (mapea a `dc:description`).
    pub subject: String,
    pub keywords: Vec<String>,
    /// Idioma BCP-47 del documento (p.ej. "es", "en-US").
    pub lang: String,
}

/// Una entrada del índice navegable (outline/marcadores) del lector PDF. `level` 0 = nodo
/// raíz (encabezado de grupo o capítulo sin grupo); 1 = hijo (capítulo dentro de un grupo).
/// `page` = índice 0-based de la hoja destino; `y` = coordenada vertical EN EL TRIM (sin el
/// offset de marcas; `build_pdf` le suma el margen de medios).
pub struct Bookmark {
    pub level: u8,
    pub title: String,
    pub page: usize,
    pub y: f32,
}

/// Un enlace interno clicable (p.ej. una línea del índice). En la hoja `from_page` el rect
/// `(x,y,w,h)` —en coords del TRIM— salta a la hoja `to_page` (posición vertical `to_y`,
/// también en el trim). `build_pdf` aplica el offset de marcas y el flip de coordenadas.
pub struct Link {
    pub from_page: usize,
    pub rect: (f32, f32, f32, f32),
    pub to_page: usize,
    pub to_y: f32,
}

/// Extras a nivel documento del PDF: metadatos + outline (marcadores) + enlaces internos.
/// Vacío por defecto (el camino incremental por-capítulo/por-special no los emite).
#[derive(Default)]
pub struct PdfExtras {
    pub meta: DocMeta,
    pub bookmarks: Vec<Bookmark>,
    pub links: Vec<Link>,
}

/// Construye el PDF completo. `w`/`h` = TRIM (tamaño final) en unidades del motor
/// (= puntos PDF). `cat` = catálogo de fuentes. `paper` = color de fondo (papel).
/// `marks` (opcional) añade sangrado + marcas de imprenta agrandando la página.
pub fn build_pdf(w: f32, h: f32, pages: Vec<PageOps>, cat: &FontCatalog, paper: [u8; 3], marks: Option<&Marks>, extras: &PdfExtras, fallback: Option<&std::path::Path>) -> Result<Vec<u8>, String> {
    let faces = load_faces(cat)?;
    // Fuente de respaldo (el MISMO archivo que usó el motor para medir/PNG). Si falla la
    // carga, los runs de respaldo caen a la primaria (peor, pero sin abortar).
    let fb_font: Option<Font> = fallback
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| Font::new(Arc::new(b).into(), 0));
    let mut doc = Document::new();

    // Margen de medios alrededor del trim (0 sin marcas).
    let m = marks.map(|mk| mk.bleed + mk.crop_len + MARK_PAD).unwrap_or(0.0);
    let (media_w, media_h) = (w + 2.0 * m, h + 2.0 * m);

    for (page_index, pg) in pages.into_iter().enumerate() {
        // MediaBox en PUNTOS PDF (px@96 × 0.75). El contenido se dibuja en px y se escala con
        // un transform raíz, así toda la geometría/tipografía queda en la unidad correcta.
        let settings = PageSettings::from_wh(media_w * PX_TO_PT, media_h * PX_TO_PT)
            .ok_or("tamaño de página inválido")?;
        let mut page = doc.start_page_with(settings);
        let mut surface = page.surface();
        // Transform raíz px@96 → pt@72. Envuelve TODO el dibujo de la hoja (papel, contenido
        // y marcas); se hace pop justo antes de `finish`.
        surface.push_transform(&Transform::from_scale(PX_TO_PT, PX_TO_PT));

        // Con marcas: el papel cubre trim + sangrado (lo que se imprime y se corta a
        // sangre). Fuera del bleed el sustrato queda blanco (zona de marcas).
        if let Some(mk) = marks {
            let bx = m - mk.bleed;
            draw_rect(&mut surface, &RectFill { x: bx, y: bx, w: w + 2.0 * mk.bleed, h: h + 2.0 * mk.bleed, color: [paper[0], paper[1], paper[2], 255] });
        }

        // Contenido del trim, desplazado al centro de la hoja de medios.
        surface.push_transform(&Transform::from_translate(m, m));
        for r in &pg.under_rects {
            draw_rect(&mut surface, r);
        }
        for im in &pg.images {
            if im.iw == 0 || im.ih == 0 || im.w <= 0.0 || im.h <= 0.0 {
                continue;
            }
            let image = Image::from_rgba8(im.rgba.clone(), im.iw, im.ih);
            let clipped = im.clip.and_then(|(cx, cy, cw, ch)| rect_path(cx, cy, cw, ch));
            if let Some(ref path) = clipped {
                surface.push_clip_path(path, &FillRule::default());
            }
            surface.push_transform(&Transform::from_translate(im.x, im.y));
            if let Some(size) = Size::from_wh(im.w, im.h) {
                surface.draw_image(image, size);
            }
            surface.pop();
            if clipped.is_some() {
                surface.pop();
            }
        }
        for t in &pg.texts {
            if t.text.is_empty() {
                continue;
            }
            surface.set_fill(Some(fill_of(t.color, 255)));
            let face = match (t.fallback, &fb_font) {
                (true, Some(f)) => f.clone(),
                _ => faces.pick(t.bold, t.italic).clone(),
            };
            let clip_path = t.clip.and_then(|(cx, cy, cw, ch)| rect_path(cx, cy, cw, ch));
            if let Some(ref p) = clip_path {
                surface.push_clip_path(p, &FillRule::default());
            }
            surface.draw_text(Point::from_xy(t.x, t.baseline), face, t.size, &t.text, false, TextDirection::Auto);
            if clip_path.is_some() {
                surface.pop();
            }
        }
        for r in &pg.over_rects {
            draw_rect(&mut surface, r);
        }
        surface.pop();

        // Marcas en coordenadas de medios (fuera del trim) — aún en px, bajo el scale raíz.
        if let Some(mk) = marks {
            draw_marks(&mut surface, &faces, w, h, m, mk);
        }

        surface.pop(); // scale raíz px→pt
        surface.finish();

        // Enlaces internos que salen de ESTA hoja (índice clicable, "ver pág. X"): rect en
        // coords de medios; el destino apunta a (izq, to_y) de la hoja destino. krilla hace
        // el flip a coords PDF internamente, así que se pasa todo en convención top-left.
        for ln in extras.links.iter().filter(|l| l.from_page == page_index) {
            let (lx, ly, lw, lh) = ln.rect;
            // Las anotaciones NO heredan el transform del surface → escalar px→pt a mano.
            let Some(rect) = Rect::from_xywh((lx + m) * PX_TO_PT, (ly + m) * PX_TO_PT, lw * PX_TO_PT, lh * PX_TO_PT) else { continue };
            let dest = XyzDestination::new(ln.to_page, Point::from_xy(m * PX_TO_PT, (ln.to_y + m) * PX_TO_PT));
            page.add_annotation(Annotation::new_link(
                LinkAnnotation::new(rect, Target::Destination(dest.into())),
                None,
            ));
        }
        page.finish();
    }

    // Metadatos del documento (info dict + XMP). El productor se fija siempre.
    let dm = &extras.meta;
    let mut md = Metadata::new().producer("paged-rs".to_string());
    if !dm.title.is_empty() {
        md = md.title(dm.title.clone());
    }
    if !dm.authors.is_empty() {
        md = md.authors(dm.authors.clone());
    }
    if !dm.subject.is_empty() {
        md = md.description(dm.subject.clone());
    }
    if !dm.keywords.is_empty() {
        md = md.keywords(dm.keywords.clone());
    }
    if !dm.lang.is_empty() {
        md = md.language(dm.lang.clone());
    }
    doc.set_metadata(md);

    // Outline (marcadores): se arma el árbol desde la lista plana. Cada nodo `level==0`
    // abre un posible grupo: los `level==1` siguientes cuelgan de él. Capítulos sin grupo
    // van como `level==0` (hoja). El último grupo se vuelca al cerrar.
    if !extras.bookmarks.is_empty() {
        let mut outline = Outline::new();
        let mut group: Option<OutlineNode> = None;
        for b in &extras.bookmarks {
            // Destino del outline en pt (px→pt), igual que los links.
            let dest = XyzDestination::new(b.page, Point::from_xy(m * PX_TO_PT, (b.y + m) * PX_TO_PT));
            let node = OutlineNode::new(b.title.clone(), dest);
            if b.level == 0 {
                if let Some(g) = group.take() {
                    outline.push_child(g);
                }
                group = Some(node.with_open(true));
            } else if let Some(g) = group.as_mut() {
                g.push_child(node);
            } else {
                outline.push_child(node);
            }
        }
        if let Some(g) = group.take() {
            outline.push_child(g);
        }
        doc.set_outline(outline);
    }

    doc.finish().map_err(|e| format!("serializar PDF: {e:?}"))
}

/// Dibuja sangrado/corte/registro/barras/slug en el margen de medios. `(w,h)` trim,
/// `m` margen de medios (= bleed+crop_len+pad). Todo en rects finos (= líneas) + 1 texto.
fn draw_marks(surface: &mut krilla::surface::Surface, faces: &Faces, w: f32, h: f32, m: f32, mk: &Marks) {
    const BLACK: [u8; 4] = [0, 0, 0, 255];
    let lw = mk.line_w.max(0.2);
    let line = |s: &mut krilla::surface::Surface, x: f32, y: f32, ww: f32, hh: f32| {
        draw_rect(s, &RectFill { x, y, w: ww, h: hh, color: BLACK });
    };
    // Bordes del trim en coordenadas de medios.
    let (l, t, r, b) = (m, m, m + w, m + h);
    let (bl, cl) = (mk.bleed, mk.crop_len);

    // Crop marks: por esquina, una línea vertical (en el borde vertical del trim) y una
    // horizontal (en el borde horizontal), separadas del trim por el sangrado.
    // Esquina sup-izq.
    line(surface, l - lw / 2.0, t - bl - cl, lw, cl);
    line(surface, l - bl - cl, t - lw / 2.0, cl, lw);
    // Sup-der.
    line(surface, r - lw / 2.0, t - bl - cl, lw, cl);
    line(surface, r + bl, t - lw / 2.0, cl, lw);
    // Inf-izq.
    line(surface, l - lw / 2.0, b + bl, lw, cl);
    line(surface, l - bl - cl, b - lw / 2.0, cl, lw);
    // Inf-der.
    line(surface, r - lw / 2.0, b + bl, lw, cl);
    line(surface, r + bl, b - lw / 2.0, cl, lw);

    // Marcas de registro (diana): centradas en cada lado, en la zona de marcas.
    if mk.registration {
        let off = bl + cl * 0.5;
        let reg = |s: &mut krilla::surface::Surface, cx: f32, cy: f32| draw_reg(s, cx, cy, cl * 0.9, lw);
        reg(surface, l + w / 2.0, t - off);
        reg(surface, l + w / 2.0, b + off);
        reg(surface, l - off, t + h / 2.0);
        reg(surface, r + off, t + h / 2.0);
    }

    // Barra de control de color: muestras en el margen inferior, desde el borde del trim.
    if mk.color_bars {
        const BARS: [[u8; 4]; 8] = [
            [0, 174, 239, 255], [236, 0, 140, 255], [255, 242, 0, 255], [0, 0, 0, 255], // C M Y K
            [64, 64, 64, 255], [128, 128, 128, 255], [192, 192, 192, 255], [255, 255, 255, 255], // grises
        ];
        let sw = (cl * 0.6).max(8.0);
        let gap = 2.0;
        let y = b + bl + (cl - sw).max(0.0) * 0.5;
        for (i, c) in BARS.iter().enumerate() {
            let x = l + i as f32 * (sw + gap);
            draw_rect(surface, &RectFill { x, y, w: sw, h: sw, color: *c });
            // Filo fino para que el blanco/amarillo se distingan del papel.
            for e in [RectFill { x, y, w: sw, h: lw, color: BLACK }, RectFill { x, y: y + sw - lw, w: sw, h: lw, color: BLACK }, RectFill { x, y, w: lw, h: sw, color: BLACK }, RectFill { x: x + sw - lw, y, w: lw, h: sw, color: BLACK }] {
                draw_rect(surface, &e);
            }
        }
    }

    // Slug: texto identificador fuera del trim (margen inferior derecho).
    if !mk.slug.trim().is_empty() {
        let size = 7.0;
        surface.set_fill(Some(fill_of([90, 90, 90], 255)));
        surface.draw_text(Point::from_xy(r - 1.0, b + bl + cl + 4.0), faces.regular.clone(), size, &mk.slug, false, TextDirection::Auto);
    }
}

/// Diana de registro: cruz + cuadro, todo en rects finos. `size` = diámetro aprox.
fn draw_reg(s: &mut krilla::surface::Surface, cx: f32, cy: f32, size: f32, lw: f32) {
    const BLACK: [u8; 4] = [0, 0, 0, 255];
    let half = size * 0.5;
    // Cruz.
    draw_rect(s, &RectFill { x: cx - half, y: cy - lw / 2.0, w: size, h: lw, color: BLACK });
    draw_rect(s, &RectFill { x: cx - lw / 2.0, y: cy - half, w: lw, h: size, color: BLACK });
    // Cuadro (4 lados) a 0.55 del tamaño.
    let q = size * 0.55;
    let (qx, qy) = (cx - q / 2.0, cy - q / 2.0);
    for e in [
        RectFill { x: qx, y: qy, w: q, h: lw, color: BLACK },
        RectFill { x: qx, y: qy + q - lw, w: q, h: lw, color: BLACK },
        RectFill { x: qx, y: qy, w: lw, h: q, color: BLACK },
        RectFill { x: qx + q - lw, y: qy, w: lw, h: q, color: BLACK },
    ] {
        draw_rect(s, &e);
    }
}
