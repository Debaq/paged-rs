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
    /// Running header: el título de la SECCIÓN (subunidad genérica) del capítulo. El
    /// motor no sabe qué es: lo provee `Chapter.section_title`. Uso típico: sección en
    /// verso, capítulo en recto.
    SectionTitle,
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

/// Folio en el MARGEN EXTERIOR (lateral), en vez de (o además de) header/footer.
/// Outer = derecha en recto (impar), izquierda en verso (par): se espeja por paridad.
/// `vpos` lo posiciona verticalmente. Texto horizontal (sin rotar).
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct SideBandConfig {
    pub enabled: bool,
    /// Qué se muestra (normalmente `PageNumber`, pero sirve cualquier campo).
    pub field: FieldKind,
    /// Posición vertical dentro del imprimible: 0.0 = arriba, 0.5 = centro, 1.0 = abajo.
    pub vpos: f32,
}

impl Default for SideBandConfig {
    fn default() -> Self {
        Self { enabled: false, field: FieldKind::PageNumber, vpos: 0.5 }
    }
}

/// Configuración global de folios.
#[derive(Clone, Debug, Deserialize)]
pub struct FolioConfig {
    pub enabled: bool,
    pub header_h: f32,
    pub footer_h: f32,
    /// Tamaño de fuente de los folios (header/footer/lateral), en px. 0 = usa el del
    /// cuerpo (compat). El leading se escala conservando la razón del cuerpo.
    #[serde(default)]
    pub folio_size: f32,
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
    /// Folio en el margen exterior (lateral). Default: desactivado (compat total).
    #[serde(default)]
    pub side: SideBandConfig,
    /// Pasa TODO el texto de folios a MAYÚSCULAS (header/footer/lateral).
    #[serde(default)]
    pub uppercase: bool,
    /// `FixedText` distinto por paridad: recto (impar) / verso (par). Vacío → cae a
    /// `fixed_text` (compat). Para "título de libro en verso, capítulo en recto", etc.
    #[serde(default)]
    pub fixed_recto: String,
    #[serde(default)]
    pub fixed_verso: String,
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
    /// Título de la SECCIÓN (subunidad genérica) a la que pertenece este capítulo.
    /// El motor no lo interpreta; lo muestra `FieldKind::SectionTitle` en el folio.
    /// Vacío = sin sección.
    #[serde(default)]
    pub section_title: String,
    /// Etiqueta de AGRUPACIÓN genérica para el índice (ToC): capítulos consecutivos con
    /// el mismo `group_label` no vacío forman un grupo con su encabezado. Vacío = sin grupo.
    #[serde(default)]
    pub group_label: String,
    /// Si false, este capítulo NO aparece como entrada del índice (ToC). Default true
    /// (compat). Lo usa el adapter para excluir matter (prólogo/epílogo) cuando se pide.
    #[serde(default = "default_true")]
    pub show_in_toc: bool,
    /// Si false, este capítulo NO lleva la letra capital aunque la opción esté activa.
    /// Default true (compat). El adapter lo apaga para matter no-narrativo (otros libros,
    /// agradecimientos, sobre el autor…): la capital es un recurso de apertura narrativa.
    #[serde(default = "default_true")]
    pub allow_capital: bool,
    /// Número MOSTRADO en el rótulo de apertura del libro entero (ruta de export). Si
    /// `Some(n)`, el rótulo usa `n`; si `None`, cae al índice del capítulo + 1 (compat).
    /// Lo necesita la ruta `render_document_pdf`, que numeraba por POSICIÓN en el array y
    /// por eso contaba el matter (prólogo/epílogo/otros libros) como capítulos.
    #[serde(default)]
    pub opening_number: Option<i32>,
    /// Si true, este capítulo es MATTER: su rótulo de apertura muestra solo el título
    /// (su nombre, p.ej. "Prólogo") SIN número ni etiqueta "Capítulo". Default false
    /// (compat). El adapter lo enciende para prólogo/epílogo/otros libros/agradecimientos.
    #[serde(default)]
    pub opening_unnumbered: bool,
}

fn default_lang() -> String {
    "es".to_string()
}

fn default_true() -> bool {
    true
}

