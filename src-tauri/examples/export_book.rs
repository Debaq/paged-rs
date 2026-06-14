//! Exporta un libro a EPUB y DOCX (formatos reflowables) desde el modelo de entrada.
//! Correr: `cargo run -p paged-rs --example export_book` → /tmp/libro.epub, /tmp/libro.docx

use paged_rs::engine::{RunStyle, StyledRun};
use paged_rs::export::{export_docx, export_epub, BookMeta, Cover};
use paged_rs::folio::Chapter;

fn main() {
    // Portada opcional: una imagen del repo (PNG). Si falta, sigue sin portada.
    let cover_path = format!("{}/../e785d71c-6a99-4dad-8819-03be096f8ab7.png", env!("CARGO_MANIFEST_DIR"));
    let cover = std::fs::read(&cover_path).ok().map(|bytes| Cover { bytes, mime: "image/png".into() });

    let meta = BookMeta {
        title: "El Hueco".into(),
        author: "N. Maquetador".into(),
        language: "es".into(),
        identifier: String::new(), // se deriva del título
        cover,
    };

    // Capítulo 1: texto con estilos en línea (runs) → bold/italic se preservan.
    let runs = vec![
        StyledRun { text: "Había una vez un párrafo con una palabra ".into(), style: RunStyle::default() },
        StyledRun { text: "en negrita".into(), style: RunStyle { bold: true, ..Default::default() } },
        StyledRun { text: " y otra ".into(), style: RunStyle::default() },
        StyledRun { text: "en cursiva".into(), style: RunStyle { italic: true, ..Default::default() } },
        StyledRun { text: ".\n\nSegundo párrafo.\n\n***\n\nTercera escena tras el corte.".into(), style: RunStyle::default() },
    ];
    let text: String = runs.iter().map(|r| r.text.as_str()).collect();

    let body = "Lorem ipsum dolor sit amet.\n\nOtro párrafo del cuerpo del capítulo para dar volumen.";
    let chapters = vec![
        Chapter { title: "Capítulo 1".into(), text, lang: "es".into(), runs, section_title: "Primer arco".into(), group_label: "Primer arco".into(), show_in_toc: true, allow_capital: true },
        Chapter { title: "Capítulo 2".into(), text: body.into(), lang: "es".into(), runs: vec![], section_title: "Primer arco".into(), group_label: "Primer arco".into(), show_in_toc: true, allow_capital: true },
        Chapter { title: "Capítulo 3".into(), text: body.into(), lang: "es".into(), runs: vec![], section_title: "Segundo arco".into(), group_label: "Segundo arco".into(), show_in_toc: true, allow_capital: true },
    ];

    let epub = export_epub(&meta, &chapters).unwrap();
    std::fs::write("/tmp/libro.epub", &epub).unwrap();
    println!("libro.epub: {} bytes", epub.len());

    let docx = export_docx(&meta, &chapters).unwrap();
    std::fs::write("/tmp/libro.docx", &docx).unwrap();
    println!("libro.docx: {} bytes", docx.len());
}
