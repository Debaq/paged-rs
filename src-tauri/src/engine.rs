//! Motor de líneas mínimo sobre cosmic-text.
//!
//! cosmic-text resuelve shaping (rustybuzz), medición de avances y rasterización
//! de glifos (swash). NO resuelve flujo alrededor de un hueco: su `Buffer` envuelve
//! a un ancho fijo. Por eso el line-breaking lo hacemos aquí, midiendo palabra a
//! palabra con cosmic-text y colocándolas con un greedy que respeta los segmentos.
//!
//! PUNTO CLAVE (párrafo interrumpido, no dos columnas): dentro de una misma banda
//! con 2 segmentos, tratamos [izq]+[der] como UN renglón continuo. Llenamos el izq;
//! cuando una palabra no cabe, NO empezamos párrafo nuevo: esa misma palabra intenta
//! entrar en el segmento derecho de la misma línea. Solo cuando todos los segmentos
//! de la banda están llenos bajamos a la siguiente línea.

use std::collections::HashMap;

use cosmic_text::{
    fontdb, Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, Style, SwashCache, Weight,
};
use std::path::{Path, PathBuf};

use crate::layout::{line_segments, ObjectFit, PageConfig, Rectf};

/// Una palabra (o fragmento guionado) ya colocada. `y` es el TOP de la banda; la
/// métrica de línea (line_height) ubica la baseline dentro de la banda al rasterizar.
/// `soft_hyphen` = true si `text` termina en un guion INSERTADO por el guionado (su
/// remanente continúa en el placement siguiente); el test de continuidad lo usa para
/// reconstruir la palabra original.
#[derive(Clone, Debug)]
pub struct Placement {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub soft_hyphen: bool,
    /// Escala de tamaño relativa al cuerpo (1.0 normal; <1 para versalitas).
    pub scale: f32,
    /// Si true, se dibuja en MAYÚSCULAS (versalita fake).
    pub upper: bool,
    /// Estilo en línea (bold/italic eligen face; underline/strike se dibujan).
    pub style: RunStyle,
    /// true si un espacio de palabra precede a este placement (para el justificado:
    /// solo esos huecos reciben el sobrante; los "glued" no).
    pub space_before: bool,
}

impl Placement {
    fn word(text: String, x: f32, y: f32) -> Self {
        Placement {
            text,
            x,
            y,
            soft_hyphen: false,
            scale: 1.0,
            upper: false,
            style: RunStyle::default(),
            space_before: true,
        }
    }
}

/// El resultado de una hoja. Lleva metadata que el motor SÍ conoce (a qué capítulo
/// pertenece, si es la primera del capítulo, si está en blanco) pero que NO usa para
/// el flujo del cuerpo; los folios la consumen aguas abajo.
pub struct PageLayout {
    pub placements: Vec<Placement>,
    pub has_image: bool,
    pub chapter_index: usize,
    pub is_chapter_start: bool,
    pub is_blank: bool,
    /// Índice de la página especial (front/back matter) que ocupa esta hoja. `None` =
    /// hoja normal de capítulo. El motor no la dibuja; solo la cuenta para paridad/folio.
    pub special: Option<usize>,
    /// Espacio vertical sobrante al pie (ragged bottom) tras empujar viudas/huérfanas.
    pub bottom_gap: f32,
}

/// Empuja una página especial (front/back matter) a `pages`, con su blanca de
/// `force_recto` si la hoja actual es verso. Avanza `physical`. Misma fuente de
/// paridad que el cuerpo y los folios (`folio::number_is_recto`).
fn push_special(pages: &mut Vec<PageLayout>, physical: &mut usize, idx: usize, force_recto: bool, number_start: i32) {
    if force_recto && !crate::folio::number_is_recto((*physical - 1) as i32 + number_start) {
        pages.push(PageLayout {
            placements: Vec::new(),
            has_image: false,
            chapter_index: 0,
            is_chapter_start: false,
            is_blank: true,
            special: None,
            bottom_gap: 0.0,
        });
        *physical += 1;
    }
    pages.push(PageLayout {
        placements: Vec::new(),
        has_image: false,
        chapter_index: 0,
        is_chapter_start: false,
        is_blank: false,
        special: Some(idx),
        bottom_gap: 0.0,
    });
    *physical += 1;
}

/// Cursor de flujo: párrafo, palabra y offset de byte DENTRO de la palabra (>0 cuando
/// una palabra quedó partida por guionado y su remanente sigue en la línea siguiente).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cur {
    para: usize,
    word: usize,
    off: usize,
}

/// Una línea ya compuesta (una banda; en pos 5 abarca 2 segmentos). Lleva los cursores
/// de inicio/fin para poder REVERTIR líneas al paginar (viudas/huérfanas).
struct LineInfo {
    placements: Vec<Placement>,
    start: Cur,
    para_index: usize,
    is_para_last: bool,
    ends_hyphen: bool,
    y: f32,
}

/// Parámetros de calidad del flujo.
#[derive(Clone, Copy)]
pub struct FlowConfig {
    pub justify: bool,
    pub hyphenate: bool,
    pub left_min: usize,
    pub right_min: usize,
    pub max_consec_hyphen: usize,
    /// Mínimo de líneas juntas de un párrafo a cada lado de un corte de página
    /// (2 = evita viudas/huérfanas; 0/1 = desactivado).
    pub widow_orphan_min: usize,
    /// Sangría de PRIMERA LÍNEA de párrafo (px). 0 = sin sangría.
    pub indent: f32,
    /// Espacio vertical EXTRA entre párrafos (px). Reemplaza el viejo `lh*0.45` fijo.
    pub para_gap: f32,
    /// Comillas tipográficas: convierte " ' rectas a “ ” ‘ ’ según contexto.
    pub smart_quotes: bool,
    // Nota: el modo de flujo del hueco (interrumpido/columnas) ya NO vive aquí; es
    // POR INSERTO (InsertGeom.columns) y el motor lo agrega por página.
}

/// Geometría de un inserto para el flujo: a qué hoja va, su rect de exclusión (si es
/// rectangular) o su silueta (huecos por banda).
pub struct InsertGeom<'a> {
    pub page: usize,
    pub exclusion: Rectf,
    pub silhouette: Option<&'a crate::silhouette::Silhouette>,
    /// Este inserto pide flujo en COLUMNAS (toda la izq y luego la der) en su banda.
    pub columns: bool,
}

/// Un capítulo para el flujo: cuerpo + idioma + datos de apertura (capital/sink).
pub struct ChapterFlow {
    pub text: String,
    pub lang: crate::hyphen::DocLang,
    /// body_top de la PRIMERA hoja del capítulo (= body_top normal si no hay apertura;
    /// baja por sink + rótulo + gap si la hay).
    pub first_page_body_top: f32,
    /// Hueco de exclusión de la letra capital en la 1ª hoja (None si no hay capital).
    pub capital_hole: Option<Rectf>,
    /// Versalitas tras la capital (primera palabra/línea), si procede.
    pub scaps: Option<crate::opening::ScapsScope>,
    /// Estilos en línea. VACÍO = usar `text` como un solo run regular (compat).
    /// Si hay runs, son la fuente del contenido (su concatenación == `text`).
    pub runs: Vec<StyledRun>,
}

/// Estilo del separador de escena (corte entre escenas dentro de un capítulo).
#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SceneStyle {
    /// Sin detección: los `***`/`---` se dejan como texto literal (compat).
    None,
    /// Ornamento de texto centrado (`glyph`): "⁂", "* * *", "❦", o cadena custom.
    Glyph,
    /// Solo espacio en blanco extra (sin ornamento).
    Space,
}

/// Config del separador de escena. Detecta párrafos que (sin espacios) son solo
/// separadores `- * _ · • — – ~` repetidos (≥2) y los reemplaza por `glyph`/espacio.
#[derive(Clone, Debug, serde::Deserialize)]
pub struct SceneBreakConfig {
    pub style: SceneStyle,
    #[serde(default)]
    pub glyph: String,
    pub space_before: f32,
    pub space_after: f32,
}

impl Default for SceneBreakConfig {
    fn default() -> Self {
        Self { style: SceneStyle::None, glyph: String::new(), space_before: 0.0, space_after: 0.0 }
    }
}

fn is_separator_char(c: char) -> bool {
    matches!(c, '-' | '*' | '_' | '·' | '•' | '—' | '–' | '~')
}

/// ¿El párrafo (sus tokens, sin espacios) es SOLO separadores y suma ≥2? → corte de escena.
fn para_is_scene_break(words: &[Token]) -> bool {
    if words.is_empty() {
        return false;
    }
    let mut sep = 0usize;
    for t in words {
        for c in t.text.chars() {
            if is_separator_char(c) {
                sep += 1;
            } else {
                return false;
            }
        }
    }
    sep >= 2
}

