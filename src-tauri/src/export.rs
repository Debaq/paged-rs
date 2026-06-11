//! Exportación a formatos REFLOWABLES (EPUB y DOCX) desde el MODELO DE ENTRADA.
//!
//! A diferencia de `render`/`pdf` (layout FIJO: coordenadas exactas → PNG/PDF), aquí NO
//! hay paginación ni saltos de línea: el lector/Word recompone. Por eso esto NO consume
//! la salida del paginador (`PageLayout`/placements son coordenadas fijas), sino los
//! `Chapter` crudos (texto + `runs` con estilo + `group_label`/`section_title`). Es pura
//! serialización + mapeo de estilos a marcado semántico (xhtml/css y OOXML).
//!
//! Ambos formatos son un ZIP de XML; solo se comparte el writer ZIP (`zip`).

use std::io::{Cursor, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::engine::RunStyle;
use crate::folio::Chapter;

/// Imagen de portada para el EPUB (bytes ya codificados, PNG/JPEG).
pub struct Cover {
    pub bytes: Vec<u8>,
    /// Media-type MIME, p.ej. "image/jpeg" o "image/png".
    pub mime: String,
}

impl Cover {
    /// Extensión del archivo dentro del EPUB, derivada del MIME.
    fn ext(&self) -> &str {
        let m = self.mime.to_ascii_lowercase();
        if m.contains("png") {
            "png"
        } else if m.contains("jpeg") || m.contains("jpg") {
            "jpg"
        } else if m.contains("gif") {
            "gif"
        } else if m.contains("webp") {
            "webp"
        } else {
            "img"
        }
    }
}

/// Metadatos del libro para la cabecera del archivo exportado.
pub struct BookMeta {
    pub title: String,
    pub author: String,
    /// Código de idioma BCP-47 ("es", "en", "fr"…). Va en `dc:language` / `w:lang`.
    pub language: String,
    /// Identificador único (ISBN, URN, UUID…). Si está vacío se deriva del título.
    pub identifier: String,
    /// Portada opcional (solo EPUB). DOCX la ignora (Word no tiene "portada" estándar).
    pub cover: Option<Cover>,
}

impl BookMeta {
    fn ident(&self) -> String {
        if self.identifier.trim().is_empty() {
            format!("urn:paged-rs:{}", slug(&self.title))
        } else {
            self.identifier.clone()
        }
    }
}

// ---- Modelo normalizado intermedio (común a EPUB y DOCX) ----

/// Un tramo de texto con estilo (mapea `RunStyle`).
struct Span {
    text: String,
    style: RunStyle,
}

/// Un bloque de contenido de un capítulo.
enum Block {
    /// Encabezado: `level` 1 = grupo/parte, 2 = capítulo (1 si no hay grupo).
    Heading { level: u8, text: String },
    /// Párrafo de texto con tramos estilados.
    Para(Vec<Span>),
    /// Separador de escena (los `***`/`---` del cuerpo).
    Scene,
    /// Salto de página forzado.
    PageBreak,
}

fn is_sep_char(c: char) -> bool {
    matches!(c, '-' | '*' | '_' | '·' | '•' | '—' | '–' | '~')
}

/// ¿El texto del párrafo (sin espacios) es solo separadores y suma ≥2? → corte de escena.
fn para_is_scene(text: &str) -> bool {
    let mut sep = 0usize;
    for c in text.chars() {
        if c.is_whitespace() {
            continue;
        }
        if is_sep_char(c) {
            sep += 1;
        } else {
            return false;
        }
    }
    sep >= 2
}

/// ¿El párrafo es un salto de página manual? ([pagebreak], [pb], <pagebreak>).
fn para_is_page_break(text: &str) -> bool {
    let t = text.trim();
    t == "[pagebreak]" || t == "[pb]" || t == "<pagebreak>"
}

/// ¿Marcador de flujo sin equivalente reflowable? ([keep]/[endkeep]/[columnbreak]…):
/// se DESCARTA en EPUB/DOCX (allí no hay hojas ni columnas que cortar).
fn para_is_flow_marker(text: &str) -> bool {
    matches!(text.trim(), "[keep]" | "[endkeep]" | "[/keep]" | "[columnbreak]" | "[colbreak]" | "[cb]")
}

/// Nivel de subtítulo del párrafo (`[h2] …` → 3, `[h3] …` → 4 — los niveles 1/2 son
/// grupo/capítulo). Devuelve el nivel y el texto SIN marcador.
fn para_heading(text: &str) -> Option<(u8, String)> {
    let t = text.trim_start();
    for (mark, level) in [("[h2]", 3u8), ("[h3]", 4u8)] {
        if let Some(rest) = t.strip_prefix(mark) {
            return Some((level, rest.trim().to_string()));
        }
    }
    None
}

/// Parte el texto/`runs` de un capítulo en párrafos de spans. Si `runs` está vacío, usa
/// `text` como un solo span por párrafo (separados por `\n\n`). Si hay `runs`, los recorre
/// preservando estilo y cortando párrafos en cada `\n\n` (su concatenación == `text`).
fn body_blocks(ch: &Chapter) -> Vec<Block> {
    let mut out = Vec::new();
    let mut para: Vec<Span> = Vec::new();
    let flush = |para: &mut Vec<Span>, out: &mut Vec<Block>| {
        if para.is_empty() {
            return;
        }
        let joined: String = para.iter().map(|s| s.text.as_str()).collect();
        if para_is_scene(&joined) {
            para.clear();
            out.push(Block::Scene);
        } else if para_is_page_break(&joined) {
            para.clear();
            out.push(Block::PageBreak);
        } else if para_is_flow_marker(&joined) {
            para.clear(); // [keep]/[columnbreak]: solo tienen sentido paginados
        } else if let Some((level, text)) = para_heading(&joined) {
            para.clear();
            if !text.is_empty() {
                out.push(Block::Heading { level, text });
            }
        } else {
            out.push(Block::Para(std::mem::take(para)));
        }
    };

    if ch.runs.is_empty() {
        for p in ch.text.split("\n\n") {
            if p.trim().is_empty() {
                continue;
            }
            para.push(Span { text: p.to_string(), style: RunStyle::default() });
            flush(&mut para, &mut out);
        }
        return out;
    }

    for run in &ch.runs {
        let mut rest = run.text.as_str();
        loop {
            match rest.find("\n\n") {
                Some(pos) => {
                    let (head, tail) = rest.split_at(pos);
                    if !head.is_empty() {
                        para.push(Span { text: head.to_string(), style: run.style });
                    }
                    flush(&mut para, &mut out);
                    rest = &tail[2..];
                }
                None => {
                    if !rest.is_empty() {
                        para.push(Span { text: rest.to_string(), style: run.style });
                    }
                    break;
                }
            }
        }
    }
    flush(&mut para, &mut out);
    out
}

/// Bloques de TODO el libro: por capítulo, un encabezado de grupo cuando cambia
/// `group_label`, luego el título del capítulo y su cuerpo. Devuelve, por capítulo, el
/// índice del bloque-título (para anclar el ToC).
fn book_blocks(chapters: &[Chapter]) -> Vec<Vec<Block>> {
    let grouped = chapters.iter().any(|c| !c.group_label.trim().is_empty());
    let mut cur_group = String::new();
    let mut per_chapter = Vec::with_capacity(chapters.len());
    for ch in chapters {
        let mut blocks = Vec::new();
        let g = ch.group_label.trim();
        if !g.is_empty() && g != cur_group {
            cur_group = g.to_string();
            blocks.push(Block::Heading { level: 1, text: g.to_string() });
        }
        let chapter_level = if grouped { 2 } else { 1 };
        blocks.push(Block::Heading { level: chapter_level, text: ch.title.clone() });
        blocks.extend(body_blocks(ch));
        per_chapter.push(blocks);
    }
    per_chapter
}

// ---- Utilidades ----

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            _ => o.push(c),
        }
    }
    o
}

