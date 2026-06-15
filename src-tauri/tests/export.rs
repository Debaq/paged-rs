//! Exportación reflowable (EPUB/DOCX): el archivo es un ZIP válido con las partes
//! esperadas, preserva estilos en línea, detecta cortes de escena y agrupa el ToC.

use std::io::{Cursor, Read};

use paged_rs::engine::{RunStyle, StyledRun};
use paged_rs::export::{export_docx, export_epub, BookMeta, Cover};
use paged_rs::folio::Chapter;
use zip::ZipArchive;

fn meta() -> BookMeta {
    BookMeta { title: "Libro".into(), author: "Autora".into(), language: "es".into(), identifier: String::new(), cover: None, subject: "Ficción".into(), keywords: vec!["novela".into(), "prueba".into()] }
}

fn chapters() -> Vec<Chapter> {
    let runs = vec![
        StyledRun { text: "Texto ".into(), style: RunStyle::default() },
        StyledRun { text: "fuerte".into(), style: RunStyle { bold: true, ..Default::default() } },
        StyledRun { text: ".\n\n***\n\nTras la escena.".into(), style: RunStyle::default() },
    ];
    let text: String = runs.iter().map(|r| r.text.as_str()).collect();
    vec![
        Chapter { title: "Uno".into(), text, lang: "es".into(), runs, section_title: "Parte I".into(), group_label: "Parte I".into(), show_in_toc: true, allow_capital: true, opening_number: None, opening_unnumbered: false },
        Chapter { title: "Dos".into(), text: "Cuerpo.".into(), lang: "es".into(), runs: vec![], section_title: "Parte II".into(), group_label: "Parte II".into(), show_in_toc: true, allow_capital: true, opening_number: None, opening_unnumbered: false },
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
    // Hoja real (no sectPr vacío): el default es 6×9" = 8640×12960 twips.
    assert!(doc.contains("<w:pgSz w:w=\"8640\" w:h=\"12960\"/>"), "tamaño de hoja en sectPr");
    assert!(doc.contains("<w:pgMar "), "márgenes en sectPr");
}

#[test]
fn docx_paper_font_and_embed() {
    use paged_rs::engine::FontCatalog;
    use paged_rs::export::{export_docx_styled, DocStyle};
    use paged_rs::layout::{Margins, PageConfig};

    let cat = FontCatalog::repo_default();
    let page = PageConfig {
        width: 480.0,
        height: 720.0,
        margin: 60.0,
        font_size: 20.0,
        line_height: 28.0,
        margins: Margins { top: Some(60.0), bottom: Some(72.0), inner: Some(96.0), outer: Some(48.0) },
    };
    // Flujo: justificado, sangría 1ª línea 24px (→360 twips) y separación 6px (→90 twips).
    let style = DocStyle::from_page(&page, "Amazon Endure").with_embed(cat).with_flow(true, 24.0, 6.0);
    let docx = export_docx_styled(&meta(), &chapters(), &style).unwrap();
    let ns = names(&docx);

    // Hoja: 480px = 7200 twips (×15), 720px = 10800. Margen interior 96px = 1440 (a la izq).
    let doc = entry(&docx, "word/document.xml");
    assert!(doc.contains("<w:pgSz w:w=\"7200\" w:h=\"10800\"/>"), "hoja desde PageConfig: {doc}");
    assert!(doc.contains("w:left=\"1440\"") && doc.contains("w:right=\"720\""), "interior(lomo) a la izq, exterior a la der");

    // Fuente + cuerpo: 20px → sz 30 (half-pt), rFonts con la familia.
    let styles = entry(&docx, "word/styles.xml");
    assert!(styles.contains("w:ascii=\"Amazon Endure\""), "familia por defecto del documento");
    assert!(styles.contains("<w:sz w:val=\"30\"/>"), "cuerpo 20px → 30 half-pt");
    // La fuente debe entrar TAMBIÉN a los títulos (Word, si no, usa su fuente de tema):
    // rFonts explícito en el rPr de cada estilo de título. Esperamos ≥6 (docDefaults+Title+H1-4).
    assert!(
        styles.matches("w:ascii=\"Amazon Endure\"").count() >= 6,
        "rFonts en docDefaults Y en estilos de título"
    );
    let h1 = styles.split("styleId=\"Heading1\"").nth(1).unwrap();
    assert!(h1[..h1.find("</w:style>").unwrap()].contains("w:ascii=\"Amazon Endure\""), "Heading1 lleva la fuente");

    // Flujo del cuerpo en el estilo Normal: justificado + sangría + interlineado (28/20=1.4 → 336).
    let normal = styles.split("w:default=\"1\"").nth(1).unwrap();
    let normal = &normal[..normal.find("</w:style>").unwrap()];
    assert!(normal.contains("<w:jc w:val=\"both\"/>"), "cuerpo justificado");
    assert!(normal.contains("w:firstLine=\"360\""), "sangría 1ª línea 24px → 360 twips");
    assert!(normal.contains("w:line=\"336\""), "interlineado 1.4 → 336/240");
    // El párrafo de apertura (primero del capítulo) anula la sangría.
    assert!(doc.contains("<w:ind w:firstLine=\"0\"/>"), "apertura sin sangría");

    // Salto de página entre capítulos: el 2º capítulo arranca en hoja nueva.
    assert!(doc.contains("<w:pageBreakBefore/>"), "capítulo nuevo en página nueva");
    // Folio: pie con el campo PAGE referenciado desde sectPr.
    assert!(doc.contains("<w:footerReference w:type=\"default\""), "pie referenciado en sectPr");
    assert!(ns.iter().any(|n| n == "word/footer1.xml"), "parte del pie con el folio");
    let footer = entry(&docx, "word/footer1.xml");
    assert!(footer.contains("w:instr=\" PAGE \""), "campo PAGE (folio)");

    // Espejo de márgenes (encuadernado) en settings + flags de embebido.
    let settings = entry(&docx, "word/settings.xml");
    assert!(settings.contains("<w:mirrorMargins/>"), "espejo por lomo");
    assert!(settings.contains("<w:embedTrueTypeFonts/>"), "flag de fuentes embebidas");

    // Fuente EMBEBIDA: partes odttf + fontTable + content-type de fuente ofuscada.
    for need in ["word/fontTable.xml", "word/fonts/font1.odttf"] {
        assert!(ns.iter().any(|n| n == need), "DOCX debe contener {need}");
    }
    let ct = entry(&docx, "[Content_Types].xml");
    assert!(ct.contains("obfuscatedFont"), "content-type de fuente ofuscada");

    // La ofuscación es REVERSIBLE y da una OTF válida (firma OTTO): clave = GUID invertida.
    use std::io::Read;
    let ft = entry(&docx, "word/fontTable.xml");
    let key_hex: String = ft
        .split("w:fontKey=\"{")
        .nth(1)
        .unwrap()
        .chars()
        .take_while(|&c| c != '}')
        .filter(|c| c.is_ascii_hexdigit())
        .collect();
    let guid: Vec<u8> = (0..16).map(|i| u8::from_str_radix(&key_hex[i * 2..i * 2 + 2], 16).unwrap()).collect();
    let mut zip = ZipArchive::new(Cursor::new(docx.clone())).unwrap();
    let mut raw = Vec::new();
    zip.by_name("word/fonts/font1.odttf").unwrap().read_to_end(&mut raw).unwrap();
    for i in 0..32 {
        raw[i] ^= guid[15 - (i % 16)];
    }
    assert_eq!(&raw[..4], b"OTTO", "des-ofuscado debe ser una OpenType (OTTO)");
}

#[test]
fn odt_structure_paper_font_folio() {
    use paged_rs::engine::FontCatalog;
    use paged_rs::export::{export_odt_styled, DocStyle};
    use paged_rs::layout::{Margins, PageConfig};

    let cat = FontCatalog::repo_default();
    let page = PageConfig {
        width: 480.0,
        height: 720.0,
        margin: 60.0,
        font_size: 20.0,
        line_height: 28.0,
        margins: Margins { top: Some(60.0), bottom: Some(72.0), inner: Some(96.0), outer: Some(48.0) },
    };
    let style = DocStyle::from_page(&page, "Amazon Endure").with_embed(cat).with_flow(true, 24.0, 6.0);
    let odt = export_odt_styled(&meta(), &chapters(), &style).unwrap();
    let ns = names(&odt);

    // ZIP OASIS: mimetype primero y SIN comprimir; partes ODF + fuentes en plano.
    let mut zip = ZipArchive::new(Cursor::new(odt.clone())).unwrap();
    assert_eq!(zip.by_index(0).unwrap().name(), "mimetype", "mimetype primero");
    assert_eq!(zip.by_index(0).unwrap().compression(), zip::CompressionMethod::Stored, "mimetype sin comprimir");
    for need in ["META-INF/manifest.xml", "content.xml", "styles.xml", "meta.xml", "Fonts/font1.otf"] {
        assert!(ns.iter().any(|n| n == need), "ODT debe contener {need}");
    }

    // Hoja real: 480px = 12.7cm, 720px = 19.05cm. Fuente embebida en plano (sin ofuscar).
    let styles = entry(&odt, "styles.xml");
    assert!(styles.contains("fo:page-width=\"12.700cm\"") && styles.contains("fo:page-height=\"19.050cm\""), "hoja en cm: {styles}");
    assert!(styles.contains("svg:font-family=\"Amazon Endure\""), "familia declarada");
    assert!(styles.contains("xlink:href=\"Fonts/font1.otf\""), "face embebida referenciada");
    assert!(styles.contains("fo:text-align=\"justify\""), "cuerpo justificado");
    assert!(styles.contains("<text:page-number"), "folio en el pie del master-page");

    // La fuente embebida es una OTF válida EN PLANO (sin ofuscación ODTTF): firma OTTO.
    use std::io::Read;
    let mut raw = Vec::new();
    zip.by_name("Fonts/font1.otf").unwrap().read_to_end(&mut raw).unwrap();
    assert_eq!(&raw[..4], b"OTTO", "fuente embebida en plano = OpenType");

    // Salto de página por capítulo (estilo automático con break-before).
    let content = entry(&odt, "content.xml");
    assert!(content.contains("fo:break-before=\"page\""), "capítulo nuevo en página nueva");
}

#[test]
fn tier1_docx_lang_hyphen_quotes_widows_meta_toc() {
    use paged_rs::engine::{RunStyle, StyledRun};
    use paged_rs::export::{export_docx_styled, DocStyle};
    use paged_rs::layout::PageConfig;

    // Capítulo con comillas rectas → deben curvarse (es: “ ”).
    let runs = vec![StyledRun { text: "Dijo \"hola\" al entrar.\n\nSegundo párrafo.".into(), style: RunStyle::default() }];
    let text: String = runs.iter().map(|r| r.text.as_str()).collect();
    let chs = vec![
        Chapter { title: "Uno".into(), text, lang: "es".into(), runs, section_title: String::new(), group_label: String::new(), show_in_toc: true, allow_capital: true, opening_number: None, opening_unnumbered: false },
        Chapter { title: "Two".into(), text: "Plain body.".into(), lang: "en".into(), runs: vec![], section_title: String::new(), group_label: String::new(), show_in_toc: true, allow_capital: true, opening_number: None, opening_unnumbered: false },
    ];
    let page = PageConfig { width: 576.0, height: 864.0, margin: 72.0, font_size: 18.0, line_height: 26.0, margins: Default::default() };
    let style = DocStyle::from_page(&page, "Amazon Endure");
    let docx = export_docx_styled(&meta(), &chs, &style).unwrap();

    let doc = entry(&docx, "word/document.xml");
    // Comillas tipográficas (curvas “ ”), no rectas.
    assert!(doc.contains("\u{201C}hola\u{201D}"), "comillas curvadas: {doc}");
    assert!(!doc.contains(">Dijo \"hola\""), "no quedan comillas rectas");
    // Índice navegable: campo TOC + título "Índice".
    assert!(doc.contains(" TOC "), "campo TOC");
    assert!(doc.contains(">Índice<"), "título del índice");
    // Idioma por capítulo: el 2º capítulo (en) difiere del primario (es) → override de run.
    assert!(doc.contains("<w:lang w:val=\"en\"/>"), "override de idioma por capítulo");

    let styles = entry(&docx, "word/styles.xml");
    assert!(styles.contains("<w:lang w:val=\"es\"/>"), "idioma primario en docDefaults");
    assert!(styles.contains("<w:widowControl/>"), "control de viudas/huérfanas");

    let settings = entry(&docx, "word/settings.xml");
    assert!(settings.contains("<w:autoHyphenation/>"), "guionado automático");
    assert!(settings.contains("<w:updateFields w:val=\"true\"/>"), "recalcular campos (TOC) al abrir");

    let core = entry(&docx, "docProps/core.xml");
    assert!(core.contains("<dc:subject>Ficción</dc:subject>"), "asunto");
    assert!(core.contains("<cp:keywords>novela, prueba</cp:keywords>"), "keywords");
}

#[test]
fn tier1_epub_font_embed_and_css() {
    use paged_rs::engine::FontCatalog;
    use paged_rs::export::{export_epub_styled, DocStyle};
    use paged_rs::layout::PageConfig;

    let cat = FontCatalog::repo_default();
    let page = PageConfig { width: 576.0, height: 864.0, margin: 72.0, font_size: 18.0, line_height: 27.0, margins: Default::default() };
    let style = DocStyle::from_page(&page, "Amazon Endure").with_embed(cat).with_flow(true, 21.6, 0.0);
    let epub = export_epub_styled(&meta(), &chapters(), &style).unwrap();
    let ns = names(&epub);

    // Fuente embebida: las 4 faces en plano bajo OEBPS/fonts/ + declaradas en el manifest.
    for need in ["OEBPS/fonts/font1.otf", "OEBPS/fonts/font4.otf"] {
        assert!(ns.iter().any(|n| n == need), "EPUB debe contener {need}");
    }
    let opf = entry(&epub, "OEBPS/content.opf");
    assert!(opf.contains("media-type=\"application/vnd.ms-opentype\""), "fuentes en el manifest");
    assert!(opf.contains("<dc:subject>Ficción</dc:subject>"), "asunto en el opf");

    let css = entry(&epub, "OEBPS/styles.css");
    assert!(css.contains("@font-face"), "@font-face para la fuente embebida");
    assert!(css.contains("font-family: \"Amazon Endure\""), "familia del cuerpo");
    assert!(css.contains("hyphens: auto"), "guionado CSS");
    assert!(css.contains("line-height: 1.500"), "interlineado 27/18 = 1.5");
    assert!(css.contains("orphans: 2") && css.contains("widows: 2"), "viudas/huérfanas");

    // Idioma por capítulo en el xhtml.
    let ch1 = entry(&epub, "OEBPS/ch001.xhtml");
    assert!(ch1.contains("xml:lang=\"es\""), "idioma del capítulo");
}

#[test]
fn tier2_docx_running_heads_and_outer_folio() {
    use paged_rs::export::{export_docx_styled, DocStyle};
    use paged_rs::layout::PageConfig;

    let page = PageConfig { width: 576.0, height: 864.0, margin: 72.0, font_size: 18.0, line_height: 26.0, margins: Default::default() };
    let style = DocStyle::from_page(&page, "Amazon Endure"); // running_heads + folio_outer = true por defecto
    let docx = export_docx_styled(&meta(), &chapters(), &style).unwrap();
    let ns = names(&docx);

    // Partes par/impar de encabezado y pie.
    for need in ["word/header1.xml", "word/header2.xml", "word/footer1.xml", "word/footer2.xml"] {
        assert!(ns.iter().any(|n| n == need), "DOCX debe contener {need}");
    }
    // Encabezado: recto=título (derecha), verso=autor (izquierda).
    let h1 = entry(&docx, "word/header1.xml");
    let h2 = entry(&docx, "word/header2.xml");
    assert!(h1.contains("Libro") && h1.contains("w:val=\"right\""), "recto: título a la derecha");
    assert!(h2.contains("Autora") && h2.contains("w:val=\"left\""), "verso: autor a la izquierda");
    // Folio exterior: recto derecha, verso izquierda.
    assert!(entry(&docx, "word/footer1.xml").contains("w:val=\"right\""), "folio recto a la derecha");
    assert!(entry(&docx, "word/footer2.xml").contains("w:val=\"left\""), "folio verso a la izquierda");

    let doc = entry(&docx, "word/document.xml");
    assert!(doc.contains("<w:headerReference w:type=\"default\"") && doc.contains("<w:headerReference w:type=\"even\""), "refs de encabezado par/impar");
    assert!(doc.contains("<w:footerReference w:type=\"even\""), "ref de pie verso");
    assert!(entry(&docx, "word/settings.xml").contains("<w:evenAndOddHeaders/>"), "par/impar activo");
    let ct = entry(&docx, "[Content_Types].xml");
    assert!(ct.contains("wordprocessingml.header+xml") && ct.contains("wordprocessingml.footer+xml"), "content-types de header/footer");
}

#[test]
fn tier2_odt_running_heads_and_outer_folio() {
    use paged_rs::export::{export_odt_styled, DocStyle};
    use paged_rs::layout::PageConfig;

    let page = PageConfig { width: 480.0, height: 720.0, margin: 60.0, font_size: 20.0, line_height: 28.0, margins: Default::default() };
    let style = DocStyle::from_page(&page, "Amazon Endure");
    let odt = export_odt_styled(&meta(), &chapters(), &style).unwrap();
    let styles = entry(&odt, "styles.xml");

    // Encabezado par/impar + folio par/impar en el master-page.
    assert!(styles.contains("<style:header>") && styles.contains("<style:header-left>"), "header recto + verso");
    assert!(styles.contains("<style:footer>") && styles.contains("<style:footer-left>"), "folio recto + verso");
    // Título en el header recto, autor en el verso.
    assert!(styles.contains(">Libro</text:p></style:header>"), "título en recto");
    assert!(styles.contains(">Autora</text:p></style:header-left>"), "autor en verso");
    // Estilos de alineación exterior.
    assert!(styles.contains("style:name=\"HRight\"") && styles.contains("style:name=\"HLeft\""), "estilos de alineación");
    assert!(styles.contains("<style:header-style>"), "área de encabezado reservada");
}

#[test]
fn tier2_front_matter_docx_odt() {
    use paged_rs::export::{export_docx_book, export_odt_book, DocStyle};
    use paged_rs::layout::PageConfig;
    use paged_rs::special::SpecialPage;

    // Página de título (front matter, `before_chapter` = 0). Construida por JSON: los
    // `serde(default)` rellenan los campos no esenciales.
    let sp: SpecialPage = serde_json::from_str(
        r#"{"kind":"title","before_chapter":0,"block":"center","folio":"none","elements":[
            {"kind":"rule","text":"EL HUECO","font_size":48,"style":"normal","align":"center","space_before":0,"space_after":24},
            {"kind":"rule","text":"N. Maquetador","font_size":22,"style":"small_caps","align":"center","space_before":12,"space_after":0}
        ]}"#,
    )
    .expect("SpecialPage JSON válido");
    let specials = vec![sp];

    let page = PageConfig { width: 576.0, height: 864.0, margin: 72.0, font_size: 18.0, line_height: 26.0, margins: Default::default() };
    let style = DocStyle::from_page(&page, "Amazon Endure");

    // DOCX: título + autor en versalitas, ANTES del índice.
    let docx = export_docx_book(&meta(), &chapters(), &specials, None, &style).unwrap();
    let doc = entry(&docx, "word/document.xml");
    assert!(doc.contains("EL HUECO"), "título en el front matter");
    assert!(doc.contains("<w:smallCaps/>"), "autor en versalitas");
    let pos_title = doc.find("EL HUECO").expect("título");
    let pos_toc = doc.find(">Índice<").expect("índice");
    assert!(pos_title < pos_toc, "front matter va antes del índice");

    // ODT: título + versalitas, con estilo automático de matter.
    let odt = export_odt_book(&meta(), &chapters(), &specials, None, &style).unwrap();
    let content = entry(&odt, "content.xml");
    assert!(content.contains("EL HUECO"), "título en ODT");
    assert!(content.contains("fo:font-variant=\"small-caps\""), "versalitas ODT");
    assert!(content.contains("style:name=\"MP1\""), "estilo de párrafo de matter");

    // EPUB: el front matter es su propio xhtml, antes de los capítulos en el spine.
    use paged_rs::export::export_epub_book;
    let epub = export_epub_book(&meta(), &chapters(), &specials, None, &style).unwrap();
    let ns = names(&epub);
    assert!(ns.iter().any(|n| n == "OEBPS/matter001.xhtml"), "xhtml de front matter");
    let m = entry(&epub, "OEBPS/matter001.xhtml");
    assert!(m.contains("EL HUECO") && m.contains("font-variant:small-caps"), "título + versalitas en EPUB");
    let opf = entry(&epub, "OEBPS/content.opf");
    let pos_matter = opf.find("idref=\"matter1\"").expect("matter en spine");
    let pos_ch1 = opf.find("idref=\"ch001\"").expect("ch001 en spine");
    assert!(pos_matter < pos_ch1, "front matter antes del primer capítulo");
}

