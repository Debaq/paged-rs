//! Guionado por patrones de Liang (crate `hypher`, el de Typst). Sin estado.
//! Embebemos es/en/fr/de/it/pt (features homónimas). Aquí vive también el
//! idioma del documento y su estilo de comillas (lo consume `smartify`).

use hypher::{hyphenate_bounded, Lang};

/// Idioma de un capítulo: rige guionado, comillas tipográficas y números en palabras.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DocLang {
    Es,
    En,
    Fr,
    De,
    It,
    Pt,
}

/// Estilo de comillas de un idioma: par doble + par simple (apertura/cierre).
/// `smartify` elige apertura/cierre por contexto y emite estos glifos.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuoteStyle {
    pub open_double: char,
    pub close_double: char,
    pub open_single: char,
    pub close_single: char,
}

impl DocLang {
    /// Mapea un código de idioma del frontend (tolerante: ISO, nombre nativo/es).
    pub fn from_code(s: &str) -> DocLang {
        match s.trim().to_ascii_lowercase().as_str() {
            "en" | "en-us" | "en-gb" | "english" | "ingles" | "inglés" => DocLang::En,
            "fr" | "fr-fr" | "french" | "francais" | "français" | "frances" | "francés" => DocLang::Fr,
            "de" | "de-de" | "german" | "deutsch" | "aleman" | "alemán" => DocLang::De,
            "it" | "it-it" | "italian" | "italiano" => DocLang::It,
            "pt" | "pt-pt" | "pt-br" | "portuguese" | "portugues" | "portugués" => DocLang::Pt,
            _ => DocLang::Es,
        }
    }
    fn lang(self) -> Lang {
        match self {
            DocLang::Es => Lang::Spanish,
            DocLang::En => Lang::English,
            DocLang::Fr => Lang::French,
            DocLang::De => Lang::German,
            DocLang::It => Lang::Italian,
            DocLang::Pt => Lang::Portuguese,
        }
    }

    /// Estilo de comillas del idioma. es/en usan las inglesas curvas “ ” ‘ ’;
    /// fr/it/pt usan guillemets « »; de usa „ “ bajas-altas.
    pub fn quotes(self) -> QuoteStyle {
        match self {
            DocLang::Es | DocLang::En => QuoteStyle {
                open_double: '\u{201C}', close_double: '\u{201D}', // “ ”
                open_single: '\u{2018}', close_single: '\u{2019}', // ‘ ’
            },
            DocLang::Fr | DocLang::It | DocLang::Pt => QuoteStyle {
                open_double: '\u{00AB}', close_double: '\u{00BB}', // « »
                open_single: '\u{2039}', close_single: '\u{203A}', // ‹ ›
            },
            DocLang::De => QuoteStyle {
                open_double: '\u{201E}', close_double: '\u{201C}', // „ “
                open_single: '\u{201A}', close_single: '\u{2018}', // ‚ ‘
            },
        }
    }
}

/// Offsets de byte (en `word`) donde puede insertarse un guion, respetando el mínimo
/// de caracteres a izquierda (`left_min`) y derecha (`right_min`). `hypher` ya aplica
/// esos mínimos; devolvemos los límites de sílaba como posiciones de corte.
pub fn break_offsets(word: &str, lang: DocLang, left_min: usize, right_min: usize) -> Vec<usize> {
    let syllables: Vec<&str> =
        hyphenate_bounded(word, lang.lang(), left_min.max(1), right_min.max(1)).collect();
    if syllables.len() < 2 {
        return Vec::new();
    }
    let mut offs = Vec::with_capacity(syllables.len() - 1);
    let mut acc = 0usize;
    for s in &syllables[..syllables.len() - 1] {
        acc += s.len();
        offs.push(acc);
    }
    offs
}