/// Slug ASCII simple para nombres/identificadores (no para mostrar).
fn slug(s: &str) -> String {
    let mut o = String::new();
    let mut dash = false;
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            o.push(c.to_ascii_lowercase());
            dash = false;
        } else if !dash && !o.is_empty() {
            o.push('-');
            dash = true;
        }
    }
    o.trim_matches('-').to_string()
}

// ===================== EPUB (reflowable, EPUB 3) =====================

/// Exporta el libro a EPUB 3 reflowable (un xhtml por capítulo + nav + css). Bytes del
/// `.epub` listos para escribir a disco.
pub fn export_epub(meta: &BookMeta, chapters: &[Chapter]) -> Result<Vec<u8>, String> {
    let blocks = book_blocks(chapters);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflate = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    // mimetype: PRIMERO y SIN comprimir (requisito OCF).
    zip.start_file("mimetype", stored).map_err(z)?;
    zip.write_all(b"application/epub+zip").map_err(zio)?;

    add(&mut zip, deflate, "META-INF/container.xml", CONTAINER_XML)?;
    add(&mut zip, deflate, "OEBPS/styles.css", EPUB_CSS)?;

    // Portada (opcional): la imagen (ya comprimida → Stored) + su página xhtml.
    if let Some(cover) = &meta.cover {
        let img_name = format!("OEBPS/cover.{}", cover.ext());
        zip.start_file(&img_name, stored).map_err(z)?;
        zip.write_all(&cover.bytes).map_err(zio)?;
        add(&mut zip, deflate, "OEBPS/cover.xhtml", &epub_cover_xhtml(cover))?;
    }

    // Un xhtml por capítulo.
    for (i, chap) in blocks.iter().enumerate() {
        add(&mut zip, deflate, &format!("OEBPS/{}", chapter_file(i)), &epub_chapter_xhtml(meta, chap))?;
    }
    add(&mut zip, deflate, "OEBPS/nav.xhtml", &epub_nav_xhtml(meta, chapters))?;
    add(&mut zip, deflate, "OEBPS/content.opf", &epub_opf(meta, chapters.len()))?;

    let cur = zip.finish().map_err(z)?;
    Ok(cur.into_inner())
}

