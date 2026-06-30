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
    /// Filetes de separador de escena (`SceneStyle::Line`) que caen en esta hoja.
    /// El render los dibuja como reglas finas (no son texto). Vacío en lo normal.
    pub rules: Vec<Rectf>,
    /// Bandas donde el render debe dibujar la viñeta de separador (`SceneStyle::Image`),
    /// centrada y a escala. Vacío salvo en separadores de escena con imagen.
    pub scene_images: Vec<Rectf>,
    pub has_image: bool,
    pub chapter_index: usize,
    pub is_chapter_start: bool,
    pub is_blank: bool,
    /// Índice de la página especial (front/back matter) que ocupa esta hoja. `None` =
    /// hoja normal de capítulo. El motor no la dibuja; solo la cuenta para paridad/folio.
    pub special: Option<usize>,
    /// Desplazamiento de hoja DENTRO de una página especial multipágina (0-based). Solo
    /// relevante si `special` es `Some` y su `page_span > 1` (p.ej. ToC largo): el render
    /// usa este offset para dibujar la franja de entradas que toca a esta hoja.
    pub special_ofs: usize,
    /// Espacio vertical sobrante al pie (ragged bottom) tras empujar viudas/huérfanas.
    pub bottom_gap: f32,
    /// Índice del primer nodo de FLOW (párrafo) que arranca en esta hoja dentro del
    /// capítulo al que pertenece (`chapter_index`). 0 en hojas sin flujo (specials y
    /// blancos de cabecera / blancos de `start_on_recto`). PlumAi lo usa para mapear
    /// cada hoja física al nodo de `forcePageBreakBefore` que cortaría el flujo ahí.
    pub first_node: usize,
}

/// Empuja una página especial (front/back matter) a `pages`, con su blanca de
/// `force_recto` si la hoja actual es verso. Avanza `physical`. Misma fuente de
/// paridad que el cuerpo y los folios (`folio::number_is_recto`).
fn push_special(pages: &mut Vec<PageLayout>, physical: &mut usize, idx: usize, force_recto: bool, page_span: usize, number_start: i32) {
    if force_recto && !crate::folio::number_is_recto((*physical - 1) as i32 + number_start) {
        pages.push(PageLayout {
            placements: Vec::new(),
            rules: Vec::new(),
            scene_images: Vec::new(),
            has_image: false,
            chapter_index: 0,
            is_chapter_start: false,
            is_blank: true,
            special: None,
            special_ofs: 0,
            bottom_gap: 0.0,
            first_node: 0,
        });
        *physical += 1;
    }
    // Un special puede ocupar varias hojas (ToC largo): una `PageLayout` por hoja, todas
    // con el mismo índice y un `special_ofs` creciente.
    for ofs in 0..page_span.max(1) {
        pages.push(PageLayout {
            placements: Vec::new(),
            rules: Vec::new(),
            scene_images: Vec::new(),
            has_image: false,
            chapter_index: 0,
            is_chapter_start: false,
            is_blank: false,
            special: Some(idx),
            special_ofs: ofs,
            bottom_gap: 0.0,
            first_node: 0,
        });
        *physical += 1;
    }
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
    /// Filete de separador de escena ocupando esta "línea" (sin texto). None = línea normal.
    rule: Option<Rectf>,
    /// Banda para la viñeta (`SceneStyle::Image`): el render dibuja la imagen centrada aquí.
    scene_image: Option<Rectf>,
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
    /// Puntuación colgante / márgenes ópticos: la puntuación de cierre sobresale del
    /// margen derecho (en líneas justificadas) y la de apertura del izquierdo, para que el
    /// borde se vea ópticamente recto. Default false (salida idéntica al modo previo).
    pub hanging_punct: bool,
    /// Rejilla de base: las baselines se enganchan a una grilla de paso `line_height`
    /// anclada en `body_top`, de modo que líneas de páginas enfrentadas coinciden. El
    /// espacio entre párrafos y los separadores de escena se redondean a líneas enteras.
    /// Default false.
    pub baseline_grid: bool,
    // Nota: el modo de flujo del hueco (interrumpido/columnas) ya NO vive aquí; es
    // POR INSERTO (InsertGeom.columns) y el motor lo agrega por página.
}

/// ¿Carácter que "cuelga" en el margen DERECHO? (puntuación de cierre + guiones.)
fn hangs_right(c: char) -> bool {
    matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | '-' | '\u{2013}' | '\u{2014}'
        | ')' | ']' | '»' | '”' | '’' | '"' | '\'')
}

/// ¿Carácter que "cuelga" en el margen IZQUIERDO? (puntuación de apertura.)
fn hangs_left(c: char) -> bool {
    matches!(c, '«' | '“' | '‘' | '¿' | '¡' | '(' | '[' | '"' | '\'')
}

/// Redondea `y` hacia ABAJO-en-la-página (siguiente línea de grilla ≥ y) sobre la grilla
/// `origin + k·step`. Con epsilon para no saltar de más cuando `y` ya está sobre la grilla.
fn snap_to_grid(y: f32, origin: f32, step: f32) -> f32 {
    if step <= 0.0 {
        return y;
    }
    let k = ((y - origin) / step - 1e-3).ceil();
    origin + k * step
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
    /// Filete horizontal centrado (regla fina). Ancho = `rule_width_frac` del cuerpo.
    Line,
    /// Viñeta: imagen centrada (la provee el render). Alto = `image_h`; el ancho se deriva
    /// del aspecto de la imagen al dibujar (object-fit contain en la banda).
    Image,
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
    /// Ancho del filete (`Line`) como fracción del ancho del cuerpo. Default 0.30.
    #[serde(default = "default_rule_frac")]
    pub rule_width_frac: f32,
    /// Alto reservado para la viñeta (`Image`) en px/pt. Default 24. El render dibuja la
    /// imagen centrada a esta altura (manteniendo aspecto).
    #[serde(default = "default_scene_image_h")]
    pub image_h: f32,
    /// Ruta/nombre del PNG de la viñeta (`Image`), para el contrato JSON. El motor (lib)
    /// no lo lee: lo decodifica el consumidor (main.rs) → `RenderOpts.scene_image`.
    #[serde(default)]
    pub image_src: String,
}

fn default_rule_frac() -> f32 {
    0.30
}

fn default_scene_image_h() -> f32 {
    24.0
}