/// Comillas tipográficas: `"`→“/” y `'`→‘/’/’ según contexto (apertura tras espacio o
/// signo de apertura; cierre/apóstrofo en otro caso). Heurística sin diccionario.
fn smartify(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut prev = ' '; // el inicio cuenta como espacio → primera comilla = apertura
    for (i, &c) in chars.iter().enumerate() {
        match c {
            '"' => {
                let opening = prev.is_whitespace() || matches!(prev, '(' | '[' | '{' | '¿' | '¡' | '\u{2014}' | '\u{2013}');
                out.push(if opening { '\u{201C}' } else { '\u{201D}' }); // “ ”
            }
            '\'' => {
                let next = chars.get(i + 1).copied().unwrap_or(' ');
                if prev.is_alphanumeric() && next.is_alphanumeric() {
                    out.push('\u{2019}'); // apóstrofo: rock'n → rock’n
                } else if prev.is_whitespace() || matches!(prev, '(' | '[' | '{') {
                    out.push('\u{2018}'); // ‘ apertura
                } else {
                    out.push('\u{2019}'); // ’ cierre
                }
            }
            _ => out.push(c),
        }
        prev = c;
    }
    out
}

/// Tokeniza un texto plano (sin estilo) → párrafos de tokens regulares. `\n\n`
/// separa párrafos; whitespace separa tokens. Camino de compatibilidad.
fn plain_to_paras(text: &str) -> Vec<Vec<Token>> {
    text.split("\n\n")
        .map(|p| {
            p.split_whitespace()
                .map(|w| Token { text: w.to_string(), style: RunStyle::default(), space_before: true })
                .collect::<Vec<_>>()
        })
        .filter(|p: &Vec<Token>| !p.is_empty())
        .collect()
}

/// Tokeniza una secuencia de runs con estilo → párrafos de tokens. Cada token es un
/// span máximo (no-espacio, mono-estilo); `space_before` true si lo precede un
/// whitespace, false si está "glued" (cambio de estilo a mitad de palabra). Los
/// `\n\n` en el texto de un run separan párrafos.
fn runs_to_paras(runs: &[StyledRun]) -> Vec<Vec<Token>> {
    let mut paras: Vec<Vec<Token>> = vec![Vec::new()];
    // ¿el carácter previo fue whitespace? (al inicio de párrafo cuenta como "sí",
    // así el primer token no arrastra glue).
    let mut prev_space = true;
    for run in runs {
        let mut rest = run.text.as_str();
        while !rest.is_empty() {
            // Corte de párrafo explícito.
            if let Some(pos) = rest.find("\n\n") {
                let (head, tail) = rest.split_at(pos);
                push_run_segment(paras.last_mut().unwrap(), head, run.style, &mut prev_space);
                paras.push(Vec::new());
                prev_space = true;
                rest = &tail[2..];
            } else {
                push_run_segment(paras.last_mut().unwrap(), rest, run.style, &mut prev_space);
                rest = "";
            }
        }
    }
    paras.retain(|p| !p.is_empty());
    paras
}

/// Parte `seg` (sin `\n\n`) en tokens por whitespace y los añade al párrafo. El
/// primer token hereda `prev_space` (glued si el run anterior no terminó en espacio).
fn push_run_segment(para: &mut Vec<Token>, seg: &str, style: RunStyle, prev_space: &mut bool) {
    let mut first = true;
    let mut it = seg.split_whitespace().peekable();
    // ¿`seg` empieza con whitespace? (entonces el primer token sí lleva espacio).
    let starts_ws = seg.starts_with(|c: char| c.is_whitespace());
    while let Some(w) = it.next() {
        let space_before = if first { *prev_space || starts_ws } else { true };
        para.push(Token { text: w.to_string(), style, space_before });
        first = false;
    }
    // El siguiente token (de OTRO run) lleva espacio sólo si `seg` terminó en whitespace.
    *prev_space = seg.ends_with(|c: char| c.is_whitespace());
}

/// Fuente de huecos POR BANDA. Combina rects fijos (imágenes-rect, capital) con VARIAS
/// siluetas (una por inserto-silueta de la página). El motor pide los huecos de cada
/// banda aquí; line_segments los consume igual (lista de rects, los fusiona/ordena).
pub struct HoleSource<'a> {
    pub rects: Vec<Rectf>,
    pub silhouettes: Vec<&'a crate::silhouette::Silhouette>,
}

impl HoleSource<'_> {
    pub fn band(&self, yt: f32, yb: f32, out: &mut Vec<Rectf>) {
        out.clear();
        out.extend_from_slice(&self.rects);
        for s in &self.silhouettes {
            s.append_band(yt, yb, out);
        }
    }
    /// ¿Hay alguna silueta? (las columnas se desactivan con silueta).
    fn has_silhouette(&self) -> bool {
        !self.silhouettes.is_empty()
    }
}

/// Un renglón-de-segmento: el run de palabras que cayó en UN segmento de UNA banda.
/// La justificación opera por aquí (cada segmento a su propio ancho, independiente).
struct SegLine {
    start_idx: usize,    // índice en `out` de la primera palabra del run
    count: usize,        // nº de palabras del run
    seg_end: f32,        // borde derecho del segmento (objetivo al justificar)
    natural_right: f32,  // borde derecho real del run sin justificar
    /// `true` si el run termina porque el PÁRRAFO se acabó (última línea => no se
    /// justifica). `false` si terminó por segmento lleno o salto de página.
    ends_paragraph: bool,
}

/// Envuelve los recursos caros de cosmic-text (escaneo de fuentes, caché de glifos)
/// para reutilizarlos entre llamadas. Mantiene un `Buffer` scratch para medir/dibujar.
/// Estilo en línea de un tramo de texto. bold/italic eligen la FACE real del
/// catálogo; underline/strike los dibuja el motor (líneas, no fuente).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
pub struct RunStyle {
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
    #[serde(default)]
    pub underline: bool,
    #[serde(default)]
    pub strike: bool,
}

impl RunStyle {
    /// Índice de rol de FACE (0..3). Solo bold/italic afectan la face/medición;
    /// underline/strike NO cambian glifos ni anchos.
    fn face_index(self) -> usize {
        (self.bold as usize) | ((self.italic as usize) << 1)
    }
}

/// Un tramo de texto con un estilo uniforme (entrada del adaptador).
#[derive(Clone, Debug, serde::Deserialize)]
pub struct StyledRun {
    pub text: String,
    #[serde(default)]
    pub style: RunStyle,
}

/// Token interno: unidad mono-estilo SIN espacios. `space_before` = un espacio de
/// palabra lo precede (false = "glued": cambio de estilo a mitad de palabra).
#[derive(Clone, Debug)]
struct Token {
    text: String,
    style: RunStyle,
    space_before: bool,
}

/// Catálogo de fuentes (rutas por rol). El motor las carga EXCLUSIVAMENTE (ignora
/// las del sistema). bold = SemiBold (no existe un 700 "Bold" en Amazon Endure).
#[derive(Clone, Debug)]
pub struct FontCatalog {
    pub regular: PathBuf,
    pub bold: PathBuf,
    pub italic: PathBuf,
    pub bold_italic: PathBuf,
}

impl FontCatalog {
    /// Amazon Endure desde un directorio (los 4 archivos conocidos del catálogo).
    pub fn amazon_endure(dir: &Path) -> Self {
        FontCatalog {
            regular: dir.join("AmazonEndure-Book.otf"),
            bold: dir.join("AmazonEndure-SemiBold.otf"),
            italic: dir.join("AmazonEndure-BookItalic.otf"),
            bold_italic: dir.join("AmazonEndure-SemiBoldItalic.otf"),
        }
    }

    /// Default del repo para tests/examples: `paged-rs/fonts/` vía CARGO_MANIFEST_DIR.
    /// TODO: `paged-rs/fonts/` es una COPIA para tests; la fuente canónica vive en
    /// `PlumAi/fonts/` (la que se empaqueta). Sincronizar si la fuente se actualiza.
    pub fn repo_default() -> Self {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fonts");
        Self::amazon_endure(&dir)
    }

    fn role_path(&self, idx: usize) -> &Path {
        match idx {
            0 => &self.regular,
            1 => &self.bold,
            2 => &self.italic,
            _ => &self.bold_italic,
        }
    }
}

/// (weight, style) que fontdb parseó de cada face, por rol. Copy.
#[derive(Clone, Copy)]
struct FaceRole {
    weight: Weight,
    style: Style,
}