fn chapter_file(i: usize) -> String {
    format!("ch{:03}.xhtml", i + 1)
}

const CONTAINER_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>
"#;

const EPUB_CSS: &str = r#"body { margin: 1em; line-height: 1.5; }
h1 { font-size: 1.6em; margin: 1.2em 0 0.6em; text-align: center; }
h2 { font-size: 1.3em; margin: 1em 0 0.5em; text-align: center; }
p { margin: 0; text-indent: 1.2em; text-align: justify; }
p.first { text-indent: 0; }
hr.scene { border: 0; text-align: center; margin: 1em 0; }
hr.scene::after { content: "* * *"; }
.page-break { page-break-before: always; break-before: page; }
"#;

fn epub_chapter_xhtml(meta: &BookMeta, blocks: &[Block]) -> String {
    let mut body = String::new();
    let mut first_para = true;
    for b in blocks {
        match b {
            Block::Heading { level, text } => {
                body.push_str(&format!("<h{0} id=\"{1}\">{2}</h{0}>\n", level, heading_id(text), esc(text)));
                first_para = true;
            }
            Block::Scene => {
                body.push_str("<hr class=\"scene\"/>\n");
                first_para = true;
            }
            Block::PageBreak => {
                body.push_str("<div class=\"page-break\"></div>\n");
                first_para = true;
            }
            Block::Para(spans) => {
                let cls = if first_para { " class=\"first\"" } else { "" };
                body.push_str(&format!("<p{}>{}</p>\n", cls, spans_to_html(spans)));
                first_para = false;
            }
        }
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xml:lang=\"{lang}\">\n<head>\n<meta charset=\"utf-8\"/>\n<title>{title}</title>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"styles.css\"/>\n</head>\n<body>\n{body}</body>\n</html>\n",
        lang = esc(&meta.language),
        title = esc(&meta.title),
        body = body,
    )
}

