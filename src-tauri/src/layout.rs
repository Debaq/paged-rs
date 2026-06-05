//! Geometría de la hoja. Dos responsabilidades, separadas a propósito:
//!
//!  1. `image_rect_for_position`: convierte una posición 1-9 + paddings en un
//!     rectángulo concreto. Aquí —y SOLO aquí— viven las 9 posiciones.
//!  2. `line_segments`: dado un rectángulo de exclusión ARBITRARIO, calcula los
//!     segmentos de texto disponibles en una banda horizontal. No sabe nada de
//!     posiciones; solo intersecta. El motor de líneas usa esto y nunca ramifica
//!     por posición.
//!
//! Unidades = píxeles del lienzo (1 unidad = 1 px). Origen arriba-izquierda,
//! +x derecha, +y abajo.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Rectf {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rectf {
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
}

/// Márgenes por lado para encuadernado. Cada lado es opcional; si está ausente
/// cae al `margin` uniforme de `PageConfig` (compat hacia atrás total).
///   - `inner` = lado del lomo (interior), `outer` = lado de corte (exterior).
///   - inner/outer se ESPEJAN por paridad recto/verso (ver `body_left/right`).
///   - top/bottom NO espejan: directos.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct Margins {
    pub top: Option<f32>,
    pub bottom: Option<f32>,
    pub inner: Option<f32>,
    pub outer: Option<f32>,
}

/// Configuración de página. `margin` es el margen uniforme (fallback); `margins`
/// permite overrides por lado para encuadernado (inner/outer espejados).
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct PageConfig {
    pub width: f32,
    pub height: f32,
    pub margin: f32,
    pub font_size: f32,
    pub line_height: f32,
    /// Overrides por lado. Default: todos None → comportamiento uniforme idéntico.
    #[serde(default)]
    pub margins: Margins,
}

impl PageConfig {
    // --- Márgenes resueltos por lado (fallback al uniforme `margin`) ---
    fn margin_top(&self) -> f32 {
        self.margins.top.unwrap_or(self.margin)
    }
    fn margin_bottom(&self) -> f32 {
        self.margins.bottom.unwrap_or(self.margin)
    }
    fn margin_inner(&self) -> f32 {
        self.margins.inner.unwrap_or(self.margin)
    }
    fn margin_outer(&self) -> f32 {
        self.margins.outer.unwrap_or(self.margin)
    }

    /// Borde izquierdo del cuerpo según paridad. RECTO(impar): izq=inner (lomo a
    /// la izquierda). VERSO(par): izq=outer (espejado).
    pub fn body_left(&self, recto: bool) -> f32 {
        if recto {
            self.margin_inner()
        } else {
            self.margin_outer()
        }
    }
    /// Borde derecho del cuerpo según paridad. RECTO: der=outer; VERSO: der=inner.
    pub fn body_right(&self, recto: bool) -> f32 {
        self.width
            - if recto {
                self.margin_outer()
            } else {
                self.margin_inner()
            }
    }

    // --- API conservada: con `margins` por defecto (None) es IDÉNTICA a antes.
    // Delegan al caso recto/uniforme (inner = margin cuando no hay override).
    pub fn printable_left(&self) -> f32 {
        self.body_left(true)
    }
    pub fn printable_right(&self) -> f32 {
        self.body_right(true)
    }
    pub fn printable_top(&self) -> f32 {
        self.margin_top()
    }
    pub fn printable_bottom(&self) -> f32 {
        self.height - self.margin_bottom()
    }
    pub fn printable_rect(&self) -> Rectf {
        self.body_rect(true)
    }
    /// Área imprimible ESPEJADA por paridad: x/ancho usan `body_left/right(recto)`,
    /// top/bottom no espejan. Es lo que deben usar los elementos que se dibujan por
    /// hoja (recuadro guía, anclaje de imágenes, capital) para no desalinear en verso.
    pub fn body_rect(&self, recto: bool) -> Rectf {
        Rectf {
            x: self.body_left(recto),
            y: self.printable_top(),
            w: self.body_right(recto) - self.body_left(recto),
            h: self.printable_bottom() - self.printable_top(),
        }
    }

