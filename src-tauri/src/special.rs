//! Páginas especiales (front/back matter): portada, legal, dedicatoria, índice,
//! colofón, blancas, etc. NO fluyen texto: son una PILA de elementos (reusa el rótulo
//! componible de `opening`) anclada arriba/centro/abajo del cuerpo, con override de
//! folio (ninguno/romano/árabe) y opción de arrancar en recto.
//!
//! Invariante: el motor (engine) solo las cuenta como hojas físicas (para la paridad
//! recto/verso y la numeración) e inserta la blanca de `force_recto` si hace falta. El
//! dibujo del contenido es puro render, como los folios y el rótulo de apertura.

use serde::Deserialize;

use crate::layout::{ObjectFit, Rectf};
use crate::opening::LabelElement;

/// Tipo semántico de la página (lo usa el frontend; el motor solo distingue `Blank`).
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpecialKind {
    Cover,
    Title,
    Legal,
    Dedication,
    Epigraph,
    Toc,
    Foreword,
    Afterword,
    Acknowledgments,
    Colophon,
    Blank,
    Custom,
}

/// Folio (número de página) en una página especial.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FolioMode {
    /// Sin número (portada, legal, blancas…).
    None,
    /// Romanos en minúscula (i, ii, iii…) — convención del front matter.
    Roman,
    /// Árabes (1, 2, 3…).
    Arabic,
}

/// Anclaje vertical de la pila de elementos dentro del cuerpo.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VBlock {
    Top,
    Center,
    Bottom,
}

/// Una página especial. `before_chapter` la posiciona en el libro:
///   - `0`                → antes de TODO (front matter clásico),
///   - `k` en `1..len`    → entre el capítulo `k-1` y el `k`,
///   - `>= chapters.len()`→ después de TODO (back matter).
/// Varias en el mismo punto conservan el orden del array.
#[derive(Clone, Debug, Deserialize)]
pub struct SpecialPage {
    pub kind: SpecialKind,
    pub before_chapter: usize,
    /// Pila de elementos (reusa el rótulo componible de `opening`). Un `Rule` con texto
    /// se dibuja como línea de texto libre (título, autor, ISBN…); vacío = filete.
    #[serde(default)]
    pub elements: Vec<LabelElement>,
    pub block: VBlock,
    pub folio: FolioMode,
    /// Forzar arranque en recto (impar): inserta una blanca si la hoja actual es verso.
    #[serde(default)]
    pub force_recto: bool,
    /// Imagen a página completa (portada ilustrada, lámina). Vacío = sin imagen.
    #[serde(default)]
    pub image_src: String,
    /// Cómo encaja la imagen en su caja (default `Cover`: llena recortando).
    #[serde(default = "default_fit")]
    pub image_fit: ObjectFit,
    /// `true` = imagen a sangre (toda la hoja); `false` = dentro del cuerpo (con márgenes).
    #[serde(default)]
    pub image_bleed: bool,
    /// Cuántas hojas físicas ocupa este special. Normalmente 1; el ToC lo expande cuando
    /// sus entradas no caben en una hoja. El motor lo calcula para `Toc` (ver
    /// `render::paginate`/`render_document`); para el resto se respeta el valor dado.
    #[serde(default = "default_page_span")]
    pub page_span: usize,
    /// Idioma de la página (código: "es"/"en"/"fr"/"de"/"it"/"pt"). Lo usa el render de
    /// sus `elements` para `ElemKind::Words` (número en palabras). Default "es".
    #[serde(default = "default_lang")]
    pub lang: String,
    /// Tamaño de fuente de las ENTRADAS del índice (ToC), en px. 0 = usa el del cuerpo
    /// (compat). Afecta líneas de entrada, líderes de puntos y la paginación del ToC; el
    /// leading se escala conservando la razón del cuerpo. Solo aplica a `kind == Toc`.
    #[serde(default)]
    pub toc_size: f32,
    /// ToC: mostrar el número de página (folio) por entrada. Default true. Solo `Toc`.
    #[serde(default = "default_true")]
    pub toc_show_folio: bool,
    /// ToC: estilo de líder entre título y folio (puntos / línea / nada). Solo `Toc`.
    #[serde(default)]
    pub toc_leader: TocLeader,
    /// ToC: sangría (px) de las entradas de capítulo (level 1). Default 0. Solo `Toc`.
    #[serde(default)]
    pub toc_indent: f32,
    /// ToC: multiplicador de interlínea entre entradas. Default 1.0. Solo `Toc`.
    #[serde(default = "default_leading")]
    pub toc_leading_mult: f32,
}

/// Estilo del líder que rellena el hueco entre el título de una entrada del ToC y su folio.
#[derive(Clone, Copy, Debug, PartialEq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TocLeader {
    /// Puntos: "Título......12" (clásico). Default.
    #[default]
    Dots,
    /// Línea fina continua entre título y folio.
    Line,
    /// Sin líder (solo título y folio, o solo título si el folio está oculto).
    None,
}

fn default_fit() -> ObjectFit {
    ObjectFit::Cover
}

fn default_page_span() -> usize {
    1
}

fn default_lang() -> String {
    "es".to_string()
}

fn default_true() -> bool {
    true
}

fn default_leading() -> f32 {
    1.0
}

impl SpecialPage {
    /// Una blanca pura no dibuja ni elementos ni folio.
    pub fn is_blank(&self) -> bool {
        self.kind == SpecialKind::Blank
    }
}

/// Alto total de la pila (suma de líneas + espacios). Geometría, no mide texto.
pub fn stack_height(elements: &[LabelElement]) -> f32 {
    elements
        .iter()
        .map(|e| e.space_before + crate::opening::elem_line_height(e.font_size) + e.space_after)
        .sum()
}

/// Y del tope de la pila según el anclaje vertical y el alto del bloque.
pub fn block_top(block: VBlock, body: &Rectf, stack: f32) -> f32 {
    let slack = (body.h - stack).max(0.0);
    match block {
        VBlock::Top => body.y,
        VBlock::Center => body.y + slack / 2.0,
        VBlock::Bottom => body.y + slack,
    }
}

/// Texto del folio según el modo (None = sin folio). Romanos en minúscula.
pub fn folio_text(mode: FolioMode, number: i32) -> Option<String> {
    match mode {
        FolioMode::None => None,
        FolioMode::Roman => Some(crate::opening::roman(number.max(0) as usize).to_lowercase()),
        FolioMode::Arabic => Some(number.to_string()),
    }
}
