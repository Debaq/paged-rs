//! Folios: running headers/footers + números de página. Módulo independiente.
//!
//! Invariante: el cuerpo de texto (engine) NO sabe de folios. El cuerpo se confina a
//! la banda vertical [body_top, body_bottom] = imprimible − header − footer (decisión
//! documentada: el cuerpo se ENCOGE para no pisar los folios). Los folios se dibujan
//! después en las bandas reservadas arriba/abajo.

use serde::Deserialize;

use crate::layout::{PageConfig, Rectf};

/// Campo componible que puede ir en una posición del folio.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    None,
    PageNumber,
    BookTitle,
    Author,
    /// Running header: el título del capítulo AL QUE PERTENECE esa página.
    ChapterTitle,
    FixedText,
}

/// Configuración de una banda (header o footer). Tres posiciones; `mirror` activa el
/// modo exterior/interior (espejo por paridad recto/verso):
///   - mirror OFF: `left`→izquierda, `right`→derecha (fijas).
///   - mirror ON:  `left`→INTERIOR, `right`→EXTERIOR (se reflejan según par/impar).
/// `center` siempre va centrado.
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct BandConfig {
    pub left: FieldKind,
    pub center: FieldKind,
    pub right: FieldKind,
    pub mirror: bool,
}

/// Configuración global de folios.
#[derive(Clone, Debug, Deserialize)]
pub struct FolioConfig {
    pub enabled: bool,
    pub header_h: f32,
    pub footer_h: f32,
    /// Número que se muestra en la hoja física 1 (offset de inicio).
    pub number_start: i32,
    pub book_title: String,
    pub author: String,
    pub fixed_text: String,
    /// Capítulos arrancan en recto (impar); puede insertar hoja en blanco.
    pub chapter_start_recto: bool,
    /// La primera hoja de cada capítulo oculta el header (como en libros reales).
    pub hide_header_on_chapter_start: bool,
    pub hide_footer_on_chapter_start: bool,
    pub header: BandConfig,
    pub footer: BandConfig,
}

impl FolioConfig {
    fn h(&self) -> f32 {
        if self.enabled {
            self.header_h
        } else {
            0.0
        }
    }
    fn f(&self) -> f32 {
        if self.enabled {
            self.footer_h
        } else {
            0.0
        }
    }
    /// Tope superior del cuerpo (debajo del header).
    pub fn body_top(&self, page: &PageConfig) -> f32 {
        page.printable_top() + self.h()
    }
    /// Tope inferior del cuerpo (encima del footer).
    pub fn body_bottom(&self, page: &PageConfig) -> f32 {
        page.printable_bottom() - self.f()
    }
    /// Banda de cabecera, paridad-aware: usa los bordes del cuerpo de ESA hoja
    /// (recto/verso) para que el folio no se desalinee del texto cuando inner≠outer.
    pub fn header_band(&self, page: &PageConfig, recto: bool) -> Rectf {
        Rectf {
            x: page.body_left(recto),
            y: page.printable_top(),
            w: page.body_right(recto) - page.body_left(recto),
            h: self.header_h,
        }
    }
    pub fn footer_band(&self, page: &PageConfig, recto: bool) -> Rectf {
        Rectf {
            x: page.body_left(recto),
            y: page.printable_bottom() - self.footer_h,
            w: page.body_right(recto) - page.body_left(recto),
            h: self.footer_h,
        }
    }
}

/// ÚNICA fuente de verdad de paridad recto/verso. La usan los folios Y el cuerpo
/// del texto: si divergen, el bloque y el número de página se espejarían distinto.
///   - recto = página impar (derecha), verso = página par (izquierda).
pub fn number_is_recto(folio_number: i32) -> bool {
    folio_number.rem_euclid(2) == 1
}
/// Paridad de la hoja física `idx0` (0-based) dado el offset de folio `number_start`.
/// Equivale a `number_is_recto(idx0 + number_start)`.
pub fn page_is_recto(idx0: usize, number_start: i32) -> bool {
    number_is_recto(idx0 as i32 + number_start)
}