    /// Zona reservada de cabecera, dentro del margen superior. Aún no se usa para
    /// contenido; existe para que el overlay de debug marque dónde irá el header.
    pub fn header_zone(&self) -> Rectf {
        let h = (self.margin * 0.6).min(self.line_height).max(1.0);
        Rectf {
            x: self.printable_left(),
            y: (self.margin - h) / 2.0,
            w: self.printable_right() - self.printable_left(),
            h,
        }
    }

    /// Zona reservada de pie, dentro del margen inferior.
    pub fn footer_zone(&self) -> Rectf {
        let h = (self.margin * 0.6).min(self.line_height).max(1.0);
        Rectf {
            x: self.printable_left(),
            y: self.height - (self.margin + h) / 2.0,
            w: self.printable_right() - self.printable_left(),
            h,
        }
    }
}

/// Ancla el punto N de la imagen al punto N del área imprimible y aplica padding.
///
/// Grid 3x3, posiciones numeradas 1-9 (izq→der, arriba→abajo); 5 = centro.
///   col = (pos-1) % 3  -> 0 izq, 1 centro, 2 der
///   row = (pos-1) / 3  -> 0 arriba, 1 medio, 2 abajo
///
/// CONVENCIÓN DE SIGNO DE PADDING (núcleo del modelo): el padding positivo
/// SIEMPRE empuja la imagen "hacia el centro del área imprimible".
///   - Columna izquierda  (col 0): +pad_x mueve a la DERECHA  (hacia el centro).
///   - Columna derecha    (col 2): +pad_x mueve a la IZQUIERDA (hacia el centro).
///   - Fila superior      (row 0): +pad_y mueve hacia ABAJO    (hacia el centro).
///   - Fila inferior      (row 2): +pad_y mueve hacia ARRIBA   (hacia el centro).
///   - Centro (col/row 1): "hacia el centro" es degenerado (ya está centrado),
///     así que ahí +pad se interpreta como +eje (derecha / abajo). Documentado.
/// Ancla (w,h) al punto `position` de la caja [left,right]×[top,bottom] y aplica
/// padding con la convención de signo "hacia el centro = positivo".
///   col = (pos-1)%3 -> 0 izq, 1 centro, 2 der;  row = (pos-1)/3 -> 0 arriba…
///   - col izq (0): +pad_x mueve a la DERECHA (hacia el centro); col der (2): izq.
///   - row arriba (0): +pad_y mueve ABAJO; row abajo (2): arriba.
///   - centro (1): "hacia el centro" es degenerado -> +pad = +eje (der/abajo).
/// El modo CAJA usa la caja imprimible; SANGRE usa la caja física de la hoja.
/// Misma matemática para ambas: solo cambia la caja de anclaje.
fn anchor_in_box(
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
    position: u8,
    w: f32,
    h: f32,
    pad_x: f32,
    pad_y: f32,
) -> Rectf {
    let pos = position.clamp(1, 9);
    let col = (pos - 1) % 3;
    let row = (pos - 1) / 3;

    let base_x = match col {
        0 => left,
        1 => (left + right) / 2.0 - w / 2.0,
        _ => right - w,
    };
    let base_y = match row {
        0 => top,
        1 => (top + bottom) / 2.0 - h / 2.0,
        _ => bottom - h,
    };
    let sx = match col {
        0 => 1.0,
        2 => -1.0,
        _ => 1.0,
    };
    let sy = match row {
        0 => 1.0,
        2 => -1.0,
        _ => 1.0,
    };

    Rectf { x: base_x + sx * pad_x, y: base_y + sy * pad_y, w, h }
}

