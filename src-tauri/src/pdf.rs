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

use crate::engine::FontCatalog;

/// Una palabra/segmento de texto en su posición (x, baseline) — baseline ya resuelto.
pub struct TextRun {
    pub text: String,
    pub x: f32,
    pub baseline: f32,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub color: [u8; 3],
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

/// Construye el PDF completo. `w`/`h` en unidades del motor (= puntos PDF).
/// `cat` = catálogo de fuentes (mismas faces que midió el `Typesetter`).
pub fn build_pdf(w: f32, h: f32, pages: Vec<PageOps>, cat: &FontCatalog) -> Result<Vec<u8>, String> {
    let faces = load_faces(cat)?;
    let mut doc = Document::new();

    for pg in pages {
        let settings = PageSettings::from_wh(w, h).ok_or("tamaño de página inválido")?;
        let mut page = doc.start_page_with(settings);
        let mut surface = page.surface();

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
            let face = faces.pick(t.bold, t.italic).clone();
            surface.draw_text(Point::from_xy(t.x, t.baseline), face, t.size, &t.text, false, TextDirection::Auto);
        }
        for r in &pg.over_rects {
            draw_rect(&mut surface, r);
        }

        surface.finish();
        page.finish();
    }

    doc.finish().map_err(|e| format!("serializar PDF: {e:?}"))
}
