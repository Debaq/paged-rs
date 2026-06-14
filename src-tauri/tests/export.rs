//! Exportación reflowable (EPUB/DOCX): el archivo es un ZIP válido con las partes
//! esperadas, preserva estilos en línea, detecta cortes de escena y agrupa el ToC.

use std::io::{Cursor, Read};

use paged_rs::engine::{RunStyle, StyledRun};
use paged_rs::export::{export_docx, export_epub, BookMeta, Cover};
use paged_rs::folio::Chapter;
use zip::ZipArchive;

fn meta() -> BookMeta {
    BookMeta { title: "Libro".into(), author: "Autora".into(), language: "es".into(), identifier: String::new(), cover: None }
}

fn chapters() -> Vec<Chapter> {
    let runs = vec![
        StyledRun { text: "Texto ".into(), style: RunStyle::default() },
        StyledRun { text: "fuerte".into(), style: RunStyle { bold: true, ..Default::default() } },
        StyledRun { text: ".\n\n***\n\nTras la escena.".into(), style: RunStyle::default() },
    ];
    let text: String = runs.iter().map(|r| r.text.as_str()).collect();
    vec![
        Chapter { title: "Uno".into(), text, lang: "es".into(), runs, section_title: "Parte I".into(), group_label: "Parte I".into(), show_in_toc: true, allow_capital: true },
        Chapter { title: "Dos".into(), text: "Cuerpo.".into(), lang: "es".into(), runs: vec![], section_title: "Parte II".into(), group_label: "Parte II".into(), show_in_toc: true, allow_capital: true },
    ]
}

/// Lee una entrada del zip como String (falla si no existe).
fn entry(bytes: &[u8], name: &str) -> String {
    let mut zip = ZipArchive::new(Cursor::new(bytes.to_vec())).expect("zip válido");
    let mut f = zip.by_name(name).unwrap_or_else(|_| panic!("falta {name}"));
    let mut s = String::new();
    f.read_to_string(&mut s).unwrap();
    s
}

fn names(bytes: &[u8]) -> Vec<String> {
    let zip = ZipArchive::new(Cursor::new(bytes.to_vec())).expect("zip válido");
    zip.file_names().map(|s| s.to_string()).collect()
}

#[test]
fn epub_structure_and_content() {
    let epub = export_epub(&meta(), &chapters()).unwrap();
    let ns = names(&epub);
    for need in ["mimetype", "META-INF/container.xml", "OEBPS/content.opf", "OEBPS/nav.xhtml", "OEBPS/ch001.xhtml", "OEBPS/ch002.xhtml"] {
        assert!(ns.iter().any(|n| n == need), "EPUB debe contener {need}");
    }
    // mimetype: primera entrada y sin comprimir (requisito OCF).
    let mut zip = ZipArchive::new(Cursor::new(epub.clone())).unwrap();
    assert_eq!(zip.by_index(0).unwrap().name(), "mimetype", "mimetype debe ir primero");
    assert_eq!(zip.by_index(0).unwrap().compression(), zip::CompressionMethod::Stored, "mimetype sin comprimir");

    let ch1 = entry(&epub, "OEBPS/ch001.xhtml");
    assert!(ch1.contains("<strong>fuerte</strong>"), "estilo bold preservado");
    assert!(ch1.contains("<hr class=\"scene\"/>"), "corte de escena → hr");
    assert!(!ch1.contains("***"), "el separador no debe quedar como texto");

    let nav = entry(&epub, "OEBPS/nav.xhtml");
    assert!(nav.contains("<span>Parte I</span>") && nav.contains("<span>Parte II</span>"), "ToC agrupado por group_label");
    assert!(nav.contains("href=\"ch001.xhtml\""), "entradas enlazan a los capítulos");
}

#[test]
fn docx_structure_and_content() {
    let docx = export_docx(&meta(), &chapters()).unwrap();
    let ns = names(&docx);
    for need in ["[Content_Types].xml", "_rels/.rels", "word/document.xml", "word/styles.xml"] {
        assert!(ns.iter().any(|n| n == need), "DOCX debe contener {need}");
    }
    let doc = entry(&docx, "word/document.xml");
    assert!(doc.contains("<w:b/>"), "estilo bold preservado");
    assert!(doc.contains("w:val=\"Heading1\""), "encabezado de grupo");
    assert!(doc.contains("w:val=\"Scene\""), "corte de escena con estilo Scene");
    assert!(!doc.contains("&gt;***&lt;") && !doc.contains(">***<"), "el separador no queda como texto suelto");
}