/// Ancla la imagen al ÁREA IMPRIMIBLE (modo CAJA).
pub fn image_rect_for_position(
    page: &PageConfig,
    position: u8,
    img_w: f32,
    img_h: f32,
    pad_x: f32,
    pad_y: f32,
    recto: bool,
) -> Rectf {
    anchor_in_box(
        page.body_left(recto),
        page.body_right(recto),
        page.printable_top(),
        page.printable_bottom(),
        position,
        img_w,
        img_h,
        pad_x,
        pad_y,
    )
}

/// Tipos de imagen del banco. TODOS terminan en un `Rectf` que alimenta el MISMO
/// `line_segments`; el motor de líneas no distingue entre ellos. Cada brazo solo
/// cambia la FORMA del rect (o la caja de anclaje), nunca el flujo de texto.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageMode {
    /// Rect anclado en el área imprimible; el texto lo rodea (1 o 2 segmentos).
    Box,
    /// Ancho completo del área imprimible: en su banda salen 0 segmentos; el
    /// texto continúa arriba y abajo. Posición vertical por la fila de `position`.
    Block,
    /// Cubre toda el área imprimible: 0 segmentos en todas las bandas (sin texto).
    FullPage,
    /// Full-bleed: anclado a la hoja FÍSICA (ignora márgenes, puede salirse).
    Bleed,
    /// Página completa a sangre: cubre TODA la hoja física (0,0,W,H), sin margen.
    PageBleed,
}

/// Produce el rect de la imagen según el modo.
pub fn image_rect(
    page: &PageConfig,
    mode: ImageMode,
    position: u8,
    img_w: f32,
    img_h: f32,
    pad_x: f32,
    pad_y: f32,
    recto: bool,
) -> Rectf {
    match mode {
        ImageMode::Box => image_rect_for_position(page, position, img_w, img_h, pad_x, pad_y, recto),
        ImageMode::Block => {
            // Ancho = área imprimible (=> 0 segmentos en su banda). Alto = img_h.
            let pl = page.body_left(recto);
            let pr = page.body_right(recto);
            let pt = page.printable_top();
            let pb = page.printable_bottom();
            let row = (position.clamp(1, 9) - 1) / 3;
            let y0 = match row {
                0 => pt,
                1 => (pt + pb) / 2.0 - img_h / 2.0,
                _ => pb - img_h,
            };
            let sy = match row {
                0 => 1.0,
                2 => -1.0,
                _ => 1.0,
            };
            Rectf { x: pl, y: y0 + sy * pad_y, w: pr - pl, h: img_h }
        }
        ImageMode::FullPage => page.body_rect(recto),
        ImageMode::Bleed => {
            anchor_in_box(0.0, page.width, 0.0, page.height, position, img_w, img_h, pad_x, pad_y)
        }
        // PageBleed cubre toda la hoja física; posición/padding no aplican.
        ImageMode::PageBleed => Rectf { x: 0.0, y: 0.0, w: page.width, h: page.height },
    }
}

/// Gutter de exclusión (el usuario lo llama "SWAP"): borde de respeto, en px, que
/// rodea la imagen y que el texto NO debe tocar. Separa el rect VISUAL (lo que se
/// dibuja) del rect de EXCLUSIÓN (lo que ve `line_segments`). Por lado para permitir
/// asimetría barata.
///   swap == gutter de exclusión  (misma cosa, dos nombres).
#[derive(Clone, Copy, Debug, Default, Deserialize)]
pub struct Gutter {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Gutter {
    pub fn uniform(v: f32) -> Self {
        Gutter { top: v, right: v, bottom: v, left: v }
    }
}

/// Dónde va el caption respecto a la imagen a página completa.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptionSide {
    None,
    Top,
    Bottom,
}

/// Estilo de filete del marco. Solo afecta el DIBUJO; la geometría del texto la fija
/// `place_image` vía la exclusión (que envuelve también el marco).
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrameStyle {
    None,
    /// Una línea, grosor = `thin`.
    Single,
    /// Dos líneas paralelas de grosor `thin`, separadas por `sep`.
    DoubleRule,
    /// Regla inglesa: una fina (`thin`) y una gruesa (`thick`) con separación `sep`;
    /// `thick_outside` pone la gruesa afuera.
    Scotch,
    /// Triple filete fina-gruesa-fina con separación `sep`.
    Triple,
    /// Filete simple con esquinas en inglete (45°), grosor `thin`.
    Mitre,
    /// Solo 4 esquinas en L de largo `bracket_len`, grosor `thin`.
    Brackets,
}