#[test]
fn tier2_opening_label() {
    use paged_rs::export::{export_docx_book, export_epub_book, export_odt_book, DocStyle};
    use paged_rs::layout::PageConfig;
    use paged_rs::opening::OpeningConfig;

    // Rótulo "Capítulo N" en versalitas, centrado, antes del título.
    let op: OpeningConfig = serde_json::from_str(
        r#"{"enabled":true,"sink":0,"label_gap":0,"show_folio":false,
            "elements":[{"kind":"labeled","text":"Capítulo","font_size":16,"style":"small_caps","align":"center","space_before":0,"space_after":8}],
            "capital":{"enabled":false,"lines":3,"align":"drop","gutter":0,"font_size":48,"small_caps":"none"}}"#,
    )
    .expect("OpeningConfig JSON válido");

    let page = PageConfig { width: 576.0, height: 864.0, margin: 72.0, font_size: 18.0, line_height: 26.0, margins: Default::default() };
    let style = DocStyle::from_page(&page, "Amazon Endure");

    // DOCX: rótulo "Capítulo 1"/"Capítulo 2", versalitas, ANTES del título ("Uno").
    let docx = export_docx_book(&meta(), &chapters(), &[], Some(&op), &style).unwrap();
    let doc = entry(&docx, "word/document.xml");
    assert!(doc.contains("Capítulo 1") && doc.contains("Capítulo 2"), "rótulo por capítulo");
    assert!(doc.contains("<w:smallCaps/>"), "rótulo en versalitas");
    let p_lab = doc.find("Capítulo 1").expect("rótulo");
    let p_title = doc.find(">Uno<").expect("título");
    assert!(p_lab < p_title, "rótulo antes del título");

    // ODT: estilo automático ML1.
    let odt = export_odt_book(&meta(), &chapters(), &[], Some(&op), &style).unwrap();
    let content = entry(&odt, "content.xml");
    assert!(content.contains("Capítulo 1"), "rótulo ODT");
    assert!(content.contains("style:name=\"ML1\""), "estilo de rótulo ODT");

    // EPUB: en el xhtml del capítulo, con versalitas inline.
    let epub = export_epub_book(&meta(), &chapters(), &[], Some(&op), &style).unwrap();
    let ch1 = entry(&epub, "OEBPS/ch001.xhtml");
    assert!(ch1.contains("Capítulo 1") && ch1.contains("font-variant:small-caps"), "rótulo EPUB");
}