/// Un capítulo del documento: título (running header) + cuerpo + idioma de guionado.
#[derive(Clone, Debug, Deserialize)]
pub struct Chapter {
    pub title: String,
    pub text: String,
    /// Código de idioma para el guionado ("es" / "en"). Por capítulo.
    #[serde(default = "default_lang")]
    pub lang: String,
    /// Estilos en línea. Vacío = `text` plano como un run regular (compat).
    #[serde(default)]
    pub runs: Vec<crate::engine::StyledRun>,
}

fn default_lang() -> String {
    "es".to_string()
}

/// Datos de la página que el folio necesita (los produce el orquestador a partir del
/// PageLayout del motor).
pub struct PageMeta {
    pub number: i32,
    pub chapter_title: String,
    pub is_chapter_start: bool,
    pub is_blank: bool,
}

/// Alineación horizontal resuelta (tras aplicar paridad).
#[derive(Clone, Copy, PartialEq)]
pub enum HAlign {
    Left,
    Center,
    Right,
}

/// Una línea de folio lista para dibujar.
pub struct FolioLine {
    pub text: String,
    pub align: HAlign,
    pub band: Rectf,
}

fn field_text(kind: FieldKind, meta: &PageMeta, cfg: &FolioConfig) -> String {
    match kind {
        FieldKind::None => String::new(),
        FieldKind::PageNumber => meta.number.to_string(),
        FieldKind::BookTitle => cfg.book_title.clone(),
        FieldKind::Author => cfg.author.clone(),
        FieldKind::ChapterTitle => meta.chapter_title.clone(),
        FieldKind::FixedText => cfg.fixed_text.clone(),
    }
}

/// Resuelve las 3 posiciones de una banda a (campo, alineación) según paridad.
fn band_items(b: &BandConfig, recto: bool) -> [(FieldKind, HAlign); 3] {
    // mirror: left = interior, right = exterior. Exterior = borde de fuera del libro
    // (derecha en recto/impar, izquierda en verso/par).
    let (left_align, right_align) = if b.mirror {
        if recto {
            (HAlign::Left, HAlign::Right) // interior=izq, exterior=der
        } else {
            (HAlign::Right, HAlign::Left) // interior=der, exterior=izq
        }
    } else {
        (HAlign::Left, HAlign::Right)
    };
    [(b.left, left_align), (b.center, HAlign::Center), (b.right, right_align)]
}

fn push_band(out: &mut Vec<FolioLine>, b: &BandConfig, band: Rectf, recto: bool, meta: &PageMeta, cfg: &FolioConfig) {
    for (kind, align) in band_items(b, recto) {
        if kind == FieldKind::None {
            continue;
        }
        let text = field_text(kind, meta, cfg);
        if !text.trim().is_empty() {
            out.push(FolioLine { text, align, band });
        }
    }
}

/// Líneas de folio a dibujar en esta página (aplica reglas de omisión).
pub fn folio_lines(cfg: &FolioConfig, page: &PageConfig, meta: &PageMeta) -> Vec<FolioLine> {
    let mut out = Vec::new();
    if !cfg.enabled || meta.is_blank {
        return out; // páginas en blanco: sin folios
    }
    let recto = number_is_recto(meta.number); // impar = recto (derecha)

    let show_header = !(meta.is_chapter_start && cfg.hide_header_on_chapter_start);
    if show_header && cfg.header_h > 0.0 {
        push_band(&mut out, &cfg.header, cfg.header_band(page, recto), recto, meta, cfg);
    }
    let show_footer = !(meta.is_chapter_start && cfg.hide_footer_on_chapter_start);
    if show_footer && cfg.footer_h > 0.0 {
        push_band(&mut out, &cfg.footer, cfg.footer_band(page, recto), recto, meta, cfg);
    }
    out
}