/// Parámetros del marco. Se dibuja a `offset` del borde de la imagen y crece HACIA
/// AFUERA. Color configurable. Las primitivas son todas de línea (sin assets).
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct FrameSpec {
    pub style: FrameStyle,
    pub offset: f32,
    pub thin: f32,
    pub thick: f32,
    pub sep: f32,
    pub thick_outside: bool,
    pub bracket_len: f32,
    pub color: [u8; 3],
}

impl FrameSpec {
    /// Cuánto se extiende el marco HACIA AFUERA desde su línea interior (px).
    pub fn footprint(&self) -> f32 {
        match self.style {
            FrameStyle::None => 0.0,
            FrameStyle::Single | FrameStyle::Mitre | FrameStyle::Brackets => self.thin,
            FrameStyle::DoubleRule => 2.0 * self.thin + self.sep,
            FrameStyle::Scotch => self.thin + self.sep + self.thick,
            FrameStyle::Triple => 2.0 * self.thin + self.thick + 2.0 * self.sep,
        }
    }

    /// Extensión total offset+marco desde el borde de la imagen (la exclusión la suma).
    pub fn outward(&self) -> f32 {
        if self.style == FrameStyle::None {
            0.0
        } else {
            self.offset + self.footprint()
        }
    }
}

/// Cómo encaja la imagen real dentro de su caja `visual` (estilo CSS object-fit).
#[derive(Clone, Copy, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectFit {
    /// Estira el src completo a la caja (deforma). Comportamiento histórico.
    #[default]
    Fill,
    /// Encaja entero respetando aspecto (letterbox: puede dejar margen).
    Contain,
    /// Llena la caja respetando aspecto (recorta lo que sobra).
    Cover,
}

/// Dirección de apilado de un GRUPO de insertos (mismos `page`+`position`). El grupo
/// toma la dirección/gap de su PRIMER miembro (orden del array).
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum StackDir {
    /// Uno debajo de otro (caso estándar en libros).
    #[default]
    Vertical,
    /// Uno al lado de otro.
    Horizontal,
}

fn default_stack_gap() -> f32 {
    16.0
}

/// Especificación de imagen que llega del frontend.
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct ImageSpec {
    pub mode: ImageMode,
    pub position: u8,
    pub w: f32,
    pub h: f32,
    pub pad_x: f32,
    pub pad_y: f32,
    /// Gutter de exclusión / "swap": borde de respeto. POR LADO (preparado para 4
    /// lados independientes; el frontend hoy expone 2 ejes X/Y con candado).
    pub gutter: Gutter,
    pub frame: FrameSpec,
    pub caption_side: CaptionSide,
    /// Cómo escala la imagen dentro de su caja. Default `Fill` (= histórico).
    #[serde(default)]
    pub object_fit: ObjectFit,
    /// Dirección de apilado cuando varios insertos comparten `page`+`position`.
    #[serde(default)]
    pub stack_dir: StackDir,
    /// Separación (px) entre imágenes apiladas del mismo grupo. Default 16.
    #[serde(default = "default_stack_gap")]
    pub stack_gap: f32,
}

/// Resultado geométrico. El motor solo consume `exclusion`. Capas de adentro afuera:
/// `visual` (imagen) → offset → `frame_rect` (línea interior del marco) → marco →
/// swap → `exclusion` (lo que ve line_segments) → texto.
#[derive(Clone, Copy, Debug)]
pub struct ImagePlacement {
    pub visual: Rectf,
    pub frame_rect: Rectf,
    pub exclusion: Rectf,
    pub base: Rectf,
    pub caption: Option<Rectf>,
    pub frame: FrameSpec,
}