impl Default for SceneBreakConfig {
    fn default() -> Self {
        Self { style: SceneStyle::None, glyph: String::new(), space_before: 0.0, space_after: 0.0, rule_width_frac: default_rule_frac(), image_h: default_scene_image_h(), image_src: String::new() }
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

/// ¿El párrafo es un salto de página manual? ([pagebreak], [pb], <pagebreak>).
fn para_is_page_break(words: &[Token]) -> bool {
    words.len() == 1 && (words[0].text == "[pagebreak]" || words[0].text == "[pb]" || words[0].text == "<pagebreak>")
}

/// ¿El párrafo es un marcador de ANCLA de imagen? (`[anchor:ID]`). Lo emite el adaptador
/// justo antes del párrafo al que se ancla un inserto; viaja con el texto y aterriza en la
/// hoja donde caiga ese párrafo. No imprime nada: `strip_keep_markers` lo quita y registra
/// su posición; `flow_document` (con `anchor_out`) reporta en qué hoja física cayó. Así la
/// página del inserto la resuelve el flujo, no un cálculo de índices replicado en el front.
fn para_is_anchor(words: &[Token]) -> Option<String> {
    if words.len() == 1 {
        let t = &words[0].text;
        if let Some(inner) = t.strip_prefix("[anchor:").and_then(|s| s.strip_suffix(']')) {
            return Some(inner.to_string());
        }
    }
    None
}

/// ¿El párrafo es un salto de COLUMNA manual? ([columnbreak], [colbreak], [cb]). Solo tiene
/// efecto en modo columnas (banda de inserto con 2 segmentos): cierra la columna actual y el
/// texto sigue en la siguiente. Fuera de columnas se ignora (no se imprime).
fn para_is_column_break(words: &[Token]) -> bool {
    words.len() == 1 && (words[0].text == "[columnbreak]" || words[0].text == "[colbreak]" || words[0].text == "[cb]")
}

/// Escala de párrafo según su nivel de subtítulo: `[h2]` agrandado; `[h3]` y normal 1.0.
fn head_scale(heads: &[u8], para: usize) -> f32 {
    match heads.get(para) {
        Some(2) => H2_SCALE,
        _ => 1.0,
    }
}

/// ¿El párrafo abre un bloque keep-together? ([keep]).
fn para_is_keep_open(words: &[Token]) -> bool {
    words.len() == 1 && words[0].text == "[keep]"
}
/// ¿El párrafo cierra un bloque keep-together? ([endkeep], [/keep]).
fn para_is_keep_close(words: &[Token]) -> bool {
    words.len() == 1 && (words[0].text == "[endkeep]" || words[0].text == "[/keep]")
}

/// Extrae los marcadores keep-together (`[keep]` … `[endkeep]`) de la lista de párrafos:
/// los quita (no se imprimen) y devuelve, alineado a los párrafos RESTANTES, el id de grupo
/// keep de cada uno (`None` = fuera de keep). Los párrafos de un mismo grupo no deben
/// partirse entre hojas (lo hace cumplir `decide_keep`). Anidamientos colapsan al grupo
/// exterior (por profundidad). Un `[endkeep]` sin abrir se ignora.
fn strip_keep_markers(paras: Vec<Vec<Token>>) -> (Vec<Vec<Token>>, Vec<Option<usize>>, Vec<u8>, Vec<(String, usize)>) {
    let mut out: Vec<Vec<Token>> = Vec::with_capacity(paras.len());
    let mut groups: Vec<Option<usize>> = Vec::with_capacity(paras.len());
    let mut heads: Vec<u8> = Vec::with_capacity(paras.len());
    // Anclas: (id, índice del párrafo que SIGUE al marcador, ya en la numeración stripeada).
    let mut anchors: Vec<(String, usize)> = Vec::new();
    let mut depth = 0usize;
    let mut next_gid = 0usize;
    let mut cur_g: Option<usize> = None;
    for mut p in paras {
        // Marcador de ancla: se quita y se registra apuntando al PRÓXIMO párrafo real
        // (`out.len()` = índice que tendrá ese párrafo). No imprime ni rompe la página.
        if let Some(id) = para_is_anchor(&p) {
            anchors.push((id, out.len()));
            continue;
        }
        if para_is_keep_open(&p) {
            if depth == 0 {
                cur_g = Some(next_gid);
                next_gid += 1;
            }
            depth += 1;
            continue;
        }
        if para_is_keep_close(&p) {
            if depth > 0 {
                depth -= 1;
                if depth == 0 {
                    cur_g = None;
                }
            }
            continue;
        }
        // Subtítulo: párrafo que ARRANCA con `[h2]`/`[h3]` (separado por espacio).
        // El marcador se quita; el resto del párrafo va en negrita (la cara la resuelve
        // el flujo normal) y `heads` registra el nivel: [h2] además escala (H2_SCALE).
        let head = match p.first().map(|t| t.text.as_str()) {
            Some("[h2]") => 2u8,
            Some("[h3]") => 3u8,
            _ => 0u8,
        };
        if head != 0 {
            p.remove(0);
            if p.is_empty() {
                continue; // marcador sin texto: no imprime nada
            }
            p[0].space_before = false; // el hueco era del marcador
            for t in &mut p {
                t.style.bold = true;
            }
        }
        heads.push(head);
        groups.push(if depth > 0 { cur_g } else { None });
        out.push(p);
    }
    // Keep-with-next implícito: un subtítulo nunca queda solo al pie — forma grupo keep
    // con el párrafo SIGUIENTE (si ninguno trae ya grupo explícito; si el siguiente lo
    // trae, el subtítulo se une a ese grupo).
    for i in 0..out.len() {
        if heads[i] != 0 && groups[i].is_none() {
            if let Some(next) = groups.get(i + 1).copied() {
                match next {
                    Some(g) => groups[i] = Some(g),
                    None => {
                        groups[i] = Some(next_gid);
                        groups[i + 1] = Some(next_gid);
                        next_gid += 1;
                    }
                }
            }
        }
    }
    (out, groups, heads, anchors)
}

/// Comillas tipográficas por idioma: `"`→par doble y `'`→par simple/apóstrofo según
/// contexto (apertura tras espacio o signo de apertura; cierre/apóstrofo en otro caso).
/// `q` da los glifos (es/en “ ”, fr/it/pt « », de „ “). Heurística sin diccionario.
pub(crate) fn smartify(s: &str, q: crate::hyphen::QuoteStyle) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut prev = ' '; // el inicio cuenta como espacio → primera comilla = apertura
    for (i, &c) in chars.iter().enumerate() {
        match c {
            '"' => {
                let opening = prev.is_whitespace() || matches!(prev, '(' | '[' | '{' | '¿' | '¡' | '\u{2014}' | '\u{2013}');
                out.push(if opening { q.open_double } else { q.close_double });
            }
            '\'' => {
                let next = chars.get(i + 1).copied().unwrap_or(' ');
                if prev.is_alphanumeric() && next.is_alphanumeric() {
                    out.push('\u{2019}'); // apóstrofo: rock'n → rock’n (siempre ’, no varía por idioma)
                } else if prev.is_whitespace() || matches!(prev, '(' | '[' | '{') {
                    out.push(q.open_single);
                } else {
                    out.push(q.close_single);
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
/// Posición de superíndice/subíndice de un run: tamaño reducido (`SCRIPT_SCALE`) y
/// baseline desplazada (arriba `SUPER_RISE` / abajo `SUB_DROP`). No cambia la face.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptPos {
    #[default]
    Normal,
    Super,
    Sub,
}

/// Estilo en línea de un tramo de texto. bold/italic eligen la FACE real del
/// catálogo; underline/strike los dibuja el motor (líneas, no fuente). `color`,
/// `highlight` y `script` (super/subíndice) son aditivos: default = comportamiento previo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Deserialize)]
pub struct RunStyle {
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
    #[serde(default)]
    pub underline: bool,
    #[serde(default)]
    pub strike: bool,
    /// Color de tinta del run (RGB). None = color del cuerpo.
    #[serde(default)]
    pub color: Option<[u8; 3]>,
    /// Color de RESALTADO (marcador detrás del texto). None = sin resaltado.
    #[serde(default)]
    pub highlight: Option<[u8; 3]>,
    /// Superíndice / subíndice.
    #[serde(default)]
    pub script: ScriptPos,
}

/// Escala de super/subíndices respecto al cuerpo.
pub const SCRIPT_SCALE: f32 = 0.62;
/// Subida de la baseline del superíndice (fracción del em del cuerpo).
const SUPER_RISE: f32 = 0.36;
/// Bajada de la baseline del subíndice (fracción del em del cuerpo).
const SUB_DROP: f32 = 0.14;
/// Escala del subtítulo `[h2]` (el `[h3]` va al tamaño del cuerpo, solo negrita).
pub const H2_SCALE: f32 = 1.18;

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
#[derive(Clone, Debug, PartialEq, Eq)]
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

    /// Default del repo para tests/examples: `$PAGED_RS_FONTS` si está definido, si no
    /// `paged-rs/fonts/` vía CARGO_MANIFEST_DIR. El env var permite apuntar a la carpeta
    /// canónica empaquetada (o a otra fuente) sin recompilar ni tocar la COPIA de tests.
    pub fn repo_default() -> Self {
        let dir = std::env::var_os("PAGED_RS_FONTS")
            .map(PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../fonts"));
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

    /// Sustituye la ruta de un rol (usado para caer a la regular si una face falta).
    fn set_role_path(&mut self, idx: usize, path: PathBuf) {
        match idx {
            0 => self.regular = path,
            1 => self.bold = path,
            2 => self.italic = path,
            _ => self.bold_italic = path,
        }
    }
}

/// (weight, style) que fontdb parseó de cada face, por rol. Copy.
#[derive(Clone, Copy)]
struct FaceRole {
    weight: Weight,
    style: Style,
}

/// FxHash (algoritmo de rustc-hash): multiplicativo, sin DoS-resistance — válido aquí
/// porque las claves son palabras del documento, no input adversarial de red. ~3-5× más
/// rápido que SipHash en claves cortas; estas cachés reciben >1M lookups por paginación.
#[derive(Clone, Copy, Default)]
pub(crate) struct FxHasher {
    hash: u64,
}

impl FxHasher {
    #[inline]
    fn add(&mut self, word: u64) {
        self.hash = (self.hash.rotate_left(5) ^ word).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

impl std::hash::Hasher for FxHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.hash
    }
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for c in &mut chunks {
            self.add(u64::from_le_bytes(c.try_into().unwrap()));
        }
        let rem = chunks.remainder();
        if !rem.is_empty() {
            let mut buf = [0u8; 8];
            buf[..rem.len()].copy_from_slice(rem);
            self.add(u64::from_le_bytes(buf));
        }
    }
    #[inline]
    fn write_u8(&mut self, v: u8) {
        self.add(v as u64);
    }
    #[inline]
    fn write_usize(&mut self, v: usize) {
        self.add(v as u64);
    }
}

pub(crate) type FxMap<K, V> = HashMap<K, V, std::hash::BuildHasherDefault<FxHasher>>;

pub struct Typesetter {
    font_system: FontSystem,
    swash: SwashCache,
    scratch: Buffer,
    space_w: f32,
    /// Caché de medición por rol de face (índice directo 0..3) → texto. underline/strike
    /// no entran (no cambian ancho); el rol colapsa bold/italic. Array para mirar con
    /// `&str` sin hash del rol ni String en cada acierto.
    measure_cache: [FxMap<String, f32>; 4],
    /// Caché de guionado: (idioma, left_min, right_min) → palabra → offsets de corte.
    /// Evita re-silabear la misma palabra (lookahead de viudas + overflow la repiten).
    hyphen_cache: HashMap<(crate::hyphen::DocLang, usize, usize), FxMap<String, Vec<usize>>>,
    /// Caché de `measure_styled`/`measure_run_at` (texto fuera del tamaño del cuerpo):
    /// (tamaño.bits, flags, texto) → ancho. flags: bit0 italic (measure_styled, attrs sin
    /// familia) | 4+face_index (measure_run_at, face real). Namespaces disjuntos.
    styled_cache: FxMap<(u32, u8, String), f32>,
    /// Caché de tokenización por capítulo: (hash, len texto, nº runs) → (paras, keep_group).
    /// Tokenizar es puro parsing (no depende de métricas): solo invalida el contenido.
    /// Arc para compartir sin pelear con el préstamo `&mut self` del flujo. Tope burdo:
    /// al pasar de 64 entradas se vacía (libros reales: decenas de capítulos estables).
    paras_cache: FxMap<(u64, usize, usize), std::sync::Arc<(Vec<Vec<Token>>, Vec<Option<usize>>, Vec<u8>, Vec<(String, usize)>)>>,
    /// Familia tipográfica (las 4 faces la comparten, name ID 16).
    family: String,
    /// weight+style por rol [regular, bold, italic, bold-italic].
    roles: [FaceRole; 4],
    /// Catálogo (rutas de las 4 faces) con el que se construyó. El backend PDF
    /// lo necesita para cargar las MISMAS fuentes que usamos para medir.
    catalog: FontCatalog,
    /// Fuente de RESPALDO (fallback) para glifos que el catálogo no cubre (emoji, CJK…).
    /// Vive en su PROPIO font-system aislado: añadirla al db primario haría que cosmic-text
    /// pisara la fuente principal incluso en glifos cubiertos. `None` = sin respaldo (tofu).
    fb: Option<FbSystem>,
    /// Caché de cobertura de la PRIMARIA por carácter (glyph_id != 0). Evita re-shapear.
    coverage: HashMap<char, bool>,
}

/// Sistema de fallback aislado: su propio `FontSystem`/`SwashCache`/buffer y el archivo
/// con que se cargó (para no recargar si no cambia). Solo se usa para los glifos que la
/// fuente principal no tiene; la principal nunca lo ve.
struct FbSystem {
    fs: FontSystem,
    swash: SwashCache,
    scratch: Buffer,
    family: String,
    path: std::path::PathBuf,
}

impl Typesetter {
    /// Nombre de familia (name ID 16) que fontdb parseó de la face regular. Lo usa la
    /// exportación DOCX para el `w:rFonts`/`w:fontKey` y así casar el nombre embebido.
    pub fn family(&self) -> &str {
        &self.family
    }

    /// Conveniencia para tests/examples: carga el catálogo del repo (AmazonEndure).
    pub fn new(font_size: f32, line_height: f32) -> Self {
        Self::with_catalog(font_size, line_height, FontCatalog::repo_default())
    }

    /// Constructor canónico (panica si falla la carga). Conveniencia sobre
    /// `try_with_catalog`; úsalo cuando un fallo de fuentes deba abortar (tests/examples).
    pub fn with_catalog(font_size: f32, line_height: f32, catalog: FontCatalog) -> Self {
        Self::try_with_catalog(font_size, line_height, catalog)
            .unwrap_or_else(|e| panic!("Typesetter: {e}"))
    }

    /// Carga EXCLUSIVAMENTE las 4 faces del catálogo (ignora las del sistema). Mapea
    /// cada archivo a su rol leyendo lo que fontdb parseó (familia/weight/style), sin
    /// adivinar por nombre.
    ///
    /// Tolerancia a faces ausentes: la REGULAR es obligatoria (sin ella no hay con qué
    /// medir); bold/italic/bold-italic que falten caen a la regular (peor estética, sin
    /// pánico). Devuelve `Err` solo si la regular falta o no se puede parsear.
    pub fn try_with_catalog(font_size: f32, line_height: f32, catalog: FontCatalog) -> Result<Self, String> {
        let (mut font_system, roles, family, catalog_for_pdf) = Self::build_font_system(catalog)?;
        let metrics = Metrics::new(font_size, line_height);
        let mut scratch = Buffer::new(&mut font_system, metrics);
        // Ancho sin límite => sin wrap; medimos el avance real de cada palabra.
        scratch.set_size(&mut font_system, None, None);

        let mut ts = Typesetter {
            font_system,
            swash: SwashCache::new(),
            scratch,
            space_w: 0.0,
            measure_cache: Default::default(),
            hyphen_cache: HashMap::new(),
            styled_cache: Default::default(),
            paras_cache: Default::default(),
            family,
            roles,
            catalog: catalog_for_pdf,
            fb: None,
            coverage: HashMap::new(),
        };
        // Avance de un espacio ≈ ancho("a a") - ancho("aa") con la face regular.
        ts.space_w = (ts.raw_measure("a a", RunStyle::default())
            - ts.raw_measure("aa", RunStyle::default()))
        .max(0.0);
        Ok(ts)
    }

    /// Carga las 4 faces del catálogo en un `FontSystem` EXCLUSIVO (db propia, sin las del
    /// sistema). Devuelve también los roles parseados, la familia (name ID 16) y el catálogo
    /// resuelto (con los roles ausentes ya caídos a la regular). Compartido por el constructor
    /// y por `ensure_catalog`. La REGULAR es obligatoria; el resto cae a la regular si falta.
    fn build_font_system(mut catalog: FontCatalog) -> Result<(FontSystem, [FaceRole; 4], String, FontCatalog), String> {
        // La regular ancla todo: si no existe, no hay con qué medir.
        if !catalog.regular.exists() {
            return Err(format!("falta la fuente regular: {}", catalog.regular.display()));
        }
        // Roles secundarios ausentes → caen a la regular (en medición y en el PDF).
        for idx in 1..4 {
            if !catalog.role_path(idx).exists() {
                let reg = catalog.regular.clone();
                catalog.set_role_path(idx, reg);
            }
        }

        // fontdb SOLO con nuestras 4 faces. Carga por archivo, en orden de rol.
        let catalog_for_pdf = catalog.clone();
        let mut db = fontdb::Database::new();
        let mut roles = [FaceRole { weight: Weight::NORMAL, style: Style::Normal }; 4];
        let mut family = String::new();
        for idx in 0..4 {
            let path = catalog.role_path(idx);
            let before: Vec<fontdb::ID> = db.faces().map(|f| f.id).collect();
            db.load_font_file(path)
                .map_err(|e| format!("no se pudo cargar la fuente {}: {e}", path.display()))?;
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
        let font_system = FontSystem::new_with_locale_and_db("es".to_string(), db);
        Ok((font_system, roles, family, catalog_for_pdf))
    }

    /// Cambia la familia tipográfica del CUERPO sin reconstruir el Typesetter: recarga las 4
    /// faces del nuevo catálogo en un font-system exclusivo y vacía las cachés que dependen de
    /// la fuente (medición, estilo, cobertura). No-op si el catálogo coincide con el activo (la
    /// app llama esto en cada render). El fallback es independiente y se conserva.
    ///
    /// Si la carga falla (p. ej. la regular no existe) devuelve `Err` y NO toca el estado
    /// actual: el documento sigue componiéndose con la fuente previa.
    pub fn ensure_catalog(&mut self, catalog: FontCatalog) -> Result<(), String> {
        if self.catalog == catalog {
            return Ok(()); // ya activo: camino rápido habitual
        }
        let (mut font_system, roles, family, catalog_for_pdf) = Self::build_font_system(catalog)?;
        let metrics = self.scratch.metrics();
        let mut scratch = Buffer::new(&mut font_system, metrics);
        scratch.set_size(&mut font_system, None, None);

        self.font_system = font_system;
        self.swash = SwashCache::new();
        self.scratch = scratch;
        self.roles = roles;
        self.family = family;
        self.catalog = catalog_for_pdf;
        // Cachés dependientes de la fuente primaria: invalidar. (hyphen/paras son por
        // idioma/contenido, no por fuente → se conservan.)
        for m in &mut self.measure_cache { m.clear(); }
        self.styled_cache.clear();
        self.coverage.clear();
        self.space_w = (self.raw_measure("a a", RunStyle::default())
            - self.raw_measure("aa", RunStyle::default()))
        .max(0.0);
        Ok(())
    }

    pub fn metrics(&self) -> Metrics {
        self.scratch.metrics()
    }

    /// Ejecuta `f` con las métricas (font_size, line_height) cambiadas temporalmente,
    /// restaurando las del cuerpo al volver. Para dibujar folios/ToC con tamaño propio
    /// (medición + rasterización comparten estas métricas). No-op si ya coinciden.
    pub fn with_metrics<R>(&mut self, font_size: f32, line_height: f32, f: impl FnOnce(&mut Self) -> R) -> R {
        let saved = self.scratch.metrics();
        self.ensure_metrics(font_size, line_height);
        let r = f(self);
        self.ensure_metrics(saved.font_size, saved.line_height);
        r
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
            for m in &mut self.measure_cache { m.clear(); }
            if let Some(fb) = self.fb.as_mut() {
                fb.scratch.set_metrics(&mut fb.fs, Metrics::new(font_size, line_height));
            }
        }
    }

    /// Define (o quita) la fuente de RESPALDO para glifos ausentes. La app la comparte por
    /// documento (mismo archivo para PNG y PDF → alineados). Carga perezosa: si el `path` no
    /// cambia, no recarga; si falla la carga, queda sin respaldo (sin pánico). `None` = quita.
    pub fn set_fallback(&mut self, path: Option<&std::path::Path>) {
        match path {
            None => {
                if self.fb.is_some() {
                    self.fb = None;
                    for m in &mut self.measure_cache { m.clear(); }
                }
            }
            Some(p) => {
                if self.fb.as_ref().map(|f| f.path.as_path()) == Some(p) {
                    return; // ya cargado
                }
                let mut db = fontdb::Database::new();
                if db.load_font_file(p).is_err() {
                    return; // archivo inválido → seguimos sin respaldo
                }
                let family = match db.faces().next().and_then(|f| f.families.first().map(|(n, _)| n.clone())) {
                    Some(f) => f,
                    None => return,
                };
                let mut fs = FontSystem::new_with_locale_and_db("es".to_string(), db);
                let m = self.scratch.metrics();
                let mut scratch = Buffer::new(&mut fs, m);
                scratch.set_size(&mut fs, None, None);
                self.fb = Some(FbSystem { fs, swash: SwashCache::new(), scratch, family, path: p.to_path_buf() });
                for m in &mut self.measure_cache { m.clear(); }
            }
        }
    }

    /// Ruta del archivo de respaldo activo (para que el backend PDF cargue el MISMO).
    pub fn fallback_path(&self) -> Option<&std::path::Path> {
        self.fb.as_ref().map(|f| f.path.as_path())
    }

    /// ¿La fuente PRIMARIA cubre este carácter? (glyph_id != 0 al shapear con la regular).
    /// Cacheado. El espacio y los controles cuentan como cubiertos (no se sustituyen).
    fn covers(&mut self, c: char) -> bool {
        if c.is_whitespace() || c.is_control() {
            return true;
        }
        if let Some(&v) = self.coverage.get(&c) {
            return v;
        }
        let fam = self.family.clone();
        let attrs = Attrs::new().family(Family::Name(&fam));
        let mut tmp = [0u8; 4];
        self.scratch.set_text(&mut self.font_system, c.encode_utf8(&mut tmp), attrs, Shaping::Advanced);
        self.scratch.shape_until_scroll(&mut self.font_system, false);
        let gid = self.scratch.layout_runs().next().and_then(|r| r.glyphs.first().map(|g| g.glyph_id)).unwrap_or(0);
        let v = gid != 0;
        self.coverage.insert(c, v);
        v
    }

    /// Parte un texto en tramos consecutivos por cobertura: `(tramo, es_fallback)`. Sin
    /// respaldo configurado devuelve un único tramo primario (camino rápido habitual).
    fn coverage_runs(&mut self, s: &str) -> Vec<(String, bool)> {
        if self.fb.is_none() {
            return vec![(s.to_string(), false)];
        }
        let mut runs: Vec<(String, bool)> = Vec::new();
        for c in s.chars() {
            let fb = !self.covers(c);
            match runs.last_mut() {
                Some((buf, last_fb)) if *last_fb == fb => buf.push(c),
                _ => runs.push((c.to_string(), fb)),
            }
        }
        if runs.is_empty() {
            runs.push((String::new(), false));
        }
        runs
    }

    /// Mide un tramo con la fuente de RESPALDO (su propio font-system, tamaño del cuerpo).
    fn fb_measure(&mut self, s: &str) -> f32 {
        let fb = match self.fb.as_mut() {
            Some(f) => f,
            None => return 0.0,
        };
        let fam = fb.family.clone();
        let attrs = Attrs::new().family(Family::Name(&fam));
        fb.scratch.set_text(&mut fb.fs, s, attrs, Shaping::Advanced);
        fb.scratch.shape_until_scroll(&mut fb.fs, false);
        fb.scratch.layout_runs().next().map(|r| r.line_w).unwrap_or(0.0)
    }

    /// Mide una palabra que puede mezclar primaria + respaldo: suma el ancho de cada tramo
    /// con su font-system. (El kerning entre tramos —fronteras de script— se ignora.)
    fn measure_with_fallback(&mut self, word: &str, style: RunStyle) -> f32 {
        let runs = self.coverage_runs(word);
        if runs.len() == 1 && !runs[0].1 {
            return self.raw_measure(word, style);
        }
        let mut sum = 0.0;
        for (piece, fb) in runs {
            sum += if fb { self.fb_measure(&piece) } else { self.raw_measure(&piece, style) };
        }
        sum
    }

    /// Para el backend PDF: parte un texto en tramos `(texto, dx, es_fallback)` donde `dx` es
    /// el desplazamiento x desde el inicio (medido con el font-system de cada tramo, igual que
    /// el PNG). Sin respaldo configurado devuelve un único tramo primario en dx=0.
    pub fn pdf_coverage_runs(&mut self, text: &str, style: RunStyle) -> Vec<(String, f32, bool)> {
        if self.fb.is_none() {
            return vec![(text.to_string(), 0.0, false)];
        }
        let runs = self.coverage_runs(text);
        if runs.len() == 1 && !runs[0].1 {
            return vec![(text.to_string(), 0.0, false)];
        }
        let mut out = Vec::with_capacity(runs.len());
        let mut dx = 0.0;
        for (piece, fb) in runs {
            let w = if fb { self.fb_measure(&piece) } else { self.raw_measure(&piece, style) };
            out.push((piece, dx, fb));
            dx += w;
        }
        out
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
        prof::MEASURE_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let fi = style.face_index();
        if let Some(w) = self.measure_cache[fi].get(word) {
            return *w;
        }
        prof::MEASURE_MISSES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let t = std::time::Instant::now();
        let w = if self.fb.is_some() {
            self.measure_with_fallback(word, style)
        } else {
            self.raw_measure(word, style)
        };
        prof::MEASURE_MISS_NS.fetch_add(t.elapsed().as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
        self.measure_cache[fi].insert(word.to_string(), w);
        w
    }

    /// Offsets de corte de guion de una palabra, CACHEADOS por (idioma, mins). Devuelve
    /// una copia (Vec corto) para no atar el préstamo de `self` durante el bucle de
    /// medición. Misma salida que `hyphen::break_offsets`.
    fn break_offsets(&mut self, word: &str, lang: crate::hyphen::DocLang, left_min: usize, right_min: usize) -> Vec<usize> {
        prof::HYPH_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let key = (lang, left_min, right_min);
        if let Some(offs) = self.hyphen_cache.get(&key).and_then(|m| m.get(word)) {
            return offs.clone();
        }
        prof::HYPH_MISSES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let offs = crate::hyphen::break_offsets(word, lang, left_min, right_min);
        self.hyphen_cache.entry(key).or_default().insert(word.to_string(), offs.clone());
        offs
    }

    /// Rasteriza una palabra en `buf` (RGBA opaco) con su esquina sup-izq en (x, y),
    /// usando la face del estilo (bold/italic). Si hay respaldo y la palabra mezcla glifos
    /// cubiertos/ausentes, dibuja cada tramo con su font-system (mismo archivo que el PDF).
    fn draw_word(&mut self, buf: &mut Canvas, word: &str, x: f32, y: f32, color: Color, style: RunStyle) {
        if self.fb.is_none() {
            self.draw_run_primary(buf, word, x, y, color, style);
            return;
        }
        let runs = self.coverage_runs(word);
        if runs.len() == 1 && !runs[0].1 {
            self.draw_run_primary(buf, word, x, y, color, style);
            return;
        }
        let mut cx = x;
        for (piece, fb) in runs {
            if fb {
                self.draw_run_fb(buf, &piece, cx, y, color);
                cx += self.fb_measure(&piece);
            } else {
                self.draw_run_primary(buf, &piece, cx, y, color, style);
                cx += self.raw_measure(&piece, style);
            }
        }
    }

    /// Rasteriza un tramo con la fuente PRIMARIA (face del estilo).
    fn draw_run_primary(&mut self, buf: &mut Canvas, word: &str, x: f32, y: f32, color: Color, style: RunStyle) {
        let fam = self.family.clone();
        let attrs = self.face_attrs(style, &fam);
        self.scratch.set_text(&mut self.font_system, word, attrs, Shaping::Advanced);
        self.scratch.shape_until_scroll(&mut self.font_system, false);
        let (ox, oy) = (x.round() as i32, y.round() as i32);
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
    }

    /// Rasteriza un tramo con la fuente de RESPALDO (su font-system aislado).
    fn draw_run_fb(&mut self, buf: &mut Canvas, word: &str, x: f32, y: f32, color: Color) {
        let fb = match self.fb.as_mut() {
            Some(f) => f,
            None => return,
        };
        let fam = fb.family.clone();
        let attrs = Attrs::new().family(Family::Name(&fam));
        fb.scratch.set_text(&mut fb.fs, word, attrs, Shaping::Advanced);
        fb.scratch.shape_until_scroll(&mut fb.fs, false);
        let (ox, oy) = (x.round() as i32, y.round() as i32);
        fb.scratch.draw(&mut fb.fs, &mut fb.swash, color, |gx, gy, gw, gh, c| {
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
    }

    /// Mide texto a un tamaño/estilo dado SIN tocar la caché del cuerpo (guarda/restaura
    /// las métricas). Para rótulos de apertura y versalitas.
    pub fn measure_styled(&mut self, text: &str, font_size: f32, italic: bool) -> f32 {
        let key = (font_size.to_bits(), italic as u8, text.to_string());
        if let Some(w) = self.styled_cache.get(&key) {
            return *w;
        }
        let saved = self.scratch.metrics();
        self.scratch
            .set_metrics(&mut self.font_system, Metrics::new(font_size, font_size * 1.25));
        let attrs = if italic { Attrs::new().style(Style::Italic) } else { Attrs::new() };
        self.scratch.set_text(&mut self.font_system, text, attrs, Shaping::Advanced);
        self.scratch.shape_until_scroll(&mut self.font_system, false);
        let w = self.scratch.layout_runs().next().map(|r| r.line_w).unwrap_or(0.0);
        self.scratch.set_metrics(&mut self.font_system, saved); // restaura métricas del cuerpo
        self.styled_cache.insert(key, w);
        w
    }

    /// Mide un run a un tamaño arbitrario con su FACE real (bold/italic del catálogo).
    /// Para super/subíndices y subtítulos escalados. Cacheado (namespace 4+face).
    pub fn measure_run_at(&mut self, text: &str, font_size: f32, style: RunStyle) -> f32 {
        let key = (font_size.to_bits(), 4 + style.face_index() as u8, text.to_string());
        if let Some(w) = self.styled_cache.get(&key) {
            return *w;
        }
        let saved = self.scratch.metrics();
        self.scratch
            .set_metrics(&mut self.font_system, Metrics::new(font_size, font_size * 1.25));
        let fam = self.family.clone();
        let attrs = self.face_attrs(style, &fam);
        self.scratch.set_text(&mut self.font_system, text, attrs, Shaping::Advanced);
        self.scratch.shape_until_scroll(&mut self.font_system, false);
        let w = self.scratch.layout_runs().next().map(|r| r.line_w).unwrap_or(0.0);
        self.scratch.set_metrics(&mut self.font_system, saved);
        self.styled_cache.insert(key, w);
        w
    }

    /// Dibuja un run a tamaño arbitrario con su FACE real (bold/italic), esquina sup-izq
    /// en (x, y). Para super/subíndices y subtítulos escalados (PNG).
    pub fn draw_run_at(
        &mut self,
        buf: &mut Canvas,
        text: &str,
        x_left: f32,
        y_top: f32,
        font_size: f32,
        style: RunStyle,
        rgb: (u8, u8, u8),
    ) {
        let saved = self.scratch.metrics();
        self.scratch
            .set_metrics(&mut self.font_system, Metrics::new(font_size, font_size * 1.25));
        let fam = self.family.clone();
        let attrs = self.face_attrs(style, &fam);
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
        // CAPITAL ELEVADA: la base de la mayúscula se sienta en la línea base de SU
        // PROPIA línea (la 1ª del cuerpo) y la letra crece HACIA ARRIBA. No es un drop
        // cap: solo la 1ª línea reserva espacio (el hueco es de 1 línea, ver
        // prepare_chapters), las demás líneas NO se ven afectadas. El tamaño lo da
        // `font_size`. `drop` ya no aplica (siempre base en la línea propia).
        let _ = drop;
        let saved = self.scratch.metrics();
        self.scratch
            .set_metrics(&mut self.font_system, Metrics::new(font_size, font_size * 1.05));
        self.scratch.set_text(&mut self.font_system, letter, Attrs::new(), Shaping::Advanced);
        self.scratch.shape_until_scroll(&mut self.font_system, false);
        let line_y = self
            .scratch
            .layout_runs()
            .next()
            .map(|r| r.line_y)
            .unwrap_or(font_size * 0.8);
        // `hole` ahora es de 1 línea (la 1ª), así que `hole.bottom() − descenso` = la
        // línea base de esa línea. El origen sube `line_y` (ascendente) para que la
        // baseline del glifo caiga ahí; lo que sobra del glifo queda por encima.
        let baseline = hole.bottom() - body_line_height * 0.22;
        let y_top = baseline - line_y;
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
        // Si Some, NO se maqueta distinto: solo se REPORTA (id_ancla, hoja física global)
        // de cada marcador `[anchor:ID]` según dónde cayó su párrafo. Resolución de la
        // página de los insertos anclados (frozen: se mide sin sus huecos → sin loop).
        mut anchor_out: Option<&mut Vec<(String, usize)>>,
    ) -> Vec<PageLayout> {
        let flow_t = std::time::Instant::now();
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
                    push_special(&mut pages, &mut physical, si, sp.force_recto, sp.page_span.max(1), number_start);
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
                    rules: Vec::new(),
            scene_images: Vec::new(),
                    has_image: false,
                    chapter_index: ci,
                    is_chapter_start: false,
                    is_blank: true,
                    special: None,
                    special_ofs: 0,
                    bottom_gap: 0.0,
                    first_node: 0,
                });
                physical += 1;
            }

            // Runs si los hay (estilos en línea); si no, texto plano (compat).
            // Comillas tipográficas: pre-transforma el texto antes de tokenizar.
            let quotes = chap.lang.quotes();
            let tok_t = std::time::Instant::now();
            // Clave de la caché de tokenización: contenido + flags que afectan al parsing.
            let cache_key = {
                use std::hash::{Hash, Hasher};
                let mut h = FxHasher::default();
                chap.text.hash(&mut h);
                for r in &chap.runs {
                    r.text.hash(&mut h);
                    r.style.hash(&mut h); // estilo COMPLETO (color/highlight/script incluidos)
                }
                cfg.smart_quotes.hash(&mut h);
                chap.lang.hash(&mut h); // las comillas tipográficas dependen del idioma
                (h.finish(), chap.text.len(), chap.runs.len())
            };
            let entry = match self.paras_cache.get(&cache_key) {
                Some(e) => e.clone(),
                None => {
                    let paras: Vec<Vec<Token>> = if chap.runs.is_empty() {
                        if cfg.smart_quotes {
                            plain_to_paras(&smartify(&chap.text, quotes))
                        } else {
                            plain_to_paras(&chap.text) // sin clonar el texto completo
                        }
                    } else if cfg.smart_quotes {
                        let runs: Vec<StyledRun> = chap.runs.iter().map(|r| StyledRun { text: smartify(&r.text, quotes), style: r.style }).collect();
                        runs_to_paras(&runs)
                    } else {
                        runs_to_paras(&chap.runs)
                    };
                    // Extrae los marcadores keep-together y subtítulos: `keep_group[i]` =
                    // grupo del párrafo `i` (None = libre); `heads[i]` = nivel de subtítulo
                    // (0 normal, 2 `[h2]`, 3 `[h3]`). Los marcadores se quitan.
                    let (paras, keep_group, heads, anchors) = strip_keep_markers(paras);
                    let rc = std::sync::Arc::new((paras, keep_group, heads, anchors));
                    if self.paras_cache.len() >= 64 {
                        self.paras_cache.clear();
                    }
                    self.paras_cache.insert(cache_key, rc.clone());
                    rc
                }
            };
            let (paras, keep_group, heads) = (&entry.0, &entry.1, &entry.2);
            prof::TOK_NS.fetch_add(tok_t.elapsed().as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
            let hyph = if cfg.hyphenate { Some(chap.lang) } else { None };

            // Anclas de ESTE capítulo pendientes de resolver a hoja física (solo si se pidió).
            let mut chap_anchors: Vec<(String, usize)> =
                if anchor_out.is_some() { entry.3.clone() } else { Vec::new() };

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
                    Some((_, _, l, ec, ecc)) => {
                        prof::REUSE_HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        (l, ec, ecc)
                    }
                    None => {
                        prof::REUSE_MISSES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let t = std::time::Instant::now();
                        let r = self.fill_page(page, &holes, &paras, cur, cfg, hyph, body_top_pg, body_bottom, consec, scaps, split, recto, scene, body_top, is_first_page && chap.capital_hole.is_some(), heads);
                        prof::FILL_NS.fetch_add(t.elapsed().as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
                        prof::FILL_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        r
                    }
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
                let keep_t = std::time::Instant::now();
                let (keep, lookahead) = self.decide_keep(&lines, &paras, cfg, hyph, &next_holes, page, body_top, body_bottom, end_consec, end_cur, next_split, next_recto, scene, keep_group, heads);
                prof::KEEP_NS.fetch_add(keep_t.elapsed().as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
                // El lookahead ya viene con el cursor desde el que se compuso (clave de reuse).
                pending_lookahead = lookahead;

                // Cursor/racha de la hoja siguiente, ANTES de consumir `lines`.
                if keep < lines.len() {
                    cur = lines[keep].start;
                    consec = lines[..keep].iter().rev().take_while(|l| l.ends_hyphen).count();
                } else {
                    cur = end_cur;
                    consec = end_consec;
                }
                let bottom_gap = match lines[..keep].last() {
                    Some(l) => (body_bottom - (l.y + page.line_height)).max(0.0),
                    None => body_bottom - body_top_pg,
                };
                // MUEVE los placements (nada de clonar ~300 Strings por hoja).
                let mut placements = Vec::new();
                let mut rules = Vec::new();
                let mut scene_images = Vec::new();
                let mut lines = lines;
                for l in lines.drain(..keep) {
                    placements.extend(l.placements);
                    if let Some(r) = l.rule {
                        rules.push(r);
                    }
                    if let Some(si) = l.scene_image {
                        scene_images.push(si);
                    }
                }
                pages.push(PageLayout {
                    placements,
                    rules,
                    scene_images,
                    has_image: page_has_insert,
                    chapter_index: ci,
                    is_chapter_start: first_of_chapter,
                    is_blank: false,
                    special: None,
                    special_ofs: 0,
                    bottom_gap,
                    first_node: lines.first().map(|l| l.start.para).unwrap_or(0),
                });
                first_of_chapter = false;

                // Reporta las anclas cuyo párrafo ARRANCA en esta hoja → la imagen se queda
                // donde EMPIEZA el párrafo (incluso si éste ocupa varias hojas). `page_last_para`
                // = último párrafo con contenido en la hoja: si la hoja cierra a mitad de un
                // párrafo (sigue en la próxima) es `cur.para`; si cierra en frontera de párrafo
                // es `cur.para-1`. Decisión congelada (medido sin los huecos anclados → sin loop).
                if let Some(out) = anchor_out.as_deref_mut() {
                    if !chap_anchors.is_empty() {
                        let page_last_para = if cur.word == 0 && cur.off == 0 {
                            cur.para.saturating_sub(1)
                        } else {
                            cur.para
                        };
                        chap_anchors.retain(|(id, a)| {
                            if *a <= page_last_para { out.push((id.clone(), physical)); false } else { true }
                        });
                    }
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
                push_special(&mut pages, &mut physical, si, sp.force_recto, sp.page_span.max(1), number_start);
            }
        }
        prof::FLOW_NS.fetch_add(flow_t.elapsed().as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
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
        grid_origin: f32,
        has_capital: bool,
        heads: &[u8],
    ) -> (Vec<LineInfo>, Cur, usize) {
        let left = page.body_left(recto);
        let right = page.body_right(recto);
        let lh = page.line_height;
        let min_seg = page.font_size;
        let para_gap = cfg.para_gap;
        // Rejilla de base: engancha la grilla a `grid_origin` (el body_top REGULAR, igual en
        // todas las hojas) para que las líneas coincidan entre páginas enfrentadas.
        let grid = cfg.baseline_grid;
        let snap = |y: f32| if grid { snap_to_grid(y, grid_origin, lh) } else { y };

        let mut lines: Vec<LineInfo> = Vec::new();
        let mut cur = start;
        let mut y = snap(body_top);
        let mut bh: Vec<Rectf> = Vec::new(); // scratch de huecos de la banda

        loop {
            if cur.para >= paras.len() {
                break;
            }
            let words = &paras[cur.para];
            // Salto de página forzado: [pagebreak], [pb], <pagebreak>
            if cur.word == 0 && cur.off == 0 && para_is_page_break(words) {
                if !lines.is_empty() {
                    break;
                } else {
                    cur.para += 1;
                    cur.word = 0;
                    cur.off = 0;
                    consec = 0;
                    continue;
                }
            }
            // Separador de escena: párrafo que es solo separadores → ornamento/espacio
            // centrado (al inicio del párrafo). No se maqueta como texto literal.
            if scene.style != SceneStyle::None && cur.word == 0 && cur.off == 0 && para_is_scene_break(words) {
                // Alto de la banda del separador: la viñeta usa su propio alto; el resto, lh.
                let band = if scene.style == SceneStyle::Image { scene.image_h.max(1.0) } else { lh };
                let need = scene.space_before + band + scene.space_after;
                if !lines.is_empty() && y + need > body_bottom + 0.5 {
                    break; // no entra: empuja el corte a la hoja siguiente
                }
                y += scene.space_before;
                if scene.style == SceneStyle::Glyph && !scene.glyph.trim().is_empty() {
                    let w = self.measure_text(&scene.glyph);
                    let x = left + ((right - left) - w) / 2.0;
                    let placements = self.layout_line_at(&scene.glyph, x, y);
                    lines.push(LineInfo { placements, start: cur, para_index: cur.para, is_para_last: true, ends_hyphen: false, y, rule: None, scene_image: None });
                } else if scene.style == SceneStyle::Line {
                    // Filete fino centrado en la banda de la línea (mismo trazo que el rótulo).
                    let rw = (right - left) * scene.rule_width_frac.clamp(0.0, 1.0);
                    let rule = Rectf { x: left + ((right - left) - rw) / 2.0, y: y + lh * 0.5, w: rw, h: 1.6 };
                    lines.push(LineInfo { placements: Vec::new(), start: cur, para_index: cur.para, is_para_last: true, ends_hyphen: false, y, rule: Some(rule), scene_image: None });
                } else if scene.style == SceneStyle::Image {
                    // Banda para la viñeta (ancho = cuerpo, alto = image_h). El render centra
                    // la imagen real dentro, a escala. Si no hay imagen, queda el aire.
                    let band_rect = Rectf { x: left, y, w: right - left, h: band };
                    lines.push(LineInfo { placements: Vec::new(), start: cur, para_index: cur.para, is_para_last: true, ends_hyphen: false, y, rule: None, scene_image: Some(band_rect) });
                }
                y = snap(y + band + scene.space_after);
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
                y = snap(y + para_gap);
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
                    self.fill_span(paras, &mut cur, lseg, y, yb, cfg, hyph, &mut consec, lh, para_gap, heads);
                lines.append(&mut col_l);
                if cur.para < paras.len() && cur.word == 0 && cur.off == 0 && para_is_page_break(&paras[cur.para]) {
                    break;
                }
                let mut col_r =
                    self.fill_span(paras, &mut cur, rseg, y, yb, cfg, hyph, &mut consec, lh, para_gap, heads);
                lines.append(&mut col_r);
                if cur.para < paras.len() && cur.word == 0 && cur.off == 0 && para_is_page_break(&paras[cur.para]) {
                    break;
                }
                y = yb;
                continue;
            }

            // Salto de columna en modo INTERRUMPIDO (sin 2 columnas): no tiene efecto, se
            // ignora (no se imprime el marcador). Solo actúa dentro de `fill_span`.
            if cur.word == 0 && cur.off == 0 && para_is_column_break(words) {
                cur.para += 1;
                cur.word = 0;
                cur.off = 0;
                continue;
            }

            // Sangría de primera línea: la 1ª línea de un párrafo (word==0, off==0) arranca
            // + adentro, si queda ancho útil. Solo en modo interrumpido.
            // EXCEPCIÓN: la 1ª línea del capítulo cuando hay LETRA CAPITAL no se sangra — el
            // hueco de la capital ya empuja el texto a su derecha; sumarle la sangría dejaría
            // la palabra muy lejos de la capital (el texto debe pegarse a la capital).
            let capital_line = has_capital && cur.para == 0 && cur.word == 0 && cur.off == 0;
            if cfg.indent > 0.0 && cur.word == 0 && cur.off == 0 && !capital_line {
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
            let pscale = head_scale(heads, cur.para);
            let (placements, ends_hyphen) =
                self.fill_band(words, &mut cur, &segs, y, cfg, hyph, allow_hyphen, band_scaps, right - left, pscale);
            if !placements.is_empty() {
                let is_last = cur.word >= words.len();
                lines.push(LineInfo {
                    placements,
                    start: line_start,
                    para_index: line_start.para,
                    is_para_last: is_last,
                    ends_hyphen,
                    y,
                    rule: None,
                    scene_image: None,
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
        heads: &[u8],
    ) -> Vec<LineInfo> {
        let mut lines = Vec::new();
        let mut y = y_top;
        loop {
            if cur.para >= paras.len() {
                break;
            }
            let words = &paras[cur.para];
            if cur.word == 0 && cur.off == 0 && para_is_page_break(words) {
                break;
            }
            // Salto de columna: cierra esta columna (el llamador pasa a la siguiente). Si cae
            // al inicio de la columna (sin contenido aún), se ignora (no encadena saltos).
            if cur.word == 0 && cur.off == 0 && para_is_column_break(words) {
                if lines.is_empty() {
                    cur.para += 1;
                    cur.word = 0;
                    cur.off = 0;
                    continue;
                }
                break;
            }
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
            let pscale = head_scale(heads, cur.para);
            let (placements, ends_hyphen) =
                self.fill_band(words, cur, &[seg], y, cfg, hyph, allow_hyphen, None, seg.end - seg.start, pscale);
            if !placements.is_empty() {
                let is_last = cur.word >= words.len();
                lines.push(LineInfo {
                    placements,
                    start: line_start,
                    para_index: line_start.para,
                    is_para_last: is_last,
                    ends_hyphen,
                    y,
                    rule: None,
                    scene_image: None,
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
        full_width: f32,
        para_scale: f32,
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
                let script = style.script;
                let tw = if sc {
                    self.measure_styled(&tok.to_uppercase(), body_fs * SCAPS_SCALE, false)
                } else if para_scale != 1.0 {
                    // Subtítulo escalado ([h2]): face real (negrita) al tamaño escalado.
                    self.measure_run_at(tok, body_fs * para_scale, style)
                } else if script != ScriptPos::Normal {
                    self.measure_run_at(tok, body_fs * SCRIPT_SCALE, style)
                } else {
                    self.measure(tok, style)
                };
                // Espacio: 0 si es el primero del segmento o si el token está "glued".
                let space_w = if first || !token.space_before { 0.0 } else { self.space_w };

                if curx + space_w + tw <= seg.end + 0.5 {
                    let wx = curx + space_w;
                    let mut p = Placement::word(tok.to_string(), wx, y);
                    p.style = style;
                    // Una CONTINUACIÓN (cur.off>0: resto de palabra guionada/cortada) nunca
                    // lleva espacio: el hueco pertenece solo a la 1ª pieza del token.
                    p.space_before = token.space_before && cur.off == 0;
                    if sc {
                        p.upper = true;
                        p.scale = SCAPS_SCALE;
                    } else if para_scale != 1.0 {
                        p.scale = para_scale;
                    } else if script != ScriptPos::Normal {
                        p.scale = SCRIPT_SCALE;
                        // Baseline desplazada, HORNEADA en y: PNG y PDF alinean baselines
                        // de texto escalado contra el cuerpo, así que mover y mueve la base.
                        p.y += match script {
                            ScriptPos::Super => -SUPER_RISE * body_fs,
                            ScriptPos::Sub => SUB_DROP * body_fs,
                            ScriptPos::Normal => 0.0,
                        };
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

                // No cabe: intentar partir por guion (nunca en versalitas, super/sub ni
                // subtítulos escalados: sus medidas van por otra caché y son tramos cortos).
                let avail = seg.end - (curx + space_w);
                let is_last_word = cur.word + 1 == words.len();
                let mut hyphenated = false;
                if allow_hyphen && !is_last_word && !sc && script == ScriptPos::Normal && para_scale == 1.0 {
                    if let Some(lang) = hyph {
                        let offs = self.break_offsets(word, lang, cfg.left_min, cfg.right_min);
                        let mut best: Option<usize> = None;
                        // Offsets ascendentes ⇒ ancho del prefijo monótono creciente: en cuanto
                        // uno no cabe, ninguno mayor cabe → cortar (mismo `best`, mitad de medidas).
                        for &b in &offs {
                            if b <= cur.off {
                                continue;
                            }
                            if self.measure(&word[cur.off..b], style) + hyphen_w <= avail + 0.5 {
                                best = Some(b);
                            } else {
                                break;
                            }
                        }
                        if let Some(b) = best {
                            let wx = curx + space_w;
                            let piece = format!("{}-", &word[cur.off..b]);
                            let pw = self.measure(&piece, style);
                            let mut p = Placement::word(piece, wx, y);
                            p.soft_hyphen = true;
                            p.style = style;
                            p.space_before = token.space_before && cur.off == 0;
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
                    // La palabra no entra en ESTE segmento (es la 1ª, así que el renglón está
                    // vacío). #16: solo si tampoco entra en una LÍNEA COMPLETA (URL gigante) la
                    // partimos por carácter como último recurso; si cabe en una línea llena se
                    // deja para la línea siguiente ENTERA (no se orfanizan trozos por culpa de
                    // un segmento estrecho de hueco/inserto). Versalitas no se parten.
                    let fits_full_line = tw <= full_width + 0.5;
                    if is_last_seg && !sc && !fits_full_line {
                        let avail_full = seg.end - seg.start;
                        let rest = &word[cur.off..];
                        let mut last_fit: Option<usize> = None;
                        for (i, _) in rest.char_indices().skip(1) {
                            let cut = cur.off + i;
                            if self.measure(&word[cur.off..cut], style) <= avail_full + 0.5 {
                                last_fit = Some(cut);
                            } else {
                                break;
                            }
                        }
                        // Si ni 1 carácter cabe (columna minúscula), parte igual tras el 1º.
                        let bnd = last_fit.unwrap_or_else(|| {
                            cur.off + rest.char_indices().nth(1).map(|(i, _)| i).unwrap_or(rest.len())
                        });
                        if bnd > cur.off && bnd < word.len() {
                            let piece = word[cur.off..bnd].to_string();
                            let pw = self.measure(&piece, style);
                            let mut p = Placement::word(piece, seg.start, y);
                            p.style = style;
                            if para_scale != 1.0 {
                                p.scale = para_scale; // mide full-size (conservador), dibuja escalado
                            }
                            p.space_before = token.space_before && cur.off == 0;
                            out.push(p);
                            curx = seg.start + pw;
                            cur.off = bnd;
                            first_token = false;
                            seg_ends_hyphen = false;
                        } else {
                            // No se pudo partir: colócala entera (desborda) para garantizar avance.
                            let mut p = Placement::word(tok.to_string(), seg.start, y);
                            p.style = style;
                            if para_scale != 1.0 {
                                p.scale = para_scale;
                            }
                            p.space_before = token.space_before && cur.off == 0;
                            out.push(p);
                            curx = seg.start + tw;
                            cur.word += 1;
                            cur.off = 0;
                            first_token = false;
                            seg_ends_hyphen = false;
                        }
                    }
                    // Si cabe en una línea completa, no se coloca aquí: se termina el renglón y
                    // la palabra fluye entera a la línea siguiente.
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

        // Puntuación colgante / márgenes ópticos: ANTES de justificar (el cuelgue derecho
        // ajusta `natural_right` para que la justificación empuje la puntuación fuera).
        if cfg.hanging_punct {
            self.apply_hanging(&mut out, &mut seglines, cfg.justify);
        }
        if cfg.justify {
            Self::justify_seglines(&mut out, &seglines);
        }
        (out, band_ends_hyphen)
    }

    /// Aplica márgenes ópticos a los renglones de una banda. IZQUIERDA: si el primer token
    /// abre con puntuación, se desplaza solo ese token hacia afuera (su cuerpo queda en el
    /// margen, la puntuación cuelga). DERECHA (solo justificado): se descuenta el ancho de
    /// la puntuación de cierre de `natural_right` → al justificar, esa puntuación sobresale.
    /// No toca versalitas (`upper`).
    fn apply_hanging(&mut self, out: &mut [Placement], seglines: &mut [SegLine], justify: bool) {
        for sl in seglines.iter_mut() {
            if sl.count == 0 {
                continue;
            }
            // Cuelgue izquierdo.
            let first = &out[sl.start_idx];
            if !first.upper {
                if let Some(c) = first.text.chars().next() {
                    if hangs_left(c) {
                        let lw = self.measure(&c.to_string(), first.style);
                        out[sl.start_idx].x -= lw;
                    }
                }
            }
            // Cuelgue derecho (necesita justificación para alinear el borde).
            if justify && !sl.ends_paragraph {
                let last = &out[sl.start_idx + sl.count - 1];
                if !last.upper {
                    let trail: String = last
                        .text
                        .chars()
                        .rev()
                        .take_while(|&c| hangs_right(c))
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect();
                    if !trail.is_empty() {
                        let rw = self.measure(&trail, last.style);
                        sl.natural_right = (sl.natural_right - rw).max(0.0);
                    }
                }
            }
        }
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
        keep_group: &[Option<usize>],
        heads: &[u8],
    ) -> (usize, Option<(Cur, usize, Vec<LineInfo>, Cur, usize)>) {
        // Si el lookahead llega a componer la hoja siguiente, lo devolvemos CON el cursor
        // desde el que se compuso para que el bucle principal lo reutilice como composición
        // real de esa hoja (evita el ~2×). Orden de reglas: guion y huérfana primero (son
        // baratas y mueven el cursor); la viuda al final, con el lookahead compuesto desde
        // el cursor YA ajustado — así el reuse no se invalida en las hojas con empuje.
        let mut lookahead: Option<(Cur, usize, Vec<LineInfo>, Cur, usize)> = None;
        let mut keep = lines.len();
        if keep <= 1 {
            return (keep, lookahead);
        }

        // 1) Nunca terminar una hoja en guion (UN empuje; si la línea expuesta también
        // acaba en guion se tolera, igual que siempre — sin cascada).
        if keep > 1 && lines[keep - 1].ends_hyphen {
            keep -= 1;
            prof::PUSH_HYPH1.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        let keep_post_hyphen = keep;

        // Racha de guiones al pie de las primeras `k` líneas (consec de la hoja siguiente).
        let streak = |k: usize| lines[..k].iter().rev().take_while(|l| l.ends_hyphen).count();

        // 2) Huérfana / 3) viuda sobre el corte REAL (post-guion).
        let last = &lines[keep - 1];
        let para_spans = !last.is_para_last; // el párrafo continúa más allá del corte
        if para_spans && cfg.widow_orphan_min >= 2 {
            let bpara = last.para_index;
            let mut a = 0usize; // líneas de bpara al final de ESTA hoja
            for l in lines[..keep].iter().rev() {
                if l.para_index == bpara {
                    a += 1;
                } else {
                    break;
                }
            }
            if a == 1 {
                // Huérfana: 1ª línea del párrafo sola al pie => empújala.
                keep -= 1;
                prof::PUSH_ORPHAN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            } else {
                // Lookahead: ¿cuántas líneas de bpara abren la hoja siguiente? Se compone
                // desde el cursor que la hoja siguiente usará de verdad.
                let (next_cur, next_consec) = if keep < lines.len() {
                    (lines[keep].start, streak(keep))
                } else {
                    (end_cur, end_consec)
                };
                let (next_lines, next_end_cur, next_end_consec) = self.fill_page(
                    page, next_holes, paras, next_cur, cfg, hyph, body_top, body_bottom, next_consec, None, next_split, next_recto, scene, body_top, false, heads,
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
                    // Viuda: la hoja siguiente abriría con la última línea sola => baja una
                    // (el lookahead queda obsoleto: el filtro de reuse lo descarta por cursor).
                    keep -= 1;
                    prof::PUSH_WIDOW.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                lookahead = Some((next_cur, next_consec, next_lines, next_end_cur, next_end_consec));
            }
        }

        // Re-aplica la regla del guion SOLO si la viuda/huérfana movió el corte y expuso
        // otra línea con guion (mismo alcance que el orden original: un empuje por regla).
        if keep < keep_post_hyphen && keep > 1 && lines[keep - 1].ends_hyphen {
            keep -= 1;
            prof::PUSH_HYPH2.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }

        // Keep-together: si el corte parte un grupo keep (el último renglón conservado está
        // en un grupo que CONTINÚA en la hoja siguiente), baja el grupo entero a la próxima
        // hoja — salvo que arranque al tope de esta hoja (más alto que una hoja: no hay forma
        // de mantenerlo junto, se permite partir). `keep_group` indexa por párrafo.
        let group_of_para = |p: usize| -> Option<usize> { keep_group.get(p).copied().flatten() };
        let group_of_line = |li: usize| -> Option<usize> { group_of_para(lines[li].para_index) };
        // Párrafo con el que ARRANCA la hoja siguiente: el primer renglón empujado si el
        // corte fue por viuda/guion; si se conserva todo lo que cupo, el cursor de fin.
        let next_para = if keep < lines.len() {
            Some(lines[keep].para_index)
        } else if end_cur.para < paras.len() {
            Some(end_cur.para)
        } else {
            None
        };
        if !keep_group.is_empty() && keep >= 1 {
            if let (Some(g), Some(np)) = (group_of_line(keep - 1), next_para) {
                if group_of_para(np) == Some(g) {
                    // Primer renglón de este grupo en ESTA hoja.
                    let mut s = keep - 1;
                    while s > 0 && group_of_line(s - 1) == Some(g) {
                        s -= 1;
                    }
                    if s > 0 {
                        keep = s;
                    }
                }
            }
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
        let body_fs = self.scratch.metrics().font_size;
        // Clonamos para no chocar con el &mut self del draw. El ancho (`w`) solo se mide
        // si el placement lo necesita (resaltado / underline / strike).
        let mut items: Vec<(String, f32, f32, bool, f32, RunStyle, f32)> = Vec::with_capacity(placements.len());
        for p in placements {
            let scaled = (p.scale - 1.0).abs() > 0.001;
            let needs_w = p.style.highlight.is_some() || (!p.upper && !scaled && (p.style.underline || p.style.strike));
            let w = if !needs_w {
                0.0
            } else if scaled || p.upper {
                self.measure_run_at(&p.text, body_fs * p.scale, p.style)
            } else {
                self.measure(&p.text, p.style)
            };
            items.push((p.text.clone(), p.x, p.y, p.upper, p.scale, p.style, w));
        }
        let thick = (body_fs / 14.0).max(1.0);
        // Resaltado: puente entre palabras contiguas con el MISMO color en la misma línea
        // (cubre el espacio entre ellas, como un marcador real).
        let mut hl_prev: Option<(f32, f32, [u8; 3])> = None; // (fin x, y, color)
        for (t, x, y, upper, scale, style, w) in items {
            if let Some(hl) = style.highlight {
                let x0 = match hl_prev {
                    Some((px, py, pc)) if pc == hl && (py - y).abs() < 0.5 && px < x => px,
                    _ => x - 1.0,
                };
                buf.fill_rect(x0, y, (x + w + 1.0) - x0, body_fs * 1.3, hl[0], hl[1], hl[2]);
                hl_prev = Some((x + w + 1.0, y, hl));
            } else {
                hl_prev = None;
            }
            let col = style.color.map(|c| (c[0], c[1], c[2])).unwrap_or(rgb);
            let ink = Color::rgb(col.0, col.1, col.2);
            if upper {
                // Versalitas (folios/apertura): regular, sin underline/strike.
                let text = t.to_uppercase();
                let size = body_fs * scale;
                // Alinear baseline con el cuerpo: bajar por la diferencia de ascendente.
                let y_adj = y + 0.8 * (body_fs - size);
                self.draw_styled(buf, &text, x, y_adj, size, false, col);
            } else if (scale - 1.0).abs() > 0.001 {
                // Super/subíndices y subtítulos escalados: face REAL del run (negrita…).
                let size = body_fs * scale;
                let y_adj = y + 0.8 * (body_fs - size);
                self.draw_run_at(buf, &t, x, y_adj, size, style, col);
            } else {
                self.draw_word(buf, &t, x, y, ink, style);
                // underline/strike: líneas dibujadas por el motor (no son fuente).
                if style.underline || style.strike {
                    if style.underline {
                        buf.fill_rect(x, y + body_fs, w, thick, col.0, col.1, col.2);
                    }
                    if style.strike {
                        buf.fill_rect(x, y + body_fs * 0.62, w, thick, col.0, col.1, col.2);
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
    /// Recorte activo (en px de hoja). Si `Some`, todo escritor de píxeles ignora
    /// lo que cae fuera. Se usa para clampear inserts al área imprimible.
    pub clip: Option<Rectf>,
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
        Canvas { w, h, px, clip: None }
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
        if !self.in_clip(x, y) {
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
    /// ¿El píxel (x,y) está dentro del recorte activo? Sin recorte → siempre true.
    fn in_clip(&self, x: i32, y: i32) -> bool {
        match self.clip {
            None => true,
            Some(c) => {
                let (xf, yf) = (x as f32, y as f32);
                xf >= c.x && yf >= c.y && xf < c.x + c.w && yf < c.y + c.h
            }
        }
    }

    fn put(&mut self, x: i32, y: i32, r: u8, g: u8, b: u8) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        if !self.in_clip(x, y) {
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

/// Contadores de perfilado del motor (atómicos, costo ~despreciable). `report()` los
/// vuelca y `reset()` los limpia. Los usa `examples/bench_paginate` para atribuir el
/// tiempo de `paginate` a sus fases sin herramientas externas.
pub mod prof {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    pub static MEASURE_CALLS: AtomicU64 = AtomicU64::new(0);
    pub static MEASURE_MISSES: AtomicU64 = AtomicU64::new(0);
    pub static MEASURE_MISS_NS: AtomicU64 = AtomicU64::new(0);
    pub static HYPH_CALLS: AtomicU64 = AtomicU64::new(0);
    pub static HYPH_MISSES: AtomicU64 = AtomicU64::new(0);
    pub static FILL_NS: AtomicU64 = AtomicU64::new(0);
    pub static FILL_CALLS: AtomicU64 = AtomicU64::new(0);
    pub static KEEP_NS: AtomicU64 = AtomicU64::new(0);
    pub static REUSE_HITS: AtomicU64 = AtomicU64::new(0);
    pub static REUSE_MISSES: AtomicU64 = AtomicU64::new(0);
    pub static TOK_NS: AtomicU64 = AtomicU64::new(0);
    pub static PUSH_HYPH1: AtomicU64 = AtomicU64::new(0);
    pub static PUSH_ORPHAN: AtomicU64 = AtomicU64::new(0);
    pub static PUSH_WIDOW: AtomicU64 = AtomicU64::new(0);
    pub static PUSH_HYPH2: AtomicU64 = AtomicU64::new(0);
    pub static FLOW_NS: AtomicU64 = AtomicU64::new(0);

    pub fn reset() {
        for c in [&MEASURE_CALLS, &MEASURE_MISSES, &MEASURE_MISS_NS, &HYPH_CALLS, &HYPH_MISSES, &FILL_NS, &FILL_CALLS, &KEEP_NS, &REUSE_HITS, &REUSE_MISSES, &TOK_NS, &FLOW_NS, &PUSH_HYPH1, &PUSH_ORPHAN, &PUSH_WIDOW, &PUSH_HYPH2] {
            c.store(0, Relaxed);
        }
    }

    pub fn report() -> String {
        let ms = |c: &AtomicU64| c.load(Relaxed) as f64 / 1e6;
        format!(
            "flow {:.1}ms | tok {:.1}ms | fill {:.1}ms ({} hojas compuestas) | keep-lookahead {:.1}ms (reuse {}/{}) | measure {} calls, {} miss ({:.1}ms en shaping) | hyph {} calls, {} miss | push h1 {} orf {} viu {} h2 {}",
            ms(&FLOW_NS), ms(&TOK_NS), ms(&FILL_NS), FILL_CALLS.load(Relaxed),
            ms(&KEEP_NS), REUSE_HITS.load(Relaxed), REUSE_MISSES.load(Relaxed),
            MEASURE_CALLS.load(Relaxed), MEASURE_MISSES.load(Relaxed), ms(&MEASURE_MISS_NS),
            HYPH_CALLS.load(Relaxed), HYPH_MISSES.load(Relaxed),
            PUSH_HYPH1.load(Relaxed), PUSH_ORPHAN.load(Relaxed), PUSH_WIDOW.load(Relaxed), PUSH_HYPH2.load(Relaxed),
        )
    }
}