fn spans_to_html(spans: &[Span]) -> String {
    let mut o = String::new();
    for s in spans {
        let mut open = String::new();
        let mut close = String::new();
        if s.style.bold {
            open.push_str("<strong>");
            close.insert_str(0, "</strong>");
        }
        if s.style.italic {
            open.push_str("<em>");
            close.insert_str(0, "</em>");
        }
        if s.style.underline {
            open.push_str("<u>");
            close.insert_str(0, "</u>");
        }
        if s.style.strike {
            open.push_str("<s>");
            close.insert_str(0, "</s>");
        }
        match s.style.script {
            crate::engine::ScriptPos::Super => {
                open.push_str("<sup>");
                close.insert_str(0, "</sup>");
            }
            crate::engine::ScriptPos::Sub => {
                open.push_str("<sub>");
                close.insert_str(0, "</sub>");
            }
            crate::engine::ScriptPos::Normal => {}
        }
        // Tinta y resaltado por run → span con estilo inline (reflowable conserva color).
        if s.style.color.is_some() || s.style.highlight.is_some() {
            let mut css = String::new();
            if let Some(c) = s.style.color {
                css.push_str(&format!("color:#{:02x}{:02x}{:02x};", c[0], c[1], c[2]));
            }
            if let Some(h) = s.style.highlight {
                css.push_str(&format!("background-color:#{:02x}{:02x}{:02x};", h[0], h[1], h[2]));
            }
            open.push_str(&format!("<span style=\"{css}\">"));
            close.insert_str(0, "</span>");
        }
        o.push_str(&open);
        o.push_str(&esc(&s.text));
        o.push_str(&close);
    }
    o
}

fn heading_id(text: &str) -> String {
    let s = slug(text);
    if s.is_empty() { "h".to_string() } else { s }
}

/// nav.xhtml (ToC EPUB 3): grupos como `<li>` con sub-lista; capítulos como enlaces.
fn epub_nav_xhtml(meta: &BookMeta, chapters: &[Chapter]) -> String {
    let mut items = String::new();
    let mut cur_group = String::new();
    let mut group_open = false;
    for (i, ch) in chapters.iter().enumerate() {
        let g = ch.group_label.trim();
        if !g.is_empty() && g != cur_group {
            if group_open {
                items.push_str("</ol></li>\n");
            }
            cur_group = g.to_string();
            items.push_str(&format!("<li><span>{}</span><ol>\n", esc(g)));
            group_open = true;
        }
        items.push_str(&format!(
            "<li><a href=\"{file}\">{title}</a></li>\n",
            file = chapter_file(i),
            title = esc(&ch.title),
        ));
    }
    if group_open {
        items.push_str("</ol></li>\n");
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" xml:lang=\"{lang}\">\n<head><meta charset=\"utf-8\"/><title>Índice</title></head>\n<body>\n<nav epub:type=\"toc\" id=\"toc\">\n<h1>{title}</h1>\n<ol>\n{items}</ol>\n</nav>\n</body>\n</html>\n",
        lang = esc(&meta.language),
        title = esc(&meta.title),
        items = items,
    )
}

/// Página de portada: la imagen a pantalla completa (contain, sin recorte).
fn epub_cover_xhtml(cover: &Cover) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\">\n<head>\n<meta charset=\"utf-8\"/>\n<title>Portada</title>\n<style>html,body{{margin:0;padding:0;height:100%;}} .c{{display:block;width:100%;height:100%;object-fit:contain;}}</style>\n</head>\n<body>\n<img class=\"c\" src=\"cover.{ext}\" alt=\"Portada\"/>\n</body>\n</html>\n",
        ext = cover.ext(),
    )
}