fn inflate_sides(r: &Rectf, left: f32, right: f32, top: f32, bottom: f32) -> Rectf {
    Rectf { x: r.x - left, y: r.y - top, w: r.w + left + right, h: r.h + top + bottom }
}

fn inflate_uniform(r: &Rectf, v: f32) -> Rectf {
    inflate_sides(r, v, v, v, v)
}

/// Resuelve toda la geometría. EL MARCO CUENTA PARA COLOCAR EL OBJETO: se ancla el
/// BLOQUE EXTERIOR (imagen + offset + marco) dentro del área imprimible y la imagen se
/// deriva hacia adentro, de modo que el marco queda SIEMPRE dentro del imprimible (no
/// se sale al margen). El motor solo consume `exclusion`, que envuelve imagen + offset
/// + marco + swap.
pub fn place_image(page: &PageConfig, spec: &ImageSpec, recto: bool) -> ImagePlacement {
    let pr = page.body_rect(recto);
    let no_frame = spec.frame.style == FrameStyle::None;
    let offset = if no_frame { 0.0 } else { spec.frame.offset };
    let footprint = spec.frame.footprint();
    let fe = if no_frame { 0.0 } else { offset + footprint }; // extensión del marco hacia afuera

    match spec.mode {
        ImageMode::FullPage | ImageMode::PageBleed => {
            // Caption recorta una banda del imprimible.
            let cap_h = if spec.caption_side == CaptionSide::None { 0.0 } else { page.line_height * 1.8 };
            let (pregion, caption) = match spec.caption_side {
                CaptionSide::None => (pr, None),
                CaptionSide::Top => {
                    let band = Rectf { x: pr.x, y: pr.y, w: pr.w, h: cap_h };
                    (Rectf { x: pr.x, y: band.bottom(), w: pr.w, h: pr.bottom() - band.bottom() }, Some(band))
                }
                CaptionSide::Bottom => {
                    let band = Rectf { x: pr.x, y: pr.bottom() - cap_h, w: pr.w, h: cap_h };
                    (Rectf { x: pr.x, y: pr.y, w: pr.w, h: band.y - pr.y }, Some(band))
                }
            };
            // El borde EXTERIOR del marco toca el borde del imprimible: la línea interior
            // del marco es `pregion` deflactada por el footprint.
            let frame_rect = inflate_uniform(&pregion, -footprint);
            let visual = if spec.mode == ImageMode::PageBleed {
                // Imagen a sangre (hasta la hoja física), recortada por el caption.
                match spec.caption_side {
                    CaptionSide::None => Rectf { x: 0.0, y: 0.0, w: page.width, h: page.height },
                    CaptionSide::Top => {
                        let yb = pr.y + cap_h;
                        Rectf { x: 0.0, y: yb, w: page.width, h: page.height - yb }
                    }
                    CaptionSide::Bottom => {
                        let yb = pr.bottom() - cap_h;
                        Rectf { x: 0.0, y: 0.0, w: page.width, h: yb }
                    }
                }
            } else {
                // FullPage: la imagen va por dentro del marco.
                inflate_uniform(&frame_rect, -offset)
            };
            ImagePlacement { visual, frame_rect, exclusion: pr, base: visual, caption, frame: spec.frame }
        }
        _ => {
            // Box/Block/Bleed: anclamos el BLOQUE EXTERIOR (imagen + offset + marco) con
            // el tamaño inflado, y deflactamos para obtener la imagen. Así el marco no se
            // sale del imprimible (ni del anclaje del modo).
            let ow = spec.w + 2.0 * fe;
            let oh = spec.h + 2.0 * fe;
            let outer = image_rect(page, spec.mode, spec.position, ow, oh, spec.pad_x, spec.pad_y, recto);
            let base_outer = image_rect(page, spec.mode, spec.position, ow, oh, 0.0, 0.0, recto);
            box_from_outer(spec, outer, base_outer)
        }
    }
}

/// Extensión del marco hacia afuera (offset + footprint) de un inserto box-like.
fn frame_ext(spec: &ImageSpec) -> f32 {
    if spec.frame.style == FrameStyle::None {
        0.0
    } else {
        spec.frame.offset + spec.frame.footprint()
    }
}

