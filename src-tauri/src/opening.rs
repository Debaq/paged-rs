//! Apertura de capítulo: letra capital + rótulo componible + sink. Config + helpers.
//!
//! Invariante: la capital es un HUECO DE EXCLUSIÓN rectangular más (lo come
//! `line_segments`); el rótulo es decoración (como folios/caption) que baja el inicio
//! del cuerpo en la primera página. El motor no gana ramas: solo recibe un body_top
//! distinto en la 1ª hoja y un rect de hueco extra.

use crate::hyphen::DocLang;
use serde::Deserialize;

/// Elemento del rótulo (pila componible, como los campos de folio).
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElemKind {
    Roman,
    Arabic,
    /// Número en palabras (español): "uno", "dos"… (capitalizado).
    Words,
    /// Etiqueta fija + número, p.ej. "Capítulo 3".
    Labeled,
    /// Nombre/título textual del capítulo.
    Name,
    /// Filete o carácter separador.
    Rule,
    /// Línea inline combinada "‹número formateado› — ‹título›" en UNA línea. `text`
    /// codifica `"<fmt>|<label>"` (fmt = roman/arabic/spanish-words/titled/plain;
    /// label = etiqueta para 'titled', p.ej. "Capítulo"). Lo usa el rótulo del libro
    /// entero (placeholder) para no perder número/label al exportar PDF.
    Inline,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElemStyle {
    Normal,
    SmallCaps,
    Italic,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, Deserialize)]
