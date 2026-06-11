//! #15 Fallback de fuentes: glifos que el catálogo (Amazon Endure) no cubre (CJK/emoji) se
//! miden y dibujan con una fuente de RESPALDO en su propio font-system aislado, sin tocar la
//! primaria. La app comparte el MISMO archivo → PNG y PDF alineados.
//!
//! Necesita una fuente CJK del sistema; si no está, el test se salta (no falla).

use paged_rs::engine::{RunStyle, Typesetter};
use std::path::{Path, PathBuf};

fn cjk_font() -> Option<PathBuf> {
    for p in [
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Light.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    ] {
        if Path::new(p).exists() {
            return Some(PathBuf::from(p));
        }
    }
    None
}

#[test]
fn fallback_splits_uncovered_runs_and_aligns_path() {
    let mut ts = Typesetter::new(18.0, 26.0);
    let st = RunStyle::default();

    // Sin respaldo: el catálogo no cubre CJK, pero NO se parte (un solo tramo primario).
    ts.set_fallback(None);
    let runs = ts.pdf_coverage_runs("a日b", st);
    assert_eq!(runs.len(), 1, "sin respaldo no se parte (tofu): {runs:?}");
    assert!(!runs[0].2, "el único tramo es primario");

    let Some(font) = cjk_font() else {
        eprintln!("(saltado: sin fuente CJK del sistema)");
        return;
    };

    // Con respaldo: "a日b" → [a primario] [日 fallback] [b primario], con dx crecientes.
    ts.set_fallback(Some(&font));
    assert_eq!(ts.fallback_path(), Some(font.as_path()));
    let runs = ts.pdf_coverage_runs("a日b", st);
    assert_eq!(runs.len(), 3, "se parte en 3 tramos por cobertura: {runs:?}");
    assert_eq!(runs[0], ("a".to_string(), 0.0, false));
    assert!(runs[1].2, "el ideograma usa el respaldo");
    assert_eq!(runs[1].0, "日");
    assert!(runs[1].1 > 0.0, "el 2º tramo arranca tras la 'a'");
    assert!(!runs[2].2 && runs[2].1 > runs[1].1, "la 'b' vuelve a primaria, más a la derecha");

    // El glifo de respaldo SÍ tiene avance (>0); la primaria daría ~tofu/0.
    let w_cjk = ts.measure_run("日", st);
    assert!(w_cjk > 1.0, "el ideograma mide >0 con respaldo (fue {w_cjk})");

    // Quitar el respaldo vuelve al comportamiento previo (un solo tramo).
    ts.set_fallback(None);
    assert_eq!(ts.pdf_coverage_runs("a日b", st).len(), 1);
    assert_eq!(ts.fallback_path(), None);
}

#[test]
fn covered_text_is_never_split_even_with_fallback() {
    // Con respaldo activo, el texto totalmente cubierto NO se parte ni cambia de fuente.
    let Some(font) = cjk_font() else { return };
    let mut ts = Typesetter::new(18.0, 26.0);
    ts.set_fallback(Some(&font));
    let runs = ts.pdf_coverage_runs("Hola mundo", RunStyle::default());
    assert_eq!(runs.len(), 1, "texto cubierto = 1 tramo primario: {runs:?}");
    assert!(!runs[0].2);
}