/// content.opf: metadatos + manifest (todos los recursos) + spine (orden de lectura).
fn epub_opf(meta: &BookMeta, n_chapters: usize) -> String {
    let mut metadata_extra = String::new();
    let mut manifest = String::from(
        "<item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n<item id=\"css\" href=\"styles.css\" media-type=\"text/css\"/>\n",
    );
    let mut spine = String::new();
    // Portada: va primera en el spine; el item-imagen lleva properties="cover-image"
    // (EPUB 3) + un <meta name="cover"> para lectores EPUB 2.
    if let Some(cover) = &meta.cover {
        metadata_extra.push_str("<meta name=\"cover\" content=\"cover-image\"/>\n");
        manifest.push_str(&format!(
            "<item id=\"cover-image\" href=\"cover.{ext}\" media-type=\"{mime}\" properties=\"cover-image\"/>\n<item id=\"cover\" href=\"cover.xhtml\" media-type=\"application/xhtml+xml\"/>\n",
            ext = cover.ext(),
            mime = esc(&cover.mime),
        ));
        spine.push_str("<itemref idref=\"cover\"/>\n");
    }
    for i in 0..n_chapters {
        let id = format!("ch{:03}", i + 1);
        manifest.push_str(&format!("<item id=\"{id}\" href=\"{f}\" media-type=\"application/xhtml+xml\"/>\n", id = id, f = chapter_file(i)));
        spine.push_str(&format!("<itemref idref=\"{id}\"/>\n", id = id));
    }
    // `modified` es obligatorio en EPUB 3; sin reloj en build usamos un valor fijo.
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"book-id\">\n<metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n<dc:identifier id=\"book-id\">{id}</dc:identifier>\n<dc:title>{title}</dc:title>\n<dc:creator>{author}</dc:creator>\n<dc:language>{lang}</dc:language>\n<meta property=\"dcterms:modified\">2026-01-01T00:00:00Z</meta>\n{extra}</metadata>\n<manifest>\n{manifest}</manifest>\n<spine>\n{spine}</spine>\n</package>\n",
        id = esc(&meta.ident()),
        title = esc(&meta.title),
        author = esc(&meta.author),
        lang = esc(&meta.language),
        extra = metadata_extra,
        manifest = manifest,
        spine = spine,
    )
}

// ===================== DOCX (Office Open XML, WordprocessingML) =====================

/// Exporta el libro a `.docx` (Word). Párrafos con estilos `Heading1`/`Heading2`/`Title`
/// y runs con bold/italic/underline/strike. Bytes del archivo listos para escribir.
pub fn export_docx(meta: &BookMeta, chapters: &[Chapter]) -> Result<Vec<u8>, String> {
    let blocks = book_blocks(chapters);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let deflate = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    add(&mut zip, deflate, "[Content_Types].xml", DOCX_CONTENT_TYPES)?;
    add(&mut zip, deflate, "_rels/.rels", DOCX_ROOT_RELS)?;
    add(&mut zip, deflate, "word/_rels/document.xml.rels", DOCX_DOC_RELS)?;
    add(&mut zip, deflate, "word/styles.xml", DOCX_STYLES)?;
    add(&mut zip, deflate, "docProps/core.xml", &docx_core(meta))?;
    add(&mut zip, deflate, "word/document.xml", &docx_document(meta, &blocks))?;

    let cur = zip.finish().map_err(z)?;
    Ok(cur.into_inner())
}

const DOCX_CONTENT_TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
  <Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
  <Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>
</Types>
"#;

const DOCX_ROOT_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>
</Relationships>
"#;

const DOCX_DOC_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>
"#;

const DOCX_STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
  <w:style w:type="paragraph" w:styleId="Title"><w:name w:val="Title"/><w:pPr><w:jc w:val="center"/></w:pPr><w:rPr><w:b/><w:sz w:val="48"/></w:rPr></w:style>
  <w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:pPr><w:jc w:val="center"/><w:spacing w:before="240" w:after="120"/></w:pPr><w:rPr><w:b/><w:sz w:val="36"/></w:rPr></w:style>
  <w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:pPr><w:jc w:val="center"/><w:spacing w:before="200" w:after="100"/></w:pPr><w:rPr><w:b/><w:sz w:val="28"/></w:rPr></w:style>
  <w:style w:type="paragraph" w:styleId="Scene"><w:name w:val="Scene"/><w:pPr><w:jc w:val="center"/><w:spacing w:before="120" w:after="120"/></w:pPr></w:style>