/// Deriva la geometría completa (visual/marco/exclusión) de un inserto box-like a partir
/// de su rect EXTERIOR ya anclado (imagen + offset + marco) y del exterior sin pad
/// (`base_outer`, solo para el overlay de debug). Compartido por `place_image` (un solo
/// inserto) y `place_stack` (varios apilados).
fn box_from_outer(spec: &ImageSpec, outer: Rectf, base_outer: Rectf) -> ImagePlacement {
    let no_frame = spec.frame.style == FrameStyle::None;
    let offset = if no_frame { 0.0 } else { spec.frame.offset };
    let fe = frame_ext(spec);
    let g = spec.gutter;
    let visual = inflate_uniform(&outer, -fe);
    let base = inflate_uniform(&base_outer, -fe);
    let frame_rect = inflate_uniform(&visual, offset);
    let exclusion = inflate_sides(&outer, g.left, g.right, g.top, g.bottom);
    ImagePlacement { visual, frame_rect, exclusion, base, caption: None, frame: spec.frame }
}

/// ¿El modo es box-like (anclado por (w,h) en una caja) y por tanto apilable?
pub fn is_stackable(mode: ImageMode) -> bool {
    matches!(mode, ImageMode::Box | ImageMode::Bleed)
}

/// Coloca un GRUPO de insertos box-like que comparten `page`+`position`, repartiéndolos
/// como un bloque (vertical u horizontal) con `stack_gap` entre cada uno, sin solaparse.
/// El bloque entero se ancla por `position` (igual que un inserto suelto); dentro del
/// bloque, el eje cruzado se alinea por la columna/fila de `position`. Dirección y gap
/// salen del PRIMER miembro. Devuelve un placement por spec, en el mismo orden.
pub fn place_stack(page: &PageConfig, specs: &[ImageSpec], recto: bool) -> Vec<ImagePlacement> {
    if specs.len() <= 1 {
        return specs.iter().map(|s| place_image(page, s, recto)).collect();
    }
    let first = &specs[0];
    let dir = first.stack_dir;
    let gap = first.stack_gap.max(0.0);
    let pos = first.position.clamp(1, 9);
    let col = (pos - 1) % 3;
    let row = (pos - 1) / 3;
    let n = specs.len() as f32;

    // Rect exterior (imagen + marco) de cada miembro.
    let outers: Vec<(f32, f32)> = specs
        .iter()
        .map(|s| {
            let fe = frame_ext(s);
            (s.w + 2.0 * fe, s.h + 2.0 * fe)
        })
        .collect();

    let max_w = outers.iter().map(|o| o.0).fold(0.0_f32, f32::max);
    let max_h = outers.iter().map(|o| o.1).fold(0.0_f32, f32::max);
    let sum_w = outers.iter().map(|o| o.0).sum::<f32>();
    let sum_h = outers.iter().map(|o| o.1).sum::<f32>();
    let (bw, bh) = match dir {
        StackDir::Vertical => (max_w, sum_h + gap * (n - 1.0)),
        StackDir::Horizontal => (sum_w + gap * (n - 1.0), max_h),
    };

    // Caja de anclaje del bloque: imprimible (Box) o física (Bleed).
    let (left, right, top, bottom) = match first.mode {
        ImageMode::Bleed => (0.0, page.width, 0.0, page.height),
        _ => (page.body_left(recto), page.body_right(recto), page.printable_top(), page.printable_bottom()),
    };
    let block = anchor_in_box(left, right, top, bottom, pos, bw, bh, first.pad_x, first.pad_y);

    let mut out = Vec::with_capacity(specs.len());
    let mut cx = block.x;
    let mut cy = block.y;
    for (s, &(ow, oh)) in specs.iter().zip(&outers) {
        let outer = match dir {
            StackDir::Vertical => {
                let x = match col {
                    0 => block.x,
                    1 => block.x + (bw - ow) / 2.0,
                    _ => block.x + bw - ow,
                };
                let r = Rectf { x, y: cy, w: ow, h: oh };
                cy += oh + gap;
                r
            }
            StackDir::Horizontal => {
                let y = match row {
                    0 => block.y,
                    1 => block.y + (bh - oh) / 2.0,
                    _ => block.y + bh - oh,
                };
                let r = Rectf { x: cx, y, w: ow, h: oh };
                cx += ow + gap;
                r
            }
        };
        out.push(box_from_outer(s, outer, outer));
    }
    out
}

