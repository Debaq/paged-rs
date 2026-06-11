//! El JSON del consumidor puede traer `print` (papel + marcas) parcial: `#[serde(default)]`
//! a nivel struct rellena lo ausente con el Default (papel blanco, marcas off).

use paged_rs::render::PrintConfig;

#[test]
fn print_defaults_when_absent() {
    let p: PrintConfig = serde_json::from_str("{}").unwrap();
    assert_eq!(p.paper_color, [255, 255, 255], "papel blanco por default");
    assert!(!p.marks.enabled, "marcas apagadas por default");
}

#[test]
fn print_partial_paper_only() {
    let p: PrintConfig = serde_json::from_str(r#"{ "paper_color": [250, 244, 229] }"#).unwrap();
    assert_eq!(p.paper_color, [250, 244, 229], "crema");
    assert!(!p.marks.enabled, "sin marcas si no se piden");
}

#[test]
fn print_partial_marks() {
    // Solo enabled + bleed; el resto cae a los defaults de PrintMarks.
    let p: PrintConfig = serde_json::from_str(r#"{ "marks": { "enabled": true, "bleed": 12.0, "slug": "v1" } }"#).unwrap();
    assert!(p.marks.enabled);
    assert_eq!(p.marks.bleed, 12.0);
    assert_eq!(p.marks.crop_len, 18.0, "crop_len cae al default");
    assert!(p.marks.registration, "registration default true");
    assert_eq!(p.marks.slug, "v1");
    assert_eq!(p.paper_color, [255, 255, 255], "papel blanco si no se da");
}
