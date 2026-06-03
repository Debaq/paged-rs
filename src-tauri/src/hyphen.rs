//! Guionado por patrones de Liang (crate `hypher`, el de Typst). Sin estado.
//! Solo embebemos inglés y español (features `english`/`spanish`).

use hypher::{hyphenate_bounded, Lang};

/// Idioma de guionado (por capítulo).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocLang {
    Es,
    En,
}

impl DocLang {
    /// Mapea un código de idioma del frontend.
    pub fn from_code(s: &str) -> DocLang {
        match s.trim().to_ascii_lowercase().as_str() {
            "en" | "en-us" | "english" | "ingles" | "inglés" => DocLang::En,
            _ => DocLang::Es,
        }
    }
    fn lang(self) -> Lang {
        match self {
            DocLang::Es => Lang::Spanish,
            DocLang::En => Lang::English,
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