/// Un tramo horizontal disponible para escribir, en una banda dada.
#[derive(Clone, Copy, Debug)]
pub struct Segment {
    pub start: f32,
    pub end: f32,
}

impl Segment {
    pub fn width(&self) -> f32 {
        self.end - self.start
    }
}

/// Segmentos de texto disponibles en la banda vertical [band_top, band_bottom], dentro
/// de [left, right], restando TODOS los `holes` que la cruzan verticalmente.
///
/// Generalización a N huecos (imagen + capital + …): el motor sigue usando SOLO esta
/// función; añadir una capital es meter un rect más en la lista, no una rama nueva.
/// Devuelve los tramos libres (ancho >= `min_seg_w`), de izquierda a derecha (0..N).
pub fn line_segments(
    left: f32,
    right: f32,
    band_top: f32,
    band_bottom: f32,
    holes: &[Rectf],
    min_seg_w: f32,
) -> Vec<Segment> {
    // Intervalos-x bloqueados por los huecos que cruzan esta banda, recortados a [left,right].
    let mut blocked: Vec<(f32, f32)> = holes
        .iter()
        .filter(|h| h.y < band_bottom && h.bottom() > band_top)
        .map(|h| (h.x.max(left), h.right().min(right)))
        .filter(|&(a, b)| b > a)
        .collect();

    if blocked.is_empty() {
        return vec![Segment { start: left, end: right }];
    }

    blocked.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    // Fusiona intervalos solapados/adyacentes.
    let mut merged: Vec<(f32, f32)> = Vec::new();
    for (a, b) in blocked {
        match merged.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => merged.push((a, b)),
        }
    }

    // Tramos libres entre los bloqueos.
    let mut out = Vec::new();
    let mut x = left;
    for (a, b) in merged {
        if a - x >= min_seg_w {
            out.push(Segment { start: x, end: a });
        }
        x = x.max(b);
    }
    if right - x >= min_seg_w {
        out.push(Segment { start: x, end: right });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> PageConfig {
        PageConfig { width: 900.0, height: 1100.0, margin: 50.0, font_size: 18.0, line_height: 26.0, margins: Default::default() }
    }

    #[test]
    fn band_clear_of_hole_is_full_width() {
        let p = page();
        let hole = Rectf { x: 100.0, y: 500.0, w: 200.0, h: 150.0 };
        let segs = line_segments(p.printable_left(), p.printable_right(), 100.0, 126.0, &[hole], 8.0);
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].start, 50.0);
        assert_eq!(segs[0].end, 850.0);
    }

    #[test]
    fn hole_at_left_edge_gives_right_segment() {
        let p = page();
        // hueco pegado al margen izq (pos 1)
        let hole = Rectf { x: 50.0, y: 50.0, w: 200.0, h: 150.0 };
        let segs = line_segments(p.printable_left(), p.printable_right(), 60.0, 86.0, &[hole], 8.0);
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].start, 250.0);
        assert_eq!(segs[0].end, 850.0);
    }

    #[test]
    fn hole_in_middle_gives_two_segments() {
        let p = page();
        // hueco centrado (pos 5): debe partir en dos
        let hole = Rectf { x: 400.0, y: 50.0, w: 100.0, h: 900.0 };
        let segs = line_segments(p.printable_left(), p.printable_right(), 500.0, 526.0, &[hole], 8.0);
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].end, 400.0);
        assert_eq!(segs[1].start, 500.0);
    }
}