pub struct LabelElement {
    pub kind: ElemKind,
    /// Etiqueta para `Labeled` ("Capítulo"), o carácter/cadena para `Rule`.
    #[serde(default)]
    pub text: String,
    pub font_size: f32,
    pub style: ElemStyle,
    pub align: Align,
    pub space_before: f32,
    pub space_after: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapAlign {
    /// El pie de la capital se sienta en la base de la línea N.
    Drop,
    /// El tope de la capital coincide con el tope del bloque de texto.
    Hanging,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScapsScope {
    None,
    Word,
    Line,
}

#[derive(Clone, Copy, Debug, Deserialize)]
pub struct CapitalConfig {
    pub enabled: bool,
    /// Alto del hueco en LÍNEAS (default 3) -> alto = lines × line_height.
    pub lines: usize,
    pub align: CapAlign,
    /// Gutter (swap) entre la letra y el texto.
    pub gutter: f32,
    /// Tamaño del glifo de la capital (puede diferir del cuerpo).
    pub font_size: f32,
    /// Primera palabra/línea tras la capital en versalitas.
    pub small_caps: ScapsScope,
}

#[derive(Clone, Debug, Deserialize)]
pub struct OpeningConfig {
    pub enabled: bool,
    /// Hundimiento del rótulo, en px desde el tope del cuerpo (debajo del header).
    pub sink: f32,
    /// Espacio entre el rótulo y el comienzo del cuerpo.
    pub label_gap: f32,
    /// Mostrar el folio (nº de página) en la página de apertura.
    pub show_folio: bool,
    pub elements: Vec<LabelElement>,
    pub capital: CapitalConfig,
}

/// Factor de versalitas (fake): versalita = mayúsculas a ~0.78 del cuerpo.
pub const SCAPS_SCALE: f32 = 0.78;

/// Alto de línea usado por un elemento del rótulo de tamaño `font_size`.
pub fn elem_line_height(font_size: f32) -> f32 {
    font_size * 1.28
}

/// Alto total del rótulo (suma de líneas + espacios). No mide texto: solo geometría.
pub fn rotulo_height(cfg: &OpeningConfig) -> f32 {
    if !cfg.enabled {
        return 0.0;
    }
    cfg.elements
        .iter()
        .map(|e| e.space_before + elem_line_height(e.font_size) + e.space_after)
        .sum()
}

/// Número romano en mayúsculas.
pub fn roman(n: usize) -> String {
    if n == 0 {
        return "N".to_string();
    }
    let table = [
        (1000, "M"), (900, "CM"), (500, "D"), (400, "CD"), (100, "C"), (90, "XC"),
        (50, "L"), (40, "XL"), (10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I"),
    ];
    let mut n = n;
    let mut s = String::new();
    for (v, sym) in table {
        while n >= v {
            s.push_str(sym);
            n -= v;
        }
    }
    s
}

/// Número en palabras (español), 0..999, capitalizado: "Uno", "Treinta y uno", "Cien".
pub fn spanish_words(n: usize) -> String {
    const U: [&str; 30] = [
        "cero", "uno", "dos", "tres", "cuatro", "cinco", "seis", "siete", "ocho", "nueve",
        "diez", "once", "doce", "trece", "catorce", "quince", "dieciséis", "diecisiete",
        "dieciocho", "diecinueve", "veinte", "veintiuno", "veintidós", "veintitrés",
        "veinticuatro", "veinticinco", "veintiséis", "veintisiete", "veintiocho", "veintinueve",
    ];
    const T: [&str; 10] = ["", "", "", "treinta", "cuarenta", "cincuenta", "sesenta", "setenta", "ochenta", "noventa"];
    const C: [&str; 10] = ["", "ciento", "doscientos", "trescientos", "cuatrocientos", "quinientos", "seiscientos", "setecientos", "ochocientos", "novecientos"];
    let w = if n < 30 {
        U[n].to_string()
    } else if n < 100 {
        let (t, u) = (n / 10, n % 10);
        if u == 0 { T[t].to_string() } else { format!("{} y {}", T[t], U[u]) }
    } else if n == 100 {
        "cien".to_string()
    } else if n < 1000 {
        let (c, rest) = (n / 100, n % 100);
        if rest == 0 { C[c].to_string() } else { format!("{} {}", C[c], spanish_words(rest)) }
    } else {
        return n.to_string();
    };
    let mut ch = w.chars();
    match ch.next() {
        Some(f) => f.to_uppercase().collect::<String>() + ch.as_str(),
        None => w,
    }
}

/// Número en palabras (inglés), 0..999, capitalizado: "One", "Thirty-one", "One Hundred".
pub fn english_words(n: usize) -> String {
    const U: [&str; 20] = [
        "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine",
        "ten", "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen",
        "seventeen", "eighteen", "nineteen",
    ];
    const T: [&str; 10] = ["", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];
    let w = if n < 20 {
        U[n].to_string()
    } else if n < 100 {
        let (t, u) = (n / 10, n % 10);
        if u == 0 { T[t].to_string() } else { format!("{}-{}", T[t], U[u]) }
    } else if n < 1000 {
        let (c, rest) = (n / 100, n % 100);
        let head = format!("{} hundred", U[c]);
        if rest == 0 { head } else { format!("{} {}", head, english_words(rest)) }
    } else {
        return n.to_string();
    };
    // Capitaliza cada palabra (title case ligero: tras espacio o guion).
    let mut cap_next = true;
    w.chars()
        .map(|c| {
            if cap_next && c.is_alphabetic() {
                cap_next = false;
                c.to_ascii_uppercase()
            } else {
                cap_next = c == ' ' || c == '-';
                c
            }
        })
        .collect()
}

/// Número en palabras según idioma. es/en con tablas propias; el resto cae a árabe.
pub fn words(lang: DocLang, n: usize) -> String {
    match lang {
        DocLang::Es => spanish_words(n),
        DocLang::En => english_words(n),
        _ => n.to_string(),
    }
}

/// Texto a mostrar de un elemento, dado el nº de capítulo (1-based), el título y el idioma.
///
/// `unnumbered` = el capítulo es MATTER (prólogo/epílogo/otros libros): el rótulo muestra
/// solo el TÍTULO (su nombre) sin número ni etiqueta "Capítulo". Los kinds puramente
/// numéricos se vacían para no duplicar el nombre con el elemento `Name`/`Inline`.
pub fn element_text(
    e: &LabelElement,
    chapter_number: usize,
    title: &str,
    lang: DocLang,
    unnumbered: bool,
) -> String {
    if unnumbered {
        return match e.kind {
            // El nombre del matter va en el/los elemento(s) de título; el número se suprime.
            ElemKind::Name | ElemKind::Inline => title.trim().to_string(),
            ElemKind::Rule => e.text.clone(),
            // Roman/Arabic/Words/Labeled: líneas de número → vacías (sin "Capítulo N").
            _ => String::new(),
        };
    }
    match e.kind {
        ElemKind::Roman => roman(chapter_number),
        ElemKind::Arabic => chapter_number.to_string(),
        ElemKind::Words => words(lang, chapter_number),
        ElemKind::Labeled => format!("{} {}", e.text.trim(), chapter_number).trim().to_string(),
        ElemKind::Name => title.to_string(),
        ElemKind::Rule => e.text.clone(),
        ElemKind::Inline => {
            let (fmt, label) = e.text.split_once('|').unwrap_or(("titled", ""));
            let t = title.trim();
            if fmt == "plain" {
                // Sin número: solo el título.
                return t.to_string();
            }
            let num = match fmt {
                "roman" => roman(chapter_number),
                "arabic" => chapter_number.to_string(),
                "spanish-words" => words(lang, chapter_number),
                // "titled" y cualquier otro → "‹label› ‹número›" (label vacío = solo nº).
                _ => format!("{} {}", label.trim(), chapter_number).trim().to_string(),
            };
            if t.is_empty() {
                num
            } else {
                format!("{num} — {t}")
            }
        }
    }
}