</w:styles>
"#;

fn docx_core(meta: &BookMeta) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n<dc:title>{title}</dc:title>\n<dc:creator>{author}</dc:creator>\n<dc:language>{lang}</dc:language>\n</cp:coreProperties>\n",
        title = esc(&meta.title),
        author = esc(&meta.author),
        lang = esc(&meta.language),
    )
}

fn docx_document(meta: &BookMeta, blocks: &[Vec<Block>]) -> String {
    let _ = meta;
    let mut body = String::new();
    for chap in blocks {
        for b in chap {
            match b {
                Block::Heading { level, text } => {
                    let style = match *level {
                        1 => "Heading1",
                        2 => "Heading2",
                        3 => "Heading3",
                        _ => "Heading4",
                    };
                    body.push_str(&format!(
                        "<w:p><w:pPr><w:pStyle w:val=\"{style}\"/></w:pPr><w:r><w:t xml:space=\"preserve\">{t}</w:t></w:r></w:p>\n",
                        style = style,
                        t = esc(text),
                    ));
                }
                Block::Scene => {
                    body.push_str("<w:p><w:pPr><w:pStyle w:val=\"Scene\"/></w:pPr><w:r><w:t>* * *</w:t></w:r></w:p>\n");
                }
                Block::PageBreak => {
                    body.push_str("<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>\n");
                }
                Block::Para(spans) => {
                    body.push_str("<w:p>");
                    for s in spans {
                        body.push_str(&docx_run(s));
                    }
                    body.push_str("</w:p>\n");
                }
            }
        }
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\n<w:body>\n{body}<w:sectPr/>\n</w:body>\n</w:document>\n",
        body = body,
    )
}

fn docx_run(s: &Span) -> String {
    let mut rpr = String::new();
    if s.style.bold {
        rpr.push_str("<w:b/>");
    }
    if s.style.italic {
        rpr.push_str("<w:i/>");
    }
    if s.style.underline {
        rpr.push_str("<w:u w:val=\"single\"/>");
    }
    if s.style.strike {
        rpr.push_str("<w:strike/>");
    }
    match s.style.script {
        crate::engine::ScriptPos::Super => rpr.push_str("<w:vertAlign w:val=\"superscript\"/>"),
        crate::engine::ScriptPos::Sub => rpr.push_str("<w:vertAlign w:val=\"subscript\"/>"),
        crate::engine::ScriptPos::Normal => {}
    }
    if let Some(c) = s.style.color {
        rpr.push_str(&format!("<w:color w:val=\"{:02X}{:02X}{:02X}\"/>", c[0], c[1], c[2]));
    }
    if let Some(h) = s.style.highlight {
        // DOCX no acepta RGB en highlight: shading (fill) sí conserva el color exacto.
        rpr.push_str(&format!("<w:shd w:val=\"clear\" w:fill=\"{:02X}{:02X}{:02X}\"/>", h[0], h[1], h[2]));
    }
    let rpr = if rpr.is_empty() { String::new() } else { format!("<w:rPr>{}</w:rPr>", rpr) };
    format!("<w:r>{rpr}<w:t xml:space=\"preserve\">{t}</w:t></w:r>", rpr = rpr, t = esc(&s.text))
}

// ---- ZIP helpers ----

fn add(zip: &mut ZipWriter<Cursor<Vec<u8>>>, opts: SimpleFileOptions, name: &str, data: &str) -> Result<(), String> {
    zip.start_file(name, opts).map_err(z)?;
    zip.write_all(data.as_bytes()).map_err(zio)?;
    Ok(())
}

fn z(e: zip::result::ZipError) -> String {
    format!("zip: {e}")
}

fn zio(e: std::io::Error) -> String {
    format!("zip write: {e}")
}
