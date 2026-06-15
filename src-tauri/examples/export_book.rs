//! Exporta un libro a EPUB y DOCX (formatos reflowables) desde el modelo de entrada.
//! Correr: `cargo run -p paged-rs --example export_book` → /tmp/libro.epub, /tmp/libro.docx

use paged_rs::engine::{FontCatalog, RunStyle, StyledRun, Typesetter};
use paged_rs::export::{export_docx_book, export_epub_book, export_odt_book, BookMeta, Cover, DocStyle};
use paged_rs::special::SpecialPage;
use paged_rs::folio::Chapter;
use paged_rs::layout::{Margins, PageConfig};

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
        subject: "Narrativa".into(),
        keywords: vec!["novela".into(), "ejemplo".into()],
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
        Chapter { title: "Capítulo 1".into(), text, lang: "es".into(), runs, section_title: "Primer arco".into(), group_label: "Primer arco".into(), show_in_toc: true, allow_capital: true, opening_number: None, opening_unnumbered: false },
        Chapter { title: "Capítulo 2".into(), text: body.into(), lang: "es".into(), runs: vec![], section_title: "Primer arco".into(), group_label: "Primer arco".into(), show_in_toc: true, allow_capital: true, opening_number: None, opening_unnumbered: false },
        Chapter { title: "Capítulo 3".into(), text: body.into(), lang: "es".into(), runs: vec![], section_title: "Segundo arco".into(), group_label: "Segundo arco".into(), show_in_toc: true, allow_capital: true, opening_number: None, opening_unnumbered: false },
    ];

    // Misma hoja que renderiza el PDF (6×9" @96 = 576×864 px) con márgenes de encuadernado,
    // la fuente real (nombre del Typesetter) y las 4 faces EMBEBIDAS para que Word la muestre.
    let cat = FontCatalog::repo_default();
    let ts = Typesetter::with_catalog(18.0, 26.0, cat.clone());
    let page = PageConfig {
        width: 576.0,
        height: 864.0,
        margin: 72.0,
        font_size: 18.0,
        line_height: 26.0,
        margins: Margins { top: Some(72.0), bottom: Some(80.0), inner: Some(96.0), outer: Some(72.0) },
    };
    // Flujo del cuerpo: justificado, sangría 1ª línea 21.6px (~1.2em) y sin separación extra
    // (en la app estos salen de RenderOpts: justify/paragraph_indent/para_spacing_em).
    let style = DocStyle::from_page(&page, ts.family()).with_embed(cat).with_flow(true, 21.6, 0.0);

    // Front matter: página de título + página de créditos (se ubican por `before_chapter`).
    let specials: Vec<SpecialPage> = serde_json::from_str(
        r#"[
            {"kind":"title","before_chapter":0,"block":"center","folio":"none","elements":[
                {"kind":"rule","text":"El Hueco","font_size":52,"style":"normal","align":"center","space_before":0,"space_after":24},
                {"kind":"rule","text":"N. Maquetador","font_size":24,"style":"small_caps","align":"center","space_before":12,"space_after":0}
            ]},
            {"kind":"legal","before_chapter":0,"block":"bottom","folio":"none","elements":[
                {"kind":"rule","text":"© 2026 N. Maquetador","font_size":14,"style":"normal","align":"center","space_before":0,"space_after":6},
                {"kind":"rule","text":"Todos los derechos reservados.","font_size":12,"style":"italic","align":"center","space_before":0,"space_after":0}
            ]}
        ]"#,
    )
    .expect("specials JSON");

    // Rótulo de apertura: número de capítulo en palabras, versalitas, antes del título.
    let opening: paged_rs::opening::OpeningConfig = serde_json::from_str(
        r#"{"enabled":true,"sink":0,"label_gap":0,"show_folio":false,
            "elements":[{"kind":"words","text":"","font_size":26,"style":"small_caps","align":"center","space_before":0,"space_after":12}],
            "capital":{"enabled":false,"lines":3,"align":"drop","gutter":0,"font_size":48,"small_caps":"none"}}"#,
    )
    .expect("opening JSON");
    let op = Some(&opening);

    let docx = export_docx_book(&meta, &chapters, &specials, op, &style).unwrap();
    std::fs::write("/tmp/libro.docx", &docx).unwrap();
    println!("libro.docx: {} bytes (hoja {}×{}px, fuente '{}')", docx.len(), page.width, page.height, ts.family());

    // ODT: mismo DocStyle; embebido en PLANO (sin ofuscación), formato OASIS abierto.
    let odt = export_odt_book(&meta, &chapters, &specials, op, &style).unwrap();
    std::fs::write("/tmp/libro.odt", &odt).unwrap();
    println!("libro.odt: {} bytes", odt.len());

    // EPUB con el MISMO DocStyle: fuente embebida (@font-face), flujo y guionado + front matter.
    let epub = export_epub_book(&meta, &chapters, &specials, op, &style).unwrap();
    std::fs::write("/tmp/libro.epub", &epub).unwrap();
    println!("libro.epub: {} bytes", epub.len());
}