#[test]
fn tier2_docx_fine_folio_roman_then_arabic() {
    use paged_rs::export::{export_docx_styled, DocStyle};
    use paged_rs::layout::PageConfig;

    // 2 capítulos → hay índice (front matter) → se separa en 2 secciones.
    let page = PageConfig { width: 576.0, height: 864.0, margin: 72.0, font_size: 18.0, line_height: 26.0, margins: Default::default() };
    let style = DocStyle::from_page(&page, "Amazon Endure"); // folio_roman_front + page_numbers por defecto
    let docx = export_docx_styled(&meta(), &chapters(), &style).unwrap();
    let doc = entry(&docx, "word/document.xml");

    // Sección de front matter con folio romano + sección del cuerpo reiniciada a 1 arábigo.
    assert!(doc.contains("<w:pgNumType w:fmt=\"lowerRoman\"/>"), "front matter en romanos");
    assert!(doc.contains("<w:pgNumType w:fmt=\"decimal\" w:start=\"1\"/>"), "cuerpo reinicia a 1 arábigo");
    // El romano va antes del arábigo en el documento.
    let pos_roman = doc.find("lowerRoman").expect("romano");
    let pos_arabic = doc.find("w:start=\"1\"").expect("reinicio");
    assert!(pos_roman < pos_arabic, "front (romano) antes del cuerpo (arábigo)");

    // Con 1 solo capítulo y sin índice/specials NO se separa (compat: una sola sección).
    let one = vec![chapters().into_iter().next().unwrap()];
    let docx1 = export_docx_styled(&meta(), &one, &style).unwrap();
    let doc1 = entry(&docx1, "word/document.xml");
    assert!(!doc1.contains("<w:pgNumType"), "sin front matter: una sola sección, sin pgNumType");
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
    let chs = vec![Chapter { title: "Uno".into(), text, lang: "es".into(), runs, section_title: String::new(), group_label: String::new(), show_in_toc: true, allow_capital: true, opening_number: None, opening_unnumbered: false }];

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