/// Datos de la página que el folio necesita (los produce el orquestador a partir del
/// PageLayout del motor).
pub struct PageMeta {
    /// Número MOSTRADO en el folio (puede diferir de la hoja física: numeración dual,
    /// front matter en romanos reiniciado, cuerpo en árabes desde 1…).
    pub number: i32,
    /// Paridad recto/verso de la HOJA FÍSICA (no del número mostrado). Desacoplada para
    /// que el espejo interior/exterior no dependa de la numeración dual.
    pub recto: bool,
    pub chapter_title: String,
    /// Título de sección de la página (subunidad genérica). Vacío = sin sección.
    pub section_title: String,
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
    let s = match kind {
        FieldKind::None => String::new(),
        FieldKind::PageNumber => meta.number.to_string(),
        FieldKind::BookTitle => cfg.book_title.clone(),
        FieldKind::Author => cfg.author.clone(),
        FieldKind::ChapterTitle => meta.chapter_title.clone(),
        FieldKind::SectionTitle => meta.section_title.clone(),
        // Texto fijo por paridad: recto/verso si están seteados, si no el genérico.
        FieldKind::FixedText => {
            let by_parity = if meta.recto { &cfg.fixed_recto } else { &cfg.fixed_verso };
            if by_parity.trim().is_empty() { cfg.fixed_text.clone() } else { by_parity.clone() }
        }
    };
    if cfg.uppercase { s.to_uppercase() } else { s }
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
    let recto = meta.recto; // paridad de la hoja física (no del número mostrado)

    let show_header = !(meta.is_chapter_start && cfg.hide_header_on_chapter_start);
    if show_header && cfg.header_h > 0.0 {
        push_band(&mut out, &cfg.header, cfg.header_band(page, recto), recto, meta, cfg);
    }
    let show_footer = !(meta.is_chapter_start && cfg.hide_footer_on_chapter_start);
    if show_footer && cfg.footer_h > 0.0 {
        push_band(&mut out, &cfg.footer, cfg.footer_band(page, recto), recto, meta, cfg);
    }
    if let Some(l) = side_folio_line(cfg, page, meta) {
        out.push(l);
    }
    out
}

/// La línea del NÚMERO DE PÁGINA (si se muestra en esta hoja), con su banda y alineación.
/// La usa el render para centrar el "folio decorado" sobre el número. Busca en header,
/// luego footer, luego folio lateral; respeta las mismas reglas de omisión.
pub fn page_number_line(cfg: &FolioConfig, page: &PageConfig, meta: &PageMeta) -> Option<FolioLine> {
    if !cfg.enabled || meta.is_blank {
        return None;
    }
    let recto = meta.recto;
    let find = |b: &BandConfig, band: Rectf| -> Option<FolioLine> {
        band_items(b, recto)
            .into_iter()
            .find(|(k, _)| *k == FieldKind::PageNumber)
            .map(|(_, align)| FolioLine { text: field_text(FieldKind::PageNumber, meta, cfg), align, band })
    };
    let show_header = !(meta.is_chapter_start && cfg.hide_header_on_chapter_start);
    if show_header && cfg.header_h > 0.0 {
        if let Some(l) = find(&cfg.header, cfg.header_band(page, recto)) {
            return Some(l);
        }
    }
    let show_footer = !(meta.is_chapter_start && cfg.hide_footer_on_chapter_start);
    if show_footer && cfg.footer_h > 0.0 {
        if let Some(l) = find(&cfg.footer, cfg.footer_band(page, recto)) {
            return Some(l);
        }
    }
    if cfg.side.enabled && cfg.side.field == FieldKind::PageNumber {
        return side_folio_line(cfg, page, meta);
    }
    None
}

/// Línea de folio en el margen EXTERIOR (lateral). La franja exterior depende de la
/// paridad: en recto está a la derecha del cuerpo, en verso a la izquierda. El texto se
/// centra en esa franja y se ubica verticalmente con `vpos`. Reusa el mismo `FolioLine`
/// que header/footer → lo coloca `layout_folio` sin ramas nuevas en el render.
fn side_folio_line(cfg: &FolioConfig, page: &PageConfig, meta: &PageMeta) -> Option<FolioLine> {
    let s = &cfg.side;
    if !s.enabled {
        return None;
    }
    let text = field_text(s.field, meta, cfg);
    if text.trim().is_empty() {
        return None;
    }
    // Franja del margen exterior según paridad (recto = derecha, verso = izquierda).
    let (x, w) = if meta.recto {
        let x0 = page.body_right(true); // borde exterior del cuerpo en recto
        (x0, page.width - x0)
    } else {
        (0.0, page.body_left(false)) // margen exterior izquierdo en verso
    };
    let (top, bottom) = (page.printable_top(), page.printable_bottom());
    let cy = top + s.vpos.clamp(0.0, 1.0) * (bottom - top); // centro vertical pedido
    let band = Rectf { x, y: cy - page.line_height / 2.0, w, h: page.line_height };
    Some(FolioLine { text, align: HAlign::Center, band })
}