#[test]
fn epub_with_cover() {
    let mut m = meta();
    m.cover = Some(Cover { bytes: b"\x89PNG\r\n\x1a\n fake png bytes".to_vec(), mime: "image/png".into() });
    let epub = export_epub(&m, &chapters()).unwrap();

    let ns = names(&epub);
    assert!(ns.iter().any(|n| n == "OEBPS/cover.png"), "la imagen de portada debe estar");
    assert!(ns.iter().any(|n| n == "OEBPS/cover.xhtml"), "la página de portada debe estar");

    let opf = entry(&epub, "OEBPS/content.opf");
    assert!(opf.contains("properties=\"cover-image\""), "manifest marca la portada (EPUB 3)");
    assert!(opf.contains("<meta name=\"cover\" content=\"cover-image\"/>"), "meta cover (EPUB 2)");
    // La portada va primera en el orden de lectura.
    let cover_pos = opf.find("idref=\"cover\"").expect("cover en spine");
    let ch1_pos = opf.find("idref=\"ch001\"").expect("ch001 en spine");
    assert!(cover_pos < ch1_pos, "la portada va antes que el primer capítulo");
}

#[test]
fn export_new_inline_styles_and_headings() {
    // Capítulo con subtítulos [h2]/[h3], super/subíndice, color y resaltado, y un [keep].
    use paged_rs::engine::ScriptPos;
    let runs = vec![
        StyledRun { text: "[h2] Sección primera\n\nAgua H".into(), style: RunStyle::default() },
        StyledRun { text: "2".into(), style: RunStyle { script: ScriptPos::Sub, ..Default::default() } },
        StyledRun { text: "O y x".into(), style: RunStyle::default() },
        StyledRun { text: "2".into(), style: RunStyle { script: ScriptPos::Super, ..Default::default() } },
        StyledRun { text: " ".into(), style: RunStyle::default() },
        StyledRun { text: "rojo".into(), style: RunStyle { color: Some([200, 0, 0]), ..Default::default() } },
        StyledRun { text: " ".into(), style: RunStyle::default() },
        StyledRun { text: "marcado".into(), style: RunStyle { highlight: Some([255, 255, 0]), ..Default::default() } },
        StyledRun { text: ".\n\n[keep]\n\n[h3] Sub menor\n\nCuerpo final.\n\n[endkeep]".into(), style: RunStyle::default() },
    ];
    let text: String = runs.iter().map(|r| r.text.as_str()).collect();
    let chs = vec![Chapter { title: "Uno".into(), text, lang: "es".into(), runs, section_title: String::new(), group_label: String::new(), show_in_toc: true, allow_capital: true }];

    let epub = export_epub(&meta(), &chs).unwrap();
    let ch1 = entry(&epub, "OEBPS/ch001.xhtml");
    assert!(ch1.contains(">Sección primera</h3>"), "[h2] → <h3>: {ch1}");
    assert!(ch1.contains(">Sub menor</h4>"), "[h3] → <h4>");
    assert!(!ch1.contains("[h2]") && !ch1.contains("[h3]") && !ch1.contains("[keep]") && !ch1.contains("[endkeep]"), "marcadores fuera del EPUB");
    assert!(ch1.contains("<sub>2</sub>") && ch1.contains("<sup>2</sup>"), "super/subíndice");
    assert!(ch1.contains("color:#c80000"), "color de tinta");
    assert!(ch1.contains("background-color:#ffff00"), "resaltado");

    let docx = export_docx(&meta(), &chs).unwrap();
    let doc = entry(&docx, "word/document.xml");
    assert!(doc.contains("w:val=\"Heading3\"") && doc.contains("w:val=\"Heading4\""), "subtítulos DOCX");
    assert!(doc.contains("superscript") && doc.contains("subscript"), "vertAlign DOCX");
    assert!(doc.contains("<w:color w:val=\"C80000\"/>"), "color DOCX");
    assert!(doc.contains("w:fill=\"FFFF00\""), "resaltado DOCX");
    assert!(!doc.contains("[keep]") && !doc.contains("[h2]"), "marcadores fuera del DOCX");
}