pub struct Typesetter {
    font_system: FontSystem,
    swash: SwashCache,
    scratch: Buffer,
    space_w: f32,
    /// Caché de medición anidada por rol de face → texto. underline/strike no entran (no
    /// cambian ancho); el rol colapsa bold/italic. Anidado para mirar con `&str` (sin
    /// alocar un String en cada acierto).
    measure_cache: HashMap<usize, HashMap<String, f32>>,
    /// Familia tipográfica (las 4 faces la comparten, name ID 16).
    family: String,
    /// weight+style por rol [regular, bold, italic, bold-italic].
    roles: [FaceRole; 4],
    /// Catálogo (rutas de las 4 faces) con el que se construyó. El backend PDF
    /// lo necesita para cargar las MISMAS fuentes que usamos para medir.
    catalog: FontCatalog,
}

impl Typesetter {
    /// Conveniencia para tests/examples: carga el catálogo del repo (AmazonEndure).
    pub fn new(font_size: f32, line_height: f32) -> Self {
        Self::with_catalog(font_size, line_height, FontCatalog::repo_default())
    }

    /// Constructor canónico: carga EXCLUSIVAMENTE las 4 faces del catálogo (ignora
    /// las fuentes del sistema). Mapea cada archivo a su rol leyendo lo que fontdb
    /// parseó (familia/weight/style), sin adivinar por nombre.
    pub fn with_catalog(font_size: f32, line_height: f32, catalog: FontCatalog) -> Self {
        // fontdb SOLO con nuestras 4 faces. Carga por archivo, en orden de rol.
        let catalog_for_pdf = catalog.clone();
        let mut db = fontdb::Database::new();
        let mut roles = [FaceRole { weight: Weight::NORMAL, style: Style::Normal }; 4];
        let mut family = String::new();
        for idx in 0..4 {
            let path = catalog.role_path(idx);
            let before: Vec<fontdb::ID> = db.faces().map(|f| f.id).collect();
            db.load_font_file(path)
                .unwrap_or_else(|e| panic!("no se pudo cargar la fuente {}: {e}", path.display()));
            // La face recién añadida (la que no estaba antes).
            if let Some(face) = db.faces().find(|f| !before.contains(&f.id)) {
                roles[idx] = FaceRole { weight: face.weight, style: face.style };
                if family.is_empty() {
                    if let Some((name, _)) = face.families.first() {
                        family = name.clone();
                    }
                }
            }
        }

        // FontSystem con NUESTRA db (no la del sistema): catálogo exclusivo.
        let mut font_system = FontSystem::new_with_locale_and_db("es".to_string(), db);
        let metrics = Metrics::new(font_size, line_height);
        let mut scratch = Buffer::new(&mut font_system, metrics);
        // Ancho sin límite => sin wrap; medimos el avance real de cada palabra.
        scratch.set_size(&mut font_system, None, None);

        let mut ts = Typesetter {
            font_system,
            swash: SwashCache::new(),
            scratch,
            space_w: 0.0,
            measure_cache: HashMap::new(),
            family,
            roles,
            catalog: catalog_for_pdf,
        };
        // Avance de un espacio ≈ ancho("a a") - ancho("aa") con la face regular.
        ts.space_w = (ts.raw_measure("a a", RunStyle::default())
            - ts.raw_measure("aa", RunStyle::default()))
        .max(0.0);
        ts
    }

    pub fn metrics(&self) -> Metrics {
        self.scratch.metrics()
    }

    /// Catálogo con el que se construyó. El backend PDF lo usa para cargar las
    /// MISMAS faces que medimos (evita el `repo_default()` hardcodeado).
    pub fn catalog(&self) -> &FontCatalog {
        &self.catalog
    }

    /// Mide el avance de un texto con un estilo dado (face del catálogo). Público para
    /// tests y para que el llamador pueda medir runs si lo necesita.
    pub fn measure_run(&mut self, text: &str, style: RunStyle) -> f32 {
        self.measure(text, style)
    }

    /// Sincroniza las métricas del buffer scratch con la página actual. Medición y
    /// rasterización comparten estas métricas, así que deben coincidir con line_height.
    fn ensure_metrics(&mut self, font_size: f32, line_height: f32) {
        let m = self.scratch.metrics();
        if (m.font_size - font_size).abs() > 0.01 || (m.line_height - line_height).abs() > 0.01 {
            self.scratch
                .set_metrics(&mut self.font_system, Metrics::new(font_size, line_height));
            self.space_w = (self.raw_measure("a a", RunStyle::default())
                - self.raw_measure("aa", RunStyle::default()))
            .max(0.0);
            self.measure_cache.clear();
        }
    }

    /// Attrs de la face del rol (bold/italic). Clona la familia a un local para no
    /// chocar el borrow inmutable de `self` con el `&mut self.scratch` del set_text.
    fn face_attrs<'a>(&self, style: RunStyle, fam: &'a str) -> Attrs<'a> {
        let r = self.roles[style.face_index()];
        Attrs::new().family(Family::Name(fam)).weight(r.weight).style(r.style)
    }

    /// Mide el avance de un texto con su estilo (face real), re-shapeándolo en scratch.
    fn raw_measure(&mut self, s: &str, style: RunStyle) -> f32 {
        let fam = self.family.clone();
        let attrs = self.face_attrs(style, &fam);
        self.scratch
            .set_text(&mut self.font_system, s, attrs, Shaping::Advanced);
        self.scratch
            .shape_until_scroll(&mut self.font_system, false);
        self.scratch
            .layout_runs()
            .next()
            .map(|run| run.line_w)
            .unwrap_or(0.0)
    }

    fn measure(&mut self, word: &str, style: RunStyle) -> f32 {
        let fi = style.face_index();
        if let Some(w) = self.measure_cache.get(&fi).and_then(|m| m.get(word)) {
            return *w;
        }
        let w = self.raw_measure(word, style);
        self.measure_cache.entry(fi).or_default().insert(word.to_string(), w);
        w
    }

    /// Rasteriza una palabra en `buf` (RGBA opaco) con su esquina sup-izq en (x, y),
    /// usando la face del estilo (bold/italic).
    fn draw_word(&mut self, buf: &mut Canvas, word: &str, x: f32, y: f32, color: Color, style: RunStyle) {
        let fam = self.family.clone();
        let attrs = self.face_attrs(style, &fam);
        self.scratch
            .set_text(&mut self.font_system, word, attrs, Shaping::Advanced);
        self.scratch
            .shape_until_scroll(&mut self.font_system, false);

        let ox = x.round() as i32;
        let oy = y.round() as i32;
        self.scratch.draw(
            &mut self.font_system,
            &mut self.swash,
            color,
            |gx, gy, gw, gh, c| {
                let cov = c.a();
                if cov == 0 {
                    return;
                }
                for dy in 0..gh as i32 {
                    for dx in 0..gw as i32 {
                        buf.blend(ox + gx + dx, oy + gy + dy, c.r(), c.g(), c.b(), cov);
                    }
                }
            },
        );
    }

    /// Mide texto a un tamaño/estilo dado SIN tocar la caché del cuerpo (guarda/restaura
    /// las métricas). Para rótulos de apertura y versalitas.
    pub fn measure_styled(&mut self, text: &str, font_size: f32, italic: bool) -> f32 {
        let saved = self.scratch.metrics();
        self.scratch
            .set_metrics(&mut self.font_system, Metrics::new(font_size, font_size * 1.25));
        let attrs = if italic { Attrs::new().style(Style::Italic) } else { Attrs::new() };
        self.scratch.set_text(&mut self.font_system, text, attrs, Shaping::Advanced);
        self.scratch.shape_until_scroll(&mut self.font_system, false);
        let w = self.scratch.layout_runs().next().map(|r| r.line_w).unwrap_or(0.0);
        self.scratch.set_metrics(&mut self.font_system, saved); // restaura métricas del cuerpo
        w
    }

    /// Dibuja una línea de texto a tamaño/estilo dado, con su esquina sup-izq en (x,y).
    /// Guarda/restaura métricas para no contaminar el cuerpo.
    pub fn draw_styled(
        &mut self,
        buf: &mut Canvas,
        text: &str,
        x_left: f32,
        y_top: f32,
        font_size: f32,
        italic: bool,
        rgb: (u8, u8, u8),
    ) {
        let saved = self.scratch.metrics();
        self.scratch
            .set_metrics(&mut self.font_system, Metrics::new(font_size, font_size * 1.25));
        let attrs = if italic { Attrs::new().style(Style::Italic) } else { Attrs::new() };
        self.scratch.set_text(&mut self.font_system, text, attrs, Shaping::Advanced);
        self.scratch.shape_until_scroll(&mut self.font_system, false);
        let color = Color::rgb(rgb.0, rgb.1, rgb.2);
        let ox = x_left.round() as i32;
        let oy = y_top.round() as i32;
        self.scratch.draw(&mut self.font_system, &mut self.swash, color, |gx, gy, gw, gh, c| {
            let cov = c.a();
            if cov == 0 {
                return;
            }
            for dy in 0..gh as i32 {
                for dx in 0..gw as i32 {
                    buf.blend(ox + gx + dx, oy + gy + dy, c.r(), c.g(), c.b(), cov);
                }
            }
        });
        self.scratch.set_metrics(&mut self.font_system, saved);
    }

    /// Ancho del glifo de la capital a su tamaño (para dimensionar el hueco).
    pub fn capital_width(&mut self, letter: &str, font_size: f32) -> f32 {
        self.measure_styled(letter, font_size, false)
    }

    /// Dibuja la letra capital dentro de `hole`. `drop`=true sienta el pie en la base de
    /// la línea N; false (colgante) alinea el tope con el tope del bloque.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_capital(
        &mut self,
        buf: &mut Canvas,
        letter: &str,
        hole: &Rectf,
        drop: bool,
        font_size: f32,
        body_line_height: f32,
        rgb: (u8, u8, u8),
    ) {
        let saved = self.scratch.metrics();
        self.scratch
            .set_metrics(&mut self.font_system, Metrics::new(font_size, font_size * 1.2));
        self.scratch.set_text(&mut self.font_system, letter, Attrs::new(), Shaping::Advanced);
        self.scratch.shape_until_scroll(&mut self.font_system, false);
        let line_y = self
            .scratch
            .layout_runs()
            .next()
            .map(|r| r.line_y)
            .unwrap_or(font_size * 0.8);
        let cap_h = font_size * 0.70; // altura aproximada de la mayúscula
        let y_top = if drop {
            // baseline ≈ base de la última línea (línea N).
            let baseline = hole.bottom() - body_line_height * 0.22;
            baseline - line_y
        } else {
            // tope de la mayúscula en el tope del bloque (hole.y).
            hole.y - (line_y - cap_h)
        };
        let color = Color::rgb(rgb.0, rgb.1, rgb.2);
        let ox = hole.x.round() as i32;
        let oy = y_top.round() as i32;
        self.scratch.draw(&mut self.font_system, &mut self.swash, color, |gx, gy, gw, gh, c| {
            let cov = c.a();
            if cov == 0 {
                return;
            }
            for dy in 0..gh as i32 {
                for dx in 0..gw as i32 {
                    buf.blend(ox + gx + dx, oy + gy + dy, c.r(), c.g(), c.b(), cov);
                }
            }
        });
        self.scratch.set_metrics(&mut self.font_system, saved);
    }

    /// Fluye un DOCUMENTO de capítulos en N hojas, con guionado y control de viudas/
    /// huérfanas. Cada capítulo empieza en hoja nueva y tiene su propio idioma. El cuerpo
    /// se confina a [body_top, body_bottom] (= imprimible − header − footer); el motor
    /// solo conoce esos dos números, no "folios". La imagen (hueco) solo existe en
    /// `image_page`. `chapter_start_recto` inserta una hoja en blanco si hace falta.
    #[allow(clippy::too_many_arguments)]
    pub fn flow_document(
        &mut self,
        page: &PageConfig,
        inserts: &[InsertGeom],
        cfg: FlowConfig,
        body_top: f32,
        body_bottom: f32,
        chapters: &[ChapterFlow],
        specials: &[crate::special::SpecialPage],
        scene: &SceneBreakConfig,
        chapter_start_recto: bool,
        number_start: i32,
    ) -> Vec<PageLayout> {
        self.ensure_metrics(page.font_size, page.line_height);
        // Backstop anti-bucle (no es límite de producto): un libro real de ~70k
        // palabras ronda las 300 páginas; 2000 cubre épicos largos con holgura.
        const MAX_PAGES: usize = 2000;

        let mut pages: Vec<PageLayout> = Vec::new();
        let mut physical = 1usize;

        'outer: for (ci, chap) in chapters.iter().enumerate() {
            // Páginas especiales ANCLADAS antes de este capítulo (front matter en ci==0,
            // intercaladas en ci>0). Cada una avanza la hoja física y la paridad.
            for (si, sp) in specials.iter().enumerate() {
                if sp.before_chapter == ci {
                    push_special(&mut pages, &mut physical, si, sp.force_recto, number_start);
                }
            }
            // Blank si el capítulo arranca en recto pero la hoja actual es verso.
            // Paridad desde la fuente única (sirve para cualquier `number_start`,
            // clave para render por-capítulo con offset arbitrario).
            if chapter_start_recto
                && !crate::folio::number_is_recto((physical - 1) as i32 + number_start)
            {
                pages.push(PageLayout {
                    placements: Vec::new(),
                    has_image: false,
                    chapter_index: ci,
                    is_chapter_start: false,
                    is_blank: true,
                    special: None,
                    bottom_gap: 0.0,
                });
                physical += 1;
            }

            // Runs si los hay (estilos en línea); si no, texto plano (compat).
            // Comillas tipográficas: pre-transforma el texto antes de tokenizar.
            let paras: Vec<Vec<Token>> = if chap.runs.is_empty() {
                let text = if cfg.smart_quotes { smartify(&chap.text) } else { chap.text.clone() };
                plain_to_paras(&text)
            } else if cfg.smart_quotes {
                let runs: Vec<StyledRun> = chap.runs.iter().map(|r| StyledRun { text: smartify(&r.text), style: r.style }).collect();
                runs_to_paras(&runs)
            } else {
                runs_to_paras(&chap.runs)
            };
            let hyph = if cfg.hyphenate { Some(chap.lang) } else { None };

            let mut cur = Cur { para: 0, word: 0, off: 0 };
            let mut consec = 0usize;
            // Composición de la hoja siguiente que dejó listo el lookakead de viudas de la
            // hoja previa. Clave: (cursor de inicio, racha de guiones). Si la próxima hoja
            // arranca exactamente ahí (no hubo desplazamiento por viuda/huérfana), se reusa
            // en vez de recomponer (evita el ~2× de paginación).
            let mut pending_lookahead: Option<(Cur, usize, Vec<LineInfo>, Cur, usize)> = None;
            let mut first_of_chapter = true;

            loop {
                let is_first_page = first_of_chapter;
                // body_top de ESTA hoja: en la 1ª del capítulo baja por sink+rótulo.
                let body_top_pg = if is_first_page { chap.first_page_body_top } else { body_top };

                // Huecos de la hoja = TODOS los insertos de esta página (rect o silueta)
                // + la capital (solo 1ª hoja del capítulo).
                let page_has_insert = inserts.iter().any(|i| i.page == physical);
                let mut rects: Vec<Rectf> = Vec::new();
                let mut sils: Vec<&crate::silhouette::Silhouette> = Vec::new();
                for ins in inserts.iter().filter(|i| i.page == physical) {
                    match ins.silhouette {
                        Some(s) => sils.push(s),
                        None => rects.push(ins.exclusion),
                    }
                }
                if is_first_page {
                    if let Some(h) = chap.capital_hole {
                        rects.push(h);
                    }
                }
                // Columnas: si CUALQUIER inserto de esta hoja lo pide (solo aplica con hueco-rect).
                let split = inserts.iter().any(|i| i.page == physical && i.columns);
                let scaps = if is_first_page { chap.scaps } else { None };
                // Paridad de ESTA hoja (misma fuente que folios) → caja por lado.
                let recto = crate::folio::page_is_recto(physical - 1, number_start);
                // La capital se ancla al borde INTERIOR del cuerpo: en verso ese borde
                // es body_left(false). `prepare_chapters` la dejó en recto (placeholder).
                if is_first_page {
                    if let Some(h) = rects.last_mut() {
                        if chap.capital_hole.is_some() {
                            h.x = page.body_left(recto);
                        }
                    }
                }
                let holes = HoleSource { rects, silhouettes: sils };
                // Reusar el lookahead de la hoja previa si esta hoja arranca en el mismo
                // punto. Los huecos/paridad/columnas de la hoja siguiente se recomputan
                // idénticos por construcción (esta hoja nunca es la 1ª del capítulo).
                let reuse = pending_lookahead
                    .take()
                    .filter(|(scur, sconsec, ..)| *scur == cur && *sconsec == consec);
                let (lines, end_cur, end_consec) = match reuse {
                    Some((_, _, l, ec, ecc)) => (l, ec, ecc),
                    None => self.fill_page(page, &holes, &paras, cur, cfg, hyph, body_top_pg, body_bottom, consec, scaps, split, recto, scene),
                };

                // Huecos de la hoja siguiente (para el lookahead de viudas/huérfanas).
                let np = physical + 1;
                let mut nr: Vec<Rectf> = Vec::new();
                let mut ns: Vec<&crate::silhouette::Silhouette> = Vec::new();
                for ins in inserts.iter().filter(|i| i.page == np) {
                    match ins.silhouette {
                        Some(s) => ns.push(s),
                        None => nr.push(ins.exclusion),
                    }
                }
                let next_holes = HoleSource { rects: nr, silhouettes: ns };
                let next_split = inserts.iter().any(|i| i.page == np && i.columns);
                // Paridad de la hoja SIGUIENTE para el lookahead de viudas/huérfanas.
                let next_recto = crate::folio::page_is_recto(np - 1, number_start);
                let (keep, lookahead) = self.decide_keep(&lines, &paras, cfg, hyph, &next_holes, page, body_top, body_bottom, end_consec, end_cur, next_split, next_recto, scene);
                // El lookahead se compuso desde (end_cur, end_consec): clave para reusarlo.
                pending_lookahead = lookahead.map(|(l, ec, ecc)| (end_cur, end_consec, l, ec, ecc));

                let kept = &lines[..keep];
                let mut placements = Vec::new();
                for l in kept {
                    placements.extend(l.placements.iter().cloned());
                }
                let bottom_gap = match kept.last() {
                    Some(l) => (body_bottom - (l.y + page.line_height)).max(0.0),
                    None => body_bottom - body_top_pg,
                };
                pages.push(PageLayout {
                    placements,
                    has_image: page_has_insert,
                    chapter_index: ci,
                    is_chapter_start: first_of_chapter,
                    is_blank: false,
                    special: None,
                    bottom_gap,
                });
                first_of_chapter = false;

                if keep < lines.len() {
                    cur = lines[keep].start;
                    consec = 0;
                    for l in kept.iter().rev() {
                        if l.ends_hyphen {
                            consec += 1;
                        } else {
                            break;
                        }
                    }
                } else {
                    cur = end_cur;
                    consec = end_consec;
                }

                physical += 1;
                if cur.para >= paras.len() || physical > MAX_PAGES {
                    break;
                }
            }
            if physical > MAX_PAGES {
                break 'outer;
            }
        }
        // Back matter: especiales ancladas después del último capítulo.
        let nch = chapters.len();
        for (si, sp) in specials.iter().enumerate() {
            if sp.before_chapter >= nch && physical <= MAX_PAGES {
                push_special(&mut pages, &mut physical, si, sp.force_recto, number_start);
            }
        }
        pages
    }

    /// Compone las líneas de UNA hoja desde `start` (sin comprometer nada). Devuelve las
    /// líneas, el cursor final y la racha de guiones final. Corta solo por altura; las
    /// viudas/huérfanas las decide `decide_keep`.
    #[allow(clippy::too_many_arguments)]
    fn fill_page(
        &mut self,
        page: &PageConfig,
        holes: &HoleSource,
        paras: &[Vec<Token>],
        start: Cur,
        cfg: FlowConfig,
        hyph: Option<crate::hyphen::DocLang>,
        body_top: f32,
        body_bottom: f32,
        mut consec: usize,
        scaps: Option<crate::opening::ScapsScope>,
        split_columns: bool,
        recto: bool,
        scene: &SceneBreakConfig,
    ) -> (Vec<LineInfo>, Cur, usize) {
        let left = page.body_left(recto);
        let right = page.body_right(recto);
        let lh = page.line_height;
        let min_seg = page.font_size;
        let para_gap = cfg.para_gap;

        let mut lines: Vec<LineInfo> = Vec::new();
        let mut cur = start;
        let mut y = body_top;
        let mut bh: Vec<Rectf> = Vec::new(); // scratch de huecos de la banda

        loop {
            if cur.para >= paras.len() {
                break;
            }
            let words = &paras[cur.para];
            // Separador de escena: párrafo que es solo separadores → ornamento/espacio
            // centrado (al inicio del párrafo). No se maqueta como texto literal.
            if scene.style != SceneStyle::None && cur.word == 0 && cur.off == 0 && para_is_scene_break(words) {
                let need = scene.space_before + lh + scene.space_after;
                if !lines.is_empty() && y + need > body_bottom + 0.5 {
                    break; // no entra: empuja el corte a la hoja siguiente
                }
                y += scene.space_before;
                if scene.style == SceneStyle::Glyph && !scene.glyph.trim().is_empty() {
                    let w = self.measure_text(&scene.glyph);
                    let x = left + ((right - left) - w) / 2.0;
                    let placements = self.layout_line_at(&scene.glyph, x, y);
                    lines.push(LineInfo { placements, start: cur, para_index: cur.para, is_para_last: true, ends_hyphen: false, y });
                }
                y += lh + scene.space_after;
                cur.para += 1;
                cur.word = 0;
                cur.off = 0;
                consec = 0;
                continue;
            }
            if cur.word >= words.len() {
                cur.para += 1;
                cur.word = 0;
                cur.off = 0;
                y += para_gap;
                continue;
            }
            if y + lh > body_bottom + 0.5 {
                break;
            }
            holes.band(y, y + lh, &mut bh);
            let mut segs = line_segments(left, right, y, y + lh, &bh, min_seg);
            if segs.is_empty() {
                y += lh;
                continue;
            }

            // MODO COLUMNAS (solo con huecos rectangulares, no con silueta): en la franja
            // del hueco (2 segmentos) llena primero toda la columna izquierda y luego la
            // derecha. Misma geometría; distinto orden de llenado.
            if split_columns && !holes.has_silhouette() && segs.len() >= 2 {
                let lseg = segs[0];
                let rseg = *segs.last().unwrap();
                // Alto de la franja de 2 segmentos (contigua, desde y).
                let mut yb = y;
                while yb + lh <= body_bottom + 0.5 {
                    holes.band(yb, yb + lh, &mut bh);
                    if line_segments(left, right, yb, yb + lh, &bh, min_seg).len() >= 2 {
                        yb += lh;
                    } else {
                        break;
                    }
                }
                let mut col_l =
                    self.fill_span(paras, &mut cur, lseg, y, yb, cfg, hyph, &mut consec, lh, para_gap);
                lines.append(&mut col_l);
                let mut col_r =
                    self.fill_span(paras, &mut cur, rseg, y, yb, cfg, hyph, &mut consec, lh, para_gap);
                lines.append(&mut col_r);
                y = yb;
                continue;
            }

            // Sangría de primera línea: la 1ª línea de un párrafo (word==0, off==0) arranca
            // + adentro, si queda ancho útil. Solo en modo interrumpido.
            if cfg.indent > 0.0 && cur.word == 0 && cur.off == 0 {
                if let Some(s0) = segs.first_mut() {
                    if s0.end - s0.start - cfg.indent >= min_seg {
                        s0.start += cfg.indent;
                    }
                }
            }

            // MODO INTERRUMPIDO (default): la banda (1 o 2 segmentos) es un renglón.
            let line_start = cur;
            let allow_hyphen = hyph.is_some() && consec < cfg.max_consec_hyphen;
            // Versalitas solo en la PRIMERA línea del primer párrafo (tras la capital).
            let band_scaps = if cur.para == 0 && cur.word == 0 && cur.off == 0 { scaps } else { None };
            let (placements, ends_hyphen) =
                self.fill_band(words, &mut cur, &segs, y, cfg, hyph, allow_hyphen, band_scaps);
            if !placements.is_empty() {
                let is_last = cur.word >= words.len();
                lines.push(LineInfo {
                    placements,
                    start: line_start,
                    para_index: line_start.para,
                    is_para_last: is_last,
                    ends_hyphen,
                    y,
                });
                consec = if ends_hyphen { consec + 1 } else { 0 };
            }
            y += lh;
        }
        (lines, cur, consec)
    }

    /// Llena UNA columna (un único segmento `seg`) con flujo normal de párrafos sobre
    /// la franja vertical [y_top, y_bottom). Avanza `cur`. Para el modo COLUMNAS.
    #[allow(clippy::too_many_arguments)]
    fn fill_span(
        &mut self,
        paras: &[Vec<Token>],
        cur: &mut Cur,
        seg: crate::layout::Segment,
        y_top: f32,
        y_bottom: f32,
        cfg: FlowConfig,
        hyph: Option<crate::hyphen::DocLang>,
        consec: &mut usize,
        lh: f32,
        para_gap: f32,
    ) -> Vec<LineInfo> {
        let mut lines = Vec::new();
        let mut y = y_top;
        loop {
            if cur.para >= paras.len() {
                break;
            }
            let words = &paras[cur.para];
            if cur.word >= words.len() {
                cur.para += 1;
                cur.word = 0;
                cur.off = 0;
                y += para_gap;
                continue;
            }
            if y + lh > y_bottom + 0.5 {
                break;
            }
            let line_start = *cur;
            let allow_hyphen = hyph.is_some() && *consec < cfg.max_consec_hyphen;
            let (placements, ends_hyphen) =
                self.fill_band(words, cur, &[seg], y, cfg, hyph, allow_hyphen, None);
            if !placements.is_empty() {
                let is_last = cur.word >= words.len();
                lines.push(LineInfo {
                    placements,
                    start: line_start,
                    para_index: line_start.para,
                    is_para_last: is_last,
                    ends_hyphen,
                    y,
                });
                *consec = if ends_hyphen { *consec + 1 } else { 0 };
            }
            y += lh;
        }
        lines
    }

    /// Llena una banda (1 o 2 segmentos = un renglón continuo, párrafo interrumpido) desde
    /// `cur`, con guionado. `scaps` (solo en la 1ª línea de la apertura) marca tokens en
    /// versalitas. Devuelve los placements y si el renglón termina (a la derecha) en guion.
    #[allow(clippy::too_many_arguments)]
    fn fill_band(
        &mut self,
        words: &[Token],
        cur: &mut Cur,
        segs: &[crate::layout::Segment],
        y: f32,
        cfg: FlowConfig,
        hyph: Option<crate::hyphen::DocLang>,
        allow_hyphen: bool,
        scaps: Option<crate::opening::ScapsScope>,
    ) -> (Vec<Placement>, bool) {
        use crate::opening::{ScapsScope, SCAPS_SCALE};
        let mut out: Vec<Placement> = Vec::new();
        let mut seglines: Vec<SegLine> = Vec::new();
        let mut band_ends_hyphen = false;
        let body_fs = self.scratch.metrics().font_size;
        let mut first_token = true; // para versalitas de la PRIMERA palabra
        let n = segs.len();

        for (si, seg) in segs.iter().enumerate() {
            let is_last_seg = si == n - 1;
            let start_idx = out.len();
            let mut curx = seg.start;
            let mut first = true;
            let mut seg_ends_hyphen = false;

            while cur.word < words.len() {
                let token = &words[cur.word];
                let style = token.style;
                let word = token.text.as_str();
                let tok = &word[cur.off..];
                let hyphen_w = self.measure("-", style);
                // ¿Este token va en versalitas? (Word = solo el primero; Line = todos.)
                let sc = match scaps {
                    Some(ScapsScope::Line) => true,
                    Some(ScapsScope::Word) => first_token,
                    _ => false,
                };
                let tw = if sc {
                    self.measure_styled(&tok.to_uppercase(), body_fs * SCAPS_SCALE, false)
                } else {
                    self.measure(tok, style)
                };
                // Espacio: 0 si es el primero del segmento o si el token está "glued".
                let space_w = if first || !token.space_before { 0.0 } else { self.space_w };

                if curx + space_w + tw <= seg.end + 0.5 {
                    let wx = curx + space_w;
                    let mut p = Placement::word(tok.to_string(), wx, y);
                    p.style = style;
                    p.space_before = token.space_before;
                    if sc {
                        p.upper = true;
                        p.scale = SCAPS_SCALE;
                    }
                    out.push(p);
                    curx = wx + tw;
                    cur.word += 1;
                    cur.off = 0;
                    first = false;
                    first_token = false;
                    seg_ends_hyphen = false;
                    continue;
                }

                // No cabe: intentar partir por guion (nunca en versalitas).
                let avail = seg.end - (curx + space_w);
                let is_last_word = cur.word + 1 == words.len();
                let mut hyphenated = false;
                if allow_hyphen && !is_last_word && !sc {
                    if let Some(lang) = hyph {
                        let offs = crate::hyphen::break_offsets(word, lang, cfg.left_min, cfg.right_min);
                        let mut best: Option<usize> = None;
                        for &b in &offs {
                            if b <= cur.off {
                                continue;
                            }
                            if self.measure(&word[cur.off..b], style) + hyphen_w <= avail + 0.5 {
                                best = Some(b);
                            }
                        }
                        if let Some(b) = best {
                            let wx = curx + space_w;
                            let piece = format!("{}-", &word[cur.off..b]);
                            let pw = self.measure(&piece, style);
                            let mut p = Placement::word(piece, wx, y);
                            p.soft_hyphen = true;
                            p.style = style;
                            p.space_before = token.space_before;
                            out.push(p);
                            curx = wx + pw;
                            cur.off = b;
                            first = false;
                            first_token = false;
                            seg_ends_hyphen = true;
                            hyphenated = true;
                        }
                    }
                }

                if hyphenated {
                    break;
                }
                if first {
                    if is_last_seg {
                        let mut p = Placement::word(tok.to_string(), seg.start, y);
                        p.style = style;
                        p.space_before = token.space_before;
                        if sc {
                            p.upper = true;
                            p.scale = SCAPS_SCALE;
                        }
                        out.push(p);
                        curx = seg.start + tw;
                        cur.word += 1;
                        cur.off = 0;
                        first_token = false;
                        seg_ends_hyphen = false;
                    }
                    break;
                } else {
                    break;
                }
            }

            let count = out.len() - start_idx;
            if count > 0 {
                seglines.push(SegLine {
                    start_idx,
                    count,
                    seg_end: seg.end,
                    natural_right: curx,
                    ends_paragraph: cur.word >= words.len(),
                });
                band_ends_hyphen = seg_ends_hyphen;
            }
        }

        if cfg.justify {
            Self::justify_seglines(&mut out, &seglines);
        }
        (out, band_ends_hyphen)
    }

    /// Decide cuántas líneas conservar para evitar viudas/huérfanas y que la hoja no
    /// termine en guion. El resto se empuja a la hoja siguiente (ragged bottom permitido).
    #[allow(clippy::too_many_arguments)]
    fn decide_keep(
        &mut self,
        lines: &[LineInfo],
        paras: &[Vec<Token>],
        cfg: FlowConfig,
        hyph: Option<crate::hyphen::DocLang>,
        next_holes: &HoleSource,
        page: &PageConfig,
        body_top: f32,
        body_bottom: f32,
        end_consec: usize,
        end_cur: Cur,
        next_split: bool,
        next_recto: bool,
        scene: &SceneBreakConfig,
    ) -> (usize, Option<(Vec<LineInfo>, Cur, usize)>) {
        // Si el lookahead llega a componer la hoja siguiente, lo devolvemos para que el
        // bucle principal lo reutilice como composición real de esa hoja (evita el ~2×).
        let mut lookahead: Option<(Vec<LineInfo>, Cur, usize)> = None;
        let mut keep = lines.len();
        if keep <= 1 {
            return (keep, lookahead);
        }
        let last = &lines[keep - 1];
        let para_spans = !last.is_para_last; // el párrafo continúa en la hoja siguiente

        if para_spans && cfg.widow_orphan_min >= 2 {
            let bpara = last.para_index;
            let mut a = 0usize; // líneas de bpara al final de ESTA hoja
            for l in lines.iter().rev() {
                if l.para_index == bpara {
                    a += 1;
                } else {
                    break;
                }
            }
            if a == 1 {
                // Huérfana: 1ª línea del párrafo sola al pie => empújala.
                keep -= 1;
            } else {
                // Lookahead: ¿cuántas líneas de bpara abren la hoja siguiente?
                let (next_lines, next_end_cur, next_end_consec) = self.fill_page(
                    page, next_holes, paras, end_cur, cfg, hyph, body_top, body_bottom, end_consec, None, next_split, next_recto, scene,
                );
                let mut b = 0usize;
                for l in &next_lines {
                    if l.para_index == bpara {
                        b += 1;
                    } else {
                        break;
                    }
                }
                if b == 1 && keep > 1 {
                    // Viuda: la hoja siguiente abriría con la última línea sola => baja una.
                    keep -= 1;
                }
                lookahead = Some((next_lines, next_end_cur, next_end_consec));
            }
        }

        // Nunca terminar una hoja en guion.
        if keep > 1 && lines[keep - 1].ends_hyphen {
            keep -= 1;
        }
        (keep, lookahead)
    }

    /// Reparte el sobrante de cada renglón-de-segmento entre sus espacios, hasta llenar
    /// el ancho del segmento. La última línea de párrafo y los runs de 1 palabra se dejan.
    fn justify_seglines(out: &mut [Placement], seglines: &[SegLine]) {
        for sl in seglines {
            if sl.ends_paragraph || sl.count < 2 {
                continue;
            }
            let slack = sl.seg_end - sl.natural_right;
            if slack <= 0.0 {
                continue; // desbordado: no estiramos
            }
            // Solo los huecos REALES (space_before) reparten el sobrante; los tokens
            // "glued" (cambio de estilo intra-palabra) no abren hueco. La 1ª palabra
            // (k=0) está pegada al margen, no cuenta.
            let mut real_gaps = 0usize;
            for k in 1..sl.count {
                if out[sl.start_idx + k].space_before {
                    real_gaps += 1;
                }
            }
            if real_gaps == 0 {
                continue;
            }
            let extra = slack / real_gaps as f32;
            // Cada palabra se desplaza por el acumulado de huecos reales que la preceden;
            // los glued arrastran el mismo acumulado que su token anterior (quedan pegados).
            let mut acc = 0.0;
            for k in 0..sl.count {
                if k > 0 && out[sl.start_idx + k].space_before {
                    acc += extra;
                }
                out[sl.start_idx + k].x += acc;
            }
        }
    }

    /// Flujo simple de una caja (caption): wrap codicioso a una sola columna dentro
    /// de `rect`, centrado verticalmente. Reusa la medición de cosmic-text. Requiere
    /// que las métricas ya estén fijadas (flow_pages lo hace antes).
    pub fn layout_band(&mut self, rect: &Rectf, line_height: f32, text: &str) -> Vec<Placement> {
        let words: Vec<&str> = text.split_whitespace().collect();
        let mut out = Vec::new();
        if words.is_empty() {
            return out;
        }
        let left = rect.x;
        let right = rect.x + rect.w;
        let bottom = rect.y + rect.h;
        let mut y = rect.y + ((rect.h - line_height) / 2.0).max(0.0);
        let mut wi = 0usize;

        while wi < words.len() && y + line_height <= bottom + 0.5 {
            let mut curx = left;
            let mut first = true;
            while wi < words.len() {
                let ww = self.measure(words[wi], RunStyle::default());
                let advance = if first { ww } else { self.space_w + ww };
                if curx + advance <= right + 0.5 {
                    let wx = if first { curx } else { curx + self.space_w };
                    out.push(Placement::word(words[wi].to_string(), wx, y));
                    curx = wx + ww;
                    wi += 1;
                    first = false;
                } else if first {
                    out.push(Placement::word(words[wi].to_string(), left, y));
                    wi += 1;
                    break;
                } else {
                    break;
                }
            }
            y += line_height;
        }
        out
    }

    /// Ancho de una línea (suma de avances de palabra + espacios). Para alinear folios.
    pub fn measure_text(&mut self, s: &str) -> f32 {
        let words: Vec<&str> = s.split_whitespace().collect();
        let mut w = 0.0;
        for (i, word) in words.iter().enumerate() {
            if i > 0 {
                w += self.space_w;
            }
            w += self.measure(word, RunStyle::default());
        }
        w
    }

    /// Coloca una línea única (sin wrap) con su borde izquierdo en `x_left`, baseline-top
    /// en `y`. Para folios: el llamador calcula `x_left` según la alineación.
    pub fn layout_line_at(&mut self, s: &str, x_left: f32, y: f32) -> Vec<Placement> {
        let mut out = Vec::new();
        let mut cx = x_left;
        let mut first = true;
        for word in s.split_whitespace() {
            let ww = self.measure(word, RunStyle::default());
            if !first {
                cx += self.space_w;
            }
            out.push(Placement::word(word.to_string(), cx, y));
            cx += ww;
            first = false;
        }
        out
    }

    /// Pinta los `placements` sobre `buf` en negro.
    pub fn paint(&mut self, buf: &mut Canvas, placements: &[Placement]) {
        self.paint_color(buf, placements, (20, 20, 20));
    }

    /// Pinta los `placements` con un color dado (p.ej. los folios). Respeta versalitas
    /// (upper + scale): se dibujan en mayúsculas a tamaño reducido sobre la misma baseline.
    pub fn paint_color(&mut self, buf: &mut Canvas, placements: &[Placement], rgb: (u8, u8, u8)) {
        let ink = Color::rgb(rgb.0, rgb.1, rgb.2);
        let body_fs = self.scratch.metrics().font_size;
        // Clonamos para no chocar con el &mut self del draw.
        let items: Vec<(String, f32, f32, bool, f32, RunStyle)> = placements
            .iter()
            .map(|p| (p.text.clone(), p.x, p.y, p.upper, p.scale, p.style))
            .collect();
        let thick = (body_fs / 14.0).max(1.0);
        for (t, x, y, upper, scale, style) in items {
            if upper || (scale - 1.0).abs() > 0.001 {
                // Versalitas (folios/apertura): regular, sin underline/strike.
                let text = if upper { t.to_uppercase() } else { t };
                let size = body_fs * scale;
                // Alinear baseline con el cuerpo: bajar por la diferencia de ascendente.
                let y_adj = y + 0.8 * (body_fs - size);
                self.draw_styled(buf, &text, x, y_adj, size, false, rgb);
            } else {
                self.draw_word(buf, &t, x, y, ink, style);
                // underline/strike: líneas dibujadas por el motor (no son fuente).
                if style.underline || style.strike {
                    let w = self.measure(&t, style);
                    if style.underline {
                        buf.fill_rect(x, y + body_fs, w, thick, rgb.0, rgb.1, rgb.2);
                    }
                    if style.strike {
                        buf.fill_rect(x, y + body_fs * 0.62, w, thick, rgb.0, rgb.1, rgb.2);
                    }
                }
            }
        }
    }
}

/// Lienzo RGBA straight (no premultiplicado). Lo mantenemos OPACO en todo momento
/// (fondo + tinta sobre fondo opaco => alpha siempre 255), de modo que straight ==
/// premultiplicado y tiny-skia puede encodearlo directo a PNG.
pub struct Canvas {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

/// object-fit:contain → mayor rect con aspecto-imagen que cabe DENTRO de `dst`,
/// centrado (los márgenes sobrantes quedan como letterbox).
fn aspect_fit_inside(dst: &Rectf, iw: u32, ih: u32) -> Rectf {
    let img_ar = iw as f32 / ih as f32;
    let dst_ar = dst.w / dst.h;
    let (w, h) = if img_ar > dst_ar {
        (dst.w, dst.w / img_ar)
    } else {
        (dst.h * img_ar, dst.h)
    };
    Rectf { x: dst.x + (dst.w - w) / 2.0, y: dst.y + (dst.h - h) / 2.0, w, h }
}

/// object-fit:cover → ventana de ORIGEN (centrada) con aspecto-dst, para recortar
/// lo que sobra y llenar `dst` entero. Devuelve (su0, sv0, sw, sh) en píxeles src.
fn aspect_crop_source(dst: &Rectf, iw: u32, ih: u32) -> (f32, f32, f32, f32) {
    let img_ar = iw as f32 / ih as f32;
    let dst_ar = dst.w / dst.h;
    let (sw, sh) = if img_ar > dst_ar {
        (ih as f32 * dst_ar, ih as f32)
    } else {
        (iw as f32, iw as f32 / dst_ar)
    };
    ((iw as f32 - sw) / 2.0, (ih as f32 - sh) / 2.0, sw, sh)
}

impl Canvas {
    pub fn new(w: u32, h: u32, r: u8, g: u8, b: u8) -> Self {
        let mut px = vec![0u8; (w * h * 4) as usize];
        for chunk in px.chunks_exact_mut(4) {
            chunk[0] = r;
            chunk[1] = g;
            chunk[2] = b;
            chunk[3] = 255;
        }
        Canvas { w, h, px }
    }

    /// Rellena un rectángulo con color opaco (recortado al lienzo).
    pub fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: u8, g: u8, b: u8) {
        let x0 = x.floor().max(0.0) as i32;
        let y0 = y.floor().max(0.0) as i32;
        let x1 = ((x + w).ceil() as i32).min(self.w as i32);
        let y1 = ((y + h).ceil() as i32).min(self.h as i32);
        for yy in y0..y1 {
            for xx in x0..x1 {
                self.put(xx, yy, r, g, b);
            }
        }
    }

    /// Borde de 1 px (cuatro lados) para visualizar un rectángulo.
    pub fn stroke_rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: u8, g: u8, b: u8) {
        self.fill_rect(x, y, w, 1.0, r, g, b);
        self.fill_rect(x, y + h - 1.0, w, 1.0, r, g, b);
        self.fill_rect(x, y, 1.0, h, r, g, b);
        self.fill_rect(x + w - 1.0, y, 1.0, h, r, g, b);
    }

    /// Vuelca una imagen RGBA PREMULTIPLICADA (iw×ih) ESTIRADA al rect `dst`
    /// (object-fit: fill). Conveniencia retro-compatible; equivale a `blit_region`
    /// con la ventana de origen completa.
    pub fn blit_image(&mut self, dst: &Rectf, rgba: &[u8], iw: u32, ih: u32) {
        self.blit_region(dst, rgba, iw, ih, 0.0, 0.0, iw as f32, ih as f32);
    }

    /// Vuelca una imagen respetando `object_fit` dentro de `dst`.
    pub fn blit_image_fit(&mut self, dst: &Rectf, rgba: &[u8], iw: u32, ih: u32, fit: ObjectFit) {
        if iw == 0 || ih == 0 || dst.w <= 0.0 || dst.h <= 0.0 {
            return;
        }
        match fit {
            ObjectFit::Fill => self.blit_image(dst, rgba, iw, ih),
            ObjectFit::Contain => {
                // Letterbox: caja interior con aspecto-imagen, centrada en dst.
                let inner = aspect_fit_inside(dst, iw, ih);
                self.blit_region(&inner, rgba, iw, ih, 0.0, 0.0, iw as f32, ih as f32);
            }
            ObjectFit::Cover => {
                // Llena dst recortando un sub-rect centrado del origen (aspecto-dst).
                let (su0, sv0, sw, sh) = aspect_crop_source(dst, iw, ih);
                self.blit_region(dst, rgba, iw, ih, su0, sv0, sw, sh);
            }
        }
    }

    /// Core de blit: mapea la ventana de origen `[su0..su0+sw] × [sv0..sv0+sh]`
    /// (en píxeles del src) al rect `dst`, con muestreo nearest sobre fondo opaco.
    /// DEFENSIVO: si `rgba` es más corto que 4 canales/píxel (contrato roto), recorta
    /// el píxel sin panic — el contrato de `ImageData` es RGBA (4 canales).
    pub fn blit_region(
        &mut self,
        dst: &Rectf,
        rgba: &[u8],
        iw: u32,
        ih: u32,
        su0: f32,
        sv0: f32,
        sw: f32,
        sh: f32,
    ) {
        if iw == 0 || ih == 0 || dst.w <= 0.0 || dst.h <= 0.0 || sw <= 0.0 || sh <= 0.0 {
            return;
        }
        let x0 = dst.x.floor().max(0.0) as i32;
        let y0 = dst.y.floor().max(0.0) as i32;
        let x1 = (dst.right().ceil() as i32).min(self.w as i32);
        let y1 = (dst.bottom().ceil() as i32).min(self.h as i32);
        for yy in y0..y1 {
            let v = (sv0 + ((yy as f32 + 0.5 - dst.y) / dst.h) * sh) as i32;
            if v < 0 || v >= ih as i32 {
                continue;
            }
            for xx in x0..x1 {
                let u = (su0 + ((xx as f32 + 0.5 - dst.x) / dst.w) * sw) as i32;
                if u < 0 || u >= iw as i32 {
                    continue;
                }
                let si = ((v as u32 * iw + u as u32) * 4) as usize;
                if si + 3 >= rgba.len() {
                    continue; // buffer corto (no RGBA): recorta sin panic
                }
                self.blend_premult(xx, yy, rgba[si], rgba[si + 1], rgba[si + 2], rgba[si + 3]);
            }
        }
    }

    /// Composita un píxel fuente PREMULTIPLICADO (r,g,b ya por alpha) sobre el fondo opaco.
    #[inline]
    fn blend_premult(&mut self, x: i32, y: i32, r: u8, g: u8, b: u8, a: u8) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let i = ((y as u32 * self.w + x as u32) * 4) as usize;
        let inv = 255 - a as u32;
        self.px[i] = (r as u32 + self.px[i] as u32 * inv / 255).min(255) as u8;
        self.px[i + 1] = (g as u32 + self.px[i + 1] as u32 * inv / 255).min(255) as u8;
        self.px[i + 2] = (b as u32 + self.px[i + 2] as u32 * inv / 255).min(255) as u8;
        self.px[i + 3] = 255;
    }

    /// Borde sólido (opaco) de grosor `t` px — para los marcos de imagen.
    pub fn stroke_rect_thick(&mut self, x: f32, y: f32, w: f32, h: f32, t: f32, r: u8, g: u8, b: u8) {
        let t = t.max(1.0);
        self.fill_rect(x, y, w, t, r, g, b);
        self.fill_rect(x, y + h - t, w, t, r, g, b);
        self.fill_rect(x, y, t, h, r, g, b);
        self.fill_rect(x + w - t, y, t, h, r, g, b);
    }

    #[inline]
    fn put(&mut self, x: i32, y: i32, r: u8, g: u8, b: u8) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let i = ((y as u32 * self.w + x as u32) * 4) as usize;
        self.px[i] = r;
        self.px[i + 1] = g;
        self.px[i + 2] = b;
        self.px[i + 3] = 255;
    }

    /// Alpha-blend de (r,g,b) con cobertura `a` sobre el píxel opaco existente.
    #[inline]
    fn blend(&mut self, x: i32, y: i32, r: u8, g: u8, b: u8, a: u8) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let i = ((y as u32 * self.w + x as u32) * 4) as usize;
        let a = a as u32;
        let inv = 255 - a;
        self.px[i] = ((r as u32 * a + self.px[i] as u32 * inv) / 255) as u8;
        self.px[i + 1] = ((g as u32 * a + self.px[i + 1] as u32 * inv) / 255) as u8;
        self.px[i + 2] = ((b as u32 * a + self.px[i + 2] as u32 * inv) / 255) as u8;
        self.px[i + 3] = 255;
    }

    // --- Primitivas de overlay de debug (translúcidas; no son contenido) ---

    /// Rellena un rect con color translúcido (blend).
    pub fn fill_rect_blend(&mut self, x: f32, y: f32, w: f32, h: f32, c: [u8; 4]) {
        let x0 = x.floor().max(0.0) as i32;
        let y0 = y.floor().max(0.0) as i32;
        let x1 = ((x + w).ceil() as i32).min(self.w as i32);
        let y1 = ((y + h).ceil() as i32).min(self.h as i32);
        for yy in y0..y1 {
            for xx in x0..x1 {
                self.blend(xx, yy, c[0], c[1], c[2], c[3]);
            }
        }
    }

    /// Borde translúcido de grosor `t` px.
    pub fn stroke_rect_blend(&mut self, x: f32, y: f32, w: f32, h: f32, t: f32, c: [u8; 4]) {
        let t = t.max(1.0);
        self.fill_rect_blend(x, y, w, t, c);
        self.fill_rect_blend(x, y + h - t, w, t, c);
        self.fill_rect_blend(x, y, t, h, c);
        self.fill_rect_blend(x + w - t, y, t, h, c);
    }

    /// Borde discontinuo translúcido (marca "zona reservada / vacía").
    pub fn dashed_rect_blend(&mut self, x: f32, y: f32, w: f32, h: f32, c: [u8; 4]) {
        let (dash, step) = (6.0_f32, 10.0_f32);
        let mut cx = x;
        while cx < x + w {
            let seg = dash.min(x + w - cx);
            self.fill_rect_blend(cx, y, seg, 1.0, c);
            self.fill_rect_blend(cx, y + h - 1.0, seg, 1.0, c);
            cx += step;
        }
        let mut cy = y;
        while cy < y + h {
            let seg = dash.min(y + h - cy);
            self.fill_rect_blend(x, cy, 1.0, seg, c);
            self.fill_rect_blend(x + w - 1.0, cy, 1.0, seg, c);
            cy += step;
        }
    }

    /// Línea translúcida (DDA, ~2 px de grosor).
    pub fn line_blend(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, c: [u8; 4]) {
        let dx = x1 - x0;
        let dy = y1 - y0;
        let steps = dx.abs().max(dy.abs()).ceil().max(1.0) as i32;
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let px = (x0 + dx * t).round() as i32;
            let py = (y0 + dy * t).round() as i32;
            self.blend(px, py, c[0], c[1], c[2], c[3]);
            self.blend(px + 1, py, c[0], c[1], c[2], c[3]);
            self.blend(px, py + 1, c[0], c[1], c[2], c[3]);
        }
    }

    /// Flecha translúcida: línea desde (x0,y0) con cabeza en (x1,y1).
    pub fn arrow_blend(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, c: [u8; 4]) {
        self.line_blend(x0, y0, x1, y1, c);
        let ang = (y1 - y0).atan2(x1 - x0);
        let head = 9.0_f32;
        for da in [2.6179939_f32, -2.6179939_f32] {
            // ±150°
            let hx = x1 + head * (ang + da).cos();
            let hy = y1 + head * (ang + da).sin();
            self.line_blend(x1, y1, hx, hy, c);
        }
    }
}
