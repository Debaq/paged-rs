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
    /// Asunto/categoría del libro (mapea a `dc:subject`). Vacío = se omite.
    pub subject: String,
    /// Palabras clave (mapean a `cp:keywords`/`meta:keyword`/`dc:subject`). Vacío = se omite.
    pub keywords: Vec<String>,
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

/// Una línea del rótulo de apertura de capítulo ("Capítulo", "Uno"…). Reusa el estilo de
/// los `LabelElement` del `OpeningConfig` pero ya con el texto resuelto por capítulo.
struct LabelLine {
    text: String,
    size_px: f32,
    italic: bool,
    small_caps: bool,
    /// 0 = izquierda, 1 = centro, 2 = derecha.
    align: u8,
}

/// Un bloque de contenido de un capítulo.
enum Block {
    /// Encabezado: `level` 1 = grupo/parte, 2 = capítulo (1 si no hay grupo).
    Heading { level: u8, text: String },
    /// Rótulo de apertura (líneas "Capítulo N") JUSTO antes del título del capítulo.
    OpeningLabel(Vec<LabelLine>),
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
fn body_blocks(ch: &Chapter, smart_quotes: bool) -> Vec<Block> {
    let mut out = Vec::new();
    let mut para: Vec<Span> = Vec::new();
    // Comillas tipográficas por idioma del capítulo (mismo `smartify` que el motor, por run).
    let q = crate::hyphen::DocLang::from_code(&ch.lang).quotes();
    let sq = |s: &str| -> String {
        if smart_quotes {
            crate::engine::smartify(s, q)
        } else {
            s.to_string()
        }
    };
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
            para.push(Span { text: sq(p), style: RunStyle::default() });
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
                        para.push(Span { text: sq(head), style: run.style });
                    }
                    flush(&mut para, &mut out);
                    rest = &tail[2..];
                }
                None => {
                    if !rest.is_empty() {
                        para.push(Span { text: sq(rest), style: run.style });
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
fn book_blocks(chapters: &[Chapter], smart_quotes: bool, opening: Option<&crate::opening::OpeningConfig>) -> Vec<Vec<Block>> {
    let grouped = chapters.iter().any(|c| !c.group_label.trim().is_empty());
    let mut cur_group = String::new();
    let mut per_chapter = Vec::with_capacity(chapters.len());
    for (idx, ch) in chapters.iter().enumerate() {
        let q = crate::hyphen::DocLang::from_code(&ch.lang).quotes();
        let sq = |s: &str| if smart_quotes { crate::engine::smartify(s, q) } else { s.to_string() };
        let mut blocks = Vec::new();
        let g = ch.group_label.trim();
        if !g.is_empty() && g != cur_group {
            cur_group = g.to_string();
            blocks.push(Block::Heading { level: 1, text: sq(g) });
        }
        // Rótulo de apertura JUSTO antes del título del capítulo.
        if let Some(op) = opening {
            let lines = opening_label_lines(op, ch, idx);
            if !lines.is_empty() {
                blocks.push(Block::OpeningLabel(lines));
            }
        }
        let chapter_level = if grouped { 2 } else { 1 };
        blocks.push(Block::Heading { level: chapter_level, text: sq(&ch.title) });
        blocks.extend(body_blocks(ch, smart_quotes));
        per_chapter.push(blocks);
    }
    per_chapter
}

/// Líneas del rótulo de apertura de un capítulo (las del `OpeningConfig`, resueltas con el
/// número del capítulo). Omite `Name`/`Inline` (el título ya es el `Heading` → no duplicar)
/// y los `Rule` vacíos (filete decorativo sin equivalente en reflujo). Número de capítulo =
/// `opening_number` o, si falta, la posición 1-based (igual que el render del PDF).
fn opening_label_lines(op: &crate::opening::OpeningConfig, ch: &Chapter, idx: usize) -> Vec<LabelLine> {
    use crate::opening::{Align, ElemKind, ElemStyle};
    if !op.enabled {
        return Vec::new();
    }
    let number = ch.opening_number.map(|n| n.max(0) as usize).unwrap_or(idx + 1);
    let lang = crate::hyphen::DocLang::from_code(&ch.lang);
    let mut lines = Vec::new();
    for el in &op.elements {
        if matches!(el.kind, ElemKind::Name | ElemKind::Inline) {
            continue;
        }
        let text = crate::opening::element_text(el, number, &ch.title, lang, ch.opening_unnumbered);
        if text.trim().is_empty() {
            continue;
        }
        lines.push(LabelLine {
            text,
            size_px: el.font_size,
            italic: el.style == ElemStyle::Italic,
            small_caps: el.style == ElemStyle::SmallCaps,
            align: match el.align {
                Align::Left => 0,
                Align::Center => 1,
                Align::Right => 2,
            },
        });
    }
    lines
}

/// Código de idioma normalizado (BCP-47 corto) para atributos `lang`/`w:lang`/
/// `style:language`. Tolerante a nombres nativos vía `DocLang::from_code`.
fn lang_code(lang: &str) -> &'static str {
    match crate::hyphen::DocLang::from_code(lang) {
        crate::hyphen::DocLang::Es => "es",
        crate::hyphen::DocLang::En => "en",
        crate::hyphen::DocLang::Fr => "fr",
        crate::hyphen::DocLang::De => "de",
        crate::hyphen::DocLang::It => "it",
        crate::hyphen::DocLang::Pt => "pt",
    }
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

/// Exporta el libro a EPUB 3 reflowable con el estilo por defecto. Para cablear fuente
/// embebida + flujo desde un `DocStyle`, usa [`export_epub_styled`].
pub fn export_epub(meta: &BookMeta, chapters: &[Chapter]) -> Result<Vec<u8>, String> {
    export_epub_styled(meta, chapters, &DocStyle::default())
}

/// Exporta a EPUB 3 respetando `style`: fuente EMBEBIDA (`@font-face`, faces en plano),
/// flujo (justificado/sangría/interlineado/separación), guionado e idioma por capítulo.
/// La geometría de hoja NO aplica (el lector recompone); sí la tipografía del cuerpo.
pub fn export_epub_styled(meta: &BookMeta, chapters: &[Chapter], style: &DocStyle) -> Result<Vec<u8>, String> {
    export_epub_book(meta, chapters, &[], None, style)
}

/// Como [`export_epub_styled`] pero con `specials` (front/back matter) y `opening` (rótulo de
/// apertura de capítulo). Cada `SpecialPage` con texto se vuelca como un xhtml propio en el
/// orden de lectura. Mismo criterio de posición que [`export_docx_book`].
pub fn export_epub_book(meta: &BookMeta, chapters: &[Chapter], specials: &[crate::special::SpecialPage], opening: Option<&crate::opening::OpeningConfig>, style: &DocStyle) -> Result<Vec<u8>, String> {
    let blocks = book_blocks(chapters, style.smart_quotes, opening);
    let faces = style.embed.as_ref().map(odt_faces).unwrap_or_default();
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflate = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    // mimetype: PRIMERO y SIN comprimir (requisito OCF).
    zip.start_file("mimetype", stored).map_err(z)?;
    zip.write_all(b"application/epub+zip").map_err(zio)?;

    add(&mut zip, deflate, "META-INF/container.xml", CONTAINER_XML)?;
    add(&mut zip, deflate, "OEBPS/styles.css", &epub_css(style, &faces))?;

    // Fuente embebida: las 4 faces EN PLANO (ya comprimidas → Stored) bajo OEBPS/fonts/.
    for f in &faces {
        zip.start_file(format!("OEBPS/fonts/{}", f.file), stored).map_err(z)?;
        zip.write_all(&f.data).map_err(zio)?;
    }

    // Orden de lectura (spine): (id, file). Se escribe cada xhtml aquí.
    let mut spine: Vec<(String, String)> = Vec::new();
    let n = blocks.len();
    let mut matter_i = 0usize;

    // Portada (opcional): la imagen (ya comprimida → Stored) + su página xhtml, primera.
    if let Some(cover) = &meta.cover {
        let img_name = format!("OEBPS/cover.{}", cover.ext());
        zip.start_file(&img_name, stored).map_err(z)?;
        zip.write_all(&cover.bytes).map_err(zio)?;
        add(&mut zip, deflate, "OEBPS/cover.xhtml", &epub_cover_xhtml(cover))?;
        spine.push(("cover".to_string(), "cover.xhtml".to_string()));
    }

    // Front matter (before_chapter == 0): cada special con texto, su propio xhtml.
    for sp in specials.iter().filter(|s| s.before_chapter == 0) {
        if let Some(xhtml) = epub_special_xhtml(sp, style) {
            matter_i += 1;
            let file = format!("matter{:03}.xhtml", matter_i);
            add(&mut zip, deflate, &format!("OEBPS/{}", file), &xhtml)?;
            spine.push((format!("matter{}", matter_i), file));
        }
    }

    // Capítulos (con specials intercalados antes del capítulo k≥1).
    for (i, chap) in blocks.iter().enumerate() {
        if i >= 1 {
            for sp in specials.iter().filter(|s| s.before_chapter == i) {
                if let Some(xhtml) = epub_special_xhtml(sp, style) {
                    matter_i += 1;
                    let file = format!("matter{:03}.xhtml", matter_i);
                    add(&mut zip, deflate, &format!("OEBPS/{}", file), &xhtml)?;
                    spine.push((format!("matter{}", matter_i), file));
                }
            }
        }
        let lang = lang_code(&chapters[i].lang);
        add(&mut zip, deflate, &format!("OEBPS/{}", chapter_file(i)), &epub_chapter_xhtml(meta, chap, lang, style.body_px))?;
        spine.push((format!("ch{:03}", i + 1), chapter_file(i)));
    }

    // Back matter (before_chapter >= n).
    for sp in specials.iter().filter(|s| s.before_chapter >= n) {
        if let Some(xhtml) = epub_special_xhtml(sp, style) {
            matter_i += 1;
            let file = format!("matter{:03}.xhtml", matter_i);
            add(&mut zip, deflate, &format!("OEBPS/{}", file), &xhtml)?;
            spine.push((format!("matter{}", matter_i), file));
        }
    }

    add(&mut zip, deflate, "OEBPS/nav.xhtml", &epub_nav_xhtml(meta, chapters))?;
    add(&mut zip, deflate, "OEBPS/content.opf", &epub_opf(meta, &spine, &faces))?;

    let cur = zip.finish().map_err(z)?;
    Ok(cur.into_inner())
}

/// Una página especial → xhtml EPUB (front/back matter). `None` si no hay texto.
fn epub_special_xhtml(sp: &crate::special::SpecialPage, style: &DocStyle) -> Option<String> {
    use crate::opening::{Align, ElemKind, ElemStyle};
    let q = crate::hyphen::DocLang::from_code(&sp.lang).quotes();
    let body_px = if style.body_px > 0.0 { style.body_px } else { 18.0 };
    let mut body = String::new();
    let mut any = false;
    for el in &sp.elements {
        if el.kind == ElemKind::Rule && el.text.trim().is_empty() {
            body.push_str("<hr class=\"scene\"/>\n");
            any = true;
            continue;
        }
        if el.text.trim().is_empty() {
            continue;
        }
        let txt = if style.smart_quotes { crate::engine::smartify(&el.text, q) } else { el.text.clone() };
        let align = match el.align {
            Align::Left => "left",
            Align::Center => "center",
            Align::Right => "right",
        };
        let mut css = format!("text-align:{align};font-size:{em:.2}em;text-indent:0;", align = align, em = el.font_size / body_px);
        match el.style {
            ElemStyle::Italic => css.push_str("font-style:italic;"),
            ElemStyle::SmallCaps => css.push_str("font-variant:small-caps;"),
            ElemStyle::Normal => {}
        }
        body.push_str(&format!("<p style=\"{css}\">{t}</p>\n", css = css, t = esc(&txt)));
        any = true;
    }
    if !any {
        return None;
    }
    let lang = lang_code(&sp.lang);
    Some(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xml:lang=\"{lang}\" lang=\"{lang}\">\n<head>\n<meta charset=\"utf-8\"/>\n<title>·</title>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"styles.css\"/>\n</head>\n<body>\n{body}</body>\n</html>\n",
        lang = lang, body = body,
    ))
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

/// CSS del EPUB derivado del `DocStyle`: `@font-face` (fuente embebida), familia del cuerpo,
/// interlineado, sangría de 1ª línea (em), separación de párrafo (em), justificado,
/// guionado y viudas/huérfanas. Antes era un CSS fijo; ahora respeta la tipografía pedida.
fn epub_css(s: &DocStyle, faces: &[OdtFace]) -> String {
    let mut css = String::new();
    // @font-face por cada face embebida (peso/estilo) → el lector usa la letra real.
    if !s.font_family.trim().is_empty() && !faces.is_empty() {
        for f in faces {
            css.push_str(&format!(
                "@font-face {{ font-family: \"{fam}\"; font-weight: {w}; font-style: {st}; src: url(\"fonts/{file}\"); }}\n",
                fam = s.font_family, w = f.weight, st = f.fstyle, file = f.file,
            ));
        }
    }
    // Familia + tamaño + interlineado del cuerpo. La familia embebida primero, con respaldo serif.
    let family = if s.font_family.trim().is_empty() {
        "serif".to_string()
    } else {
        format!("\"{}\", serif", s.font_family)
    };
    let line = format!("{:.3}", s.line_ratio.max(0.1));
    css.push_str(&format!(
        "body {{ margin: 1em; font-family: {family}; font-size: {size}pt; line-height: {line}; }}\n",
        family = family, size = (s.body_px * 0.75).round() as i64, line = line,
    ));
    css.push_str("h1 { font-size: 1.6em; margin: 1.2em 0 0.6em; text-align: center; }\n");
    css.push_str("h2 { font-size: 1.3em; margin: 1em 0 0.5em; text-align: center; }\n");
    css.push_str("h3 { font-size: 1.1em; margin: 0.8em 0 0.4em; }\n");
    css.push_str("h4 { font-size: 1.0em; margin: 0.6em 0 0.3em; }\n");
    // Párrafo: justificado (o no), sangría 1ª línea en em, separación en em, viudas/huérfanas.
    let align = if s.justify { "justify" } else { "left" };
    let indent_em = if s.body_px > 0.0 { s.first_line_indent_px / s.body_px } else { 0.0 };
    let after_em = if s.body_px > 0.0 { s.para_after_px / s.body_px } else { 0.0 };
    let hyphens = if s.hyphenate {
        "hyphens: auto; -webkit-hyphens: auto; -epub-hyphens: auto;"
    } else {
        ""
    };
    css.push_str(&format!(
        "p {{ margin: 0 0 {after:.3}em; text-indent: {indent:.3}em; text-align: {align}; orphans: 2; widows: 2; {hyphens} }}\n",
        after = after_em, indent = indent_em, align = align, hyphens = hyphens,
    ));
    css.push_str("p.first { text-indent: 0; }\n");
    css.push_str("hr.scene { border: 0; text-align: center; margin: 1em 0; }\n");
    css.push_str("hr.scene::after { content: \"* * *\"; }\n");
    css.push_str(".page-break { page-break-before: always; break-before: page; }\n");
    css
}

fn epub_chapter_xhtml(meta: &BookMeta, blocks: &[Block], lang: &str, body_px: f32) -> String {
    let bpx = if body_px > 0.0 { body_px } else { 18.0 };
    let mut body = String::new();
    let mut first_para = true;
    for b in blocks {
        match b {
            Block::Heading { level, text } => {
                body.push_str(&format!("<h{0} id=\"{1}\">{2}</h{0}>\n", level, heading_id(text), esc(text)));
                first_para = true;
            }
            Block::OpeningLabel(lines) => {
                // Rótulo de apertura: párrafos con estilo inline (em relativo al cuerpo).
                for ln in lines {
                    let align = match ln.align {
                        0 => "left",
                        1 => "center",
                        _ => "right",
                    };
                    let mut css = format!("text-align:{align};font-size:{em:.2}em;text-indent:0;margin:0.2em 0;", align = align, em = ln.size_px / bpx);
                    if ln.italic {
                        css.push_str("font-style:italic;");
                    }
                    if ln.small_caps {
                        css.push_str("font-variant:small-caps;");
                    }
                    body.push_str(&format!("<p style=\"{css}\">{t}</p>\n", css = css, t = esc(&ln.text)));
                }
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
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xml:lang=\"{lang}\" lang=\"{lang}\">\n<head>\n<meta charset=\"utf-8\"/>\n<title>{title}</title>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"styles.css\"/>\n</head>\n<body>\n{body}</body>\n</html>\n",
        lang = esc(lang),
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

/// content.opf: metadatos + manifest (todos los recursos) + spine en orden de lectura
/// (lista `(id, file)` ya construida por el caller: portada + matter + capítulos).
fn epub_opf(meta: &BookMeta, spine_docs: &[(String, String)], faces: &[OdtFace]) -> String {
    let mut metadata_extra = String::new();
    // Asunto + keywords (dc:subject por keyword, como hacen los EPUB).
    if !meta.subject.trim().is_empty() {
        metadata_extra.push_str(&format!("<dc:subject>{}</dc:subject>\n", esc(&meta.subject)));
    }
    for k in &meta.keywords {
        if !k.trim().is_empty() {
            metadata_extra.push_str(&format!("<dc:subject>{}</dc:subject>\n", esc(k)));
        }
    }
    let mut manifest = String::from(
        "<item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n<item id=\"css\" href=\"styles.css\" media-type=\"text/css\"/>\n",
    );
    // Fuentes embebidas en el manifest (EPUB exige declarar todo recurso).
    for (i, f) in faces.iter().enumerate() {
        manifest.push_str(&format!(
            "<item id=\"font{n}\" href=\"fonts/{file}\" media-type=\"application/vnd.ms-opentype\"/>\n",
            n = i + 1, file = f.file,
        ));
    }
    // Imagen de portada: item con `properties="cover-image"` (EPUB 3) + `<meta name="cover">`
    // (EPUB 2). El documento `cover.xhtml` va aparte, en `spine_docs`.
    if let Some(cover) = &meta.cover {
        metadata_extra.push_str("<meta name=\"cover\" content=\"cover-image\"/>\n");
        manifest.push_str(&format!(
            "<item id=\"cover-image\" href=\"cover.{ext}\" media-type=\"{mime}\" properties=\"cover-image\"/>\n",
            ext = cover.ext(),
            mime = esc(&cover.mime),
        ));
    }
    // Cada documento del spine (portada, matter, capítulos) en orden de lectura.
    let mut spine = String::new();
    for (id, file) in spine_docs {
        manifest.push_str(&format!("<item id=\"{id}\" href=\"{f}\" media-type=\"application/xhtml+xml\"/>\n", id = id, f = file));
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

/// Estilo de documento para DOCX: hoja, márgenes y tipografía base. A diferencia de
/// EPUB (puro reflow sin geometría), Word SÍ tiene tamaño de hoja, márgenes y fuente por
/// defecto, así que aquí los cableamos para que el `.docx` se parezca al PDF y no salga
/// "solo texto". Unidades de ENTRADA en px@96 (igual que el motor); se convierten a
/// twips (1/1440") y half-points internamente. Constrúyelo con [`DocStyle::from_page`]
/// desde el `PageConfig` real, o usa `Default` (libro 6×9").
pub struct DocStyle {
    pub page_w_px: f32,
    pub page_h_px: f32,
    pub margin_top_px: f32,
    pub margin_bottom_px: f32,
    /// Margen del lomo (interior) y de corte (exterior). Si `mirror`, Word los ESPEJA
    /// por paridad (interior siempre hacia el lomo).
    pub margin_inner_px: f32,
    pub margin_outer_px: f32,
    pub mirror: bool,
    /// Nombre de familia (ej. "Amazon Endure") para `w:rFonts`. Vacío → default de Word.
    pub font_family: String,
    /// Cuerpo de texto en px@96 (el `font_size` del motor). Los títulos escalan de aquí.
    pub body_px: f32,
    /// Si está, EMBEBE las 4 faces en el `.docx` (paridad con el PDF): sin esto Word
    /// sustituye la fuente cuando no está instalada y "no se ve". El nombre debe casar
    /// con `font_family`.
    pub embed: Option<crate::engine::FontCatalog>,
    // ---- Flujo del cuerpo (lo que hace que parezca libro y no texto plano) ----
    /// Justificado a ambos lados (`jc=both`). Default editorial: true.
    pub justify: bool,
    /// Sangría de primera línea de párrafo, en px@96 (el `paragraph_indent` del motor).
    /// 0 = sin sangría. El PRIMER párrafo tras un título/escena nunca sangra (convención).
    pub first_line_indent_px: f32,
    /// Separación DESPUÉS de cada párrafo, en px@96 (`para_spacing_em × font_size`).
    pub para_after_px: f32,
    /// Interlineado como múltiplo (`line_height / font_size`). 1.0 = sencillo.
    pub line_ratio: f32,
    /// Folio: número de página en el pie (centrado). El reflujo no replica los folios
    /// decorados/laterales del PDF, pero sí el número de página nativo. Default: true.
    pub page_numbers: bool,
    /// Guionado automático por idioma (Word/LO lo aplican con el `lang` del documento).
    pub hyphenate: bool,
    /// Comillas tipográficas: convierte `" '` a las del idioma de cada capítulo (`smartify`).
    pub smart_quotes: bool,
    /// Genera un índice navegable (campo TOC en DOCX / `text:table-of-content` en ODT /
    /// `nav.xhtml` en EPUB). Se omite con <2 capítulos. Default: true.
    pub toc: bool,
    /// Encabezado corriente (running head): verso = autor, recto = título del libro, al
    /// borde exterior. Solo DOCX/ODT (EPUB no tiene páginas). Default: true.
    pub running_heads: bool,
    /// Folio al borde EXTERIOR por paridad (recto a la derecha, verso a la izquierda) en
    /// vez de centrado. Requiere `page_numbers`. Default: true.
    pub folio_outer: bool,
    /// Front matter con folio ROMANO (i, ii, iii…) y reinicio a 1 ARÁBIGO al empezar los
    /// capítulos (convención editorial). Crea una sección extra. Default: true.
    pub folio_roman_front: bool,
}

impl Default for DocStyle {
    /// Libro de bolsillo 6×9" @96dpi (576×864 px), márgenes editoriales, cuerpo 18px.
    fn default() -> Self {
        DocStyle {
            page_w_px: 576.0,
            page_h_px: 864.0,
            margin_top_px: 72.0,
            margin_bottom_px: 72.0,
            margin_inner_px: 90.0,
            margin_outer_px: 72.0,
            mirror: true,
            font_family: String::new(),
            body_px: 18.0,
            embed: None,
            justify: true,
            first_line_indent_px: 21.6, // ~1.2em de 18px
            para_after_px: 0.0,
            line_ratio: 26.0 / 18.0,
            page_numbers: true,
            hyphenate: true,
            smart_quotes: true,
            toc: true,
            running_heads: true,
            folio_outer: true,
            folio_roman_front: true,
        }
    }
}

impl DocStyle {
    /// Deriva la geometría del `PageConfig` real (la misma hoja que renderiza el PDF) y
    /// el nombre de familia (ej. `ts.family()`). El espejo se activa si hay overrides
    /// inner/outer (encuadernado). Sin `embed` por defecto: encadénalo con [`with_embed`].
    pub fn from_page(page: &crate::layout::PageConfig, font_family: impl Into<String>) -> Self {
        let m = &page.margins;
        DocStyle {
            page_w_px: page.width,
            page_h_px: page.height,
            margin_top_px: m.top.unwrap_or(page.margin),
            margin_bottom_px: m.bottom.unwrap_or(page.margin),
            margin_inner_px: m.inner.unwrap_or(page.margin),
            margin_outer_px: m.outer.unwrap_or(page.margin),
            mirror: m.inner.is_some() || m.outer.is_some(),
            font_family: font_family.into(),
            body_px: page.font_size,
            embed: None,
            justify: true,
            first_line_indent_px: 0.0, // lo fija el caller con `with_flow` (vive en RenderOpts)
            para_after_px: 0.0,
            line_ratio: if page.font_size > 0.0 { page.line_height / page.font_size } else { 1.0 },
            page_numbers: true,
            hyphenate: true,
            smart_quotes: true,
            toc: true,
            running_heads: true,
            folio_outer: true,
            folio_roman_front: true,
        }
    }

    /// Marca las 4 faces para EMBEBER (paridad con el PDF).
    pub fn with_embed(mut self, catalog: crate::engine::FontCatalog) -> Self {
        self.embed = Some(catalog);
        self
    }

    /// Activa/desactiva el folio (número de página en el pie). Default activo.
    pub fn with_page_numbers(mut self, on: bool) -> Self {
        self.page_numbers = on;
        self
    }

    /// Funciones de texto: guionado automático y comillas tipográficas (vienen de
    /// `RenderOpts.hyphenate`/`smart_quotes`). El idioma sale de cada `Chapter.lang`.
    pub fn with_text_features(mut self, hyphenate: bool, smart_quotes: bool) -> Self {
        self.hyphenate = hyphenate;
        self.smart_quotes = smart_quotes;
        self
    }

    /// Activa/desactiva el índice navegable. Default activo.
    pub fn with_toc(mut self, on: bool) -> Self {
        self.toc = on;
        self
    }

    /// Encabezado corriente (verso=autor / recto=título). Default activo.
    pub fn with_running_heads(mut self, on: bool) -> Self {
        self.running_heads = on;
        self
    }

    /// Folio romano en el front matter + reinicio a árabe en los capítulos. Default activo.
    pub fn with_roman_front(mut self, on: bool) -> Self {
        self.folio_roman_front = on;
        self
    }

    /// Cablea el flujo del cuerpo desde las opciones de render (que viven en `RenderOpts`,
    /// fuera de `PageConfig`): justificado, sangría de 1ª línea (px) y separación entre
    /// párrafos (px). El interlineado ya salió de `from_page`.
    pub fn with_flow(mut self, justify: bool, first_line_indent_px: f32, para_after_px: f32) -> Self {
        self.justify = justify;
        self.first_line_indent_px = first_line_indent_px;
        self.para_after_px = para_after_px;
        self
    }
}

// px@96 → twips (1/1440"): 1440/96 = 15.
fn px_twip(px: f32) -> i64 {
    (px * 15.0).round() as i64
}
// px@96 → half-points (unidad de `w:sz`): pt = px·0.75, half-pt = px·1.5.
fn px_halfpt(px: f32) -> i64 {
    (px * 1.5).round().max(2.0) as i64
}

/// Un encabezado o pie del DOCX (par/impar). Centraliza nombre de parte, rId, tipo y XML
/// para que content-types, rels, `sectPr` y el ZIP no se desincronicen.
struct HdrFtr {
    /// Nombre dentro de `word/` (p.ej. "footer1.xml").
    part: String,
    /// rId de la relación (p.ej. "rIdFtrD").
    rid: String,
    /// `default` (recto/impar con evenAndOddHeaders) o `even` (verso).
    ref_type: &'static str,
    /// true = header, false = footer (rige content-type, rel-type y la etiqueta de sectPr).
    is_header: bool,
    xml: String,
}

impl HdrFtr {
    fn footer(part: &str, rid: &str, ref_type: &'static str, xml: String) -> Self {
        HdrFtr { part: part.to_string(), rid: rid.to_string(), ref_type, is_header: false, xml }
    }
    fn header(part: &str, rid: &str, ref_type: &'static str, xml: String) -> Self {
        HdrFtr { part: part.to_string(), rid: rid.to_string(), ref_type, is_header: true, xml }
    }
    fn ct(&self) -> &'static str {
        if self.is_header {
            "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"
        } else {
            "application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml"
        }
    }
    fn rel_type(&self) -> &'static str {
        if self.is_header {
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/header"
        } else {
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer"
        }
    }
    fn sect_ref(&self) -> String {
        let tag = if self.is_header { "headerReference" } else { "footerReference" };
        format!("<w:{tag} w:type=\"{ty}\" r:id=\"{rid}\"/>", tag = tag, ty = self.ref_type, rid = self.rid)
    }
}

/// Pie con el folio (campo PAGE) alineado según `jc` (left/right/center). Hereda la fuente.
fn docx_footer_xml(jc: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:ftr xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:p><w:pPr><w:jc w:val=\"{jc}\"/></w:pPr><w:fldSimple w:instr=\" PAGE \"><w:r><w:t>1</w:t></w:r></w:fldSimple></w:p></w:ftr>\n",
        jc = jc,
    )
}

/// Encabezado corriente con `text` (título o autor) alineado según `jc`.
fn docx_header_xml(jc: &str, text: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:hdr xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:p><w:pPr><w:jc w:val=\"{jc}\"/></w:pPr><w:r><w:t xml:space=\"preserve\">{t}</w:t></w:r></w:p></w:hdr>\n",
        jc = jc, t = esc(text),
    )
}

/// Exporta el libro a `.docx` (Word) con el estilo de documento por defecto (6×9").
/// Para cablear la hoja/fuente reales usa [`export_docx_styled`].
pub fn export_docx(meta: &BookMeta, chapters: &[Chapter]) -> Result<Vec<u8>, String> {
    export_docx_styled(meta, chapters, &DocStyle::default())
}

/// Exporta a `.docx` respetando `style` (hoja, fuente, flujo, folio, running heads). Sin
/// páginas especiales: úsalo cuando solo hay capítulos. Para front/back matter usa
/// [`export_docx_book`].
pub fn export_docx_styled(meta: &BookMeta, chapters: &[Chapter], style: &DocStyle) -> Result<Vec<u8>, String> {
    export_docx_book(meta, chapters, &[], None, style)
}

/// Como [`export_docx_styled`] pero con `specials` (front/back matter: portada, créditos,
/// dedicatoria…) y `opening` (rótulo de apertura de capítulo, p.ej. "Capítulo N"). Cada
/// `SpecialPage` se ubica por `before_chapter` y sus `elements` → párrafos estilados. Las
/// imágenes de los specials NO se embeben aún (eso es Tier 3).
pub fn export_docx_book(meta: &BookMeta, chapters: &[Chapter], specials: &[crate::special::SpecialPage], opening: Option<&crate::opening::OpeningConfig>, style: &DocStyle) -> Result<Vec<u8>, String> {
    let blocks = book_blocks(chapters, style.smart_quotes, opening);
    let langs: Vec<&'static str> = chapters.iter().map(|c| lang_code(&c.lang)).collect();
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let deflate = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    // .odttf (fuente ofuscada) NO se comprime: ya viene compactada y el deflate no ayuda.
    let store = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);

    // Faces a embeber (regular/bold/italic/bold-italic), si se pidió y existen los archivos.
    let fonts = style.embed.as_ref().map(embed_faces).unwrap_or_default();
    let embed = !fonts.is_empty();
    let folio = style.page_numbers;
    let folio_outer = folio && style.folio_outer;
    let heads = style.running_heads;
    // evenAndOddHeaders: necesario en cuanto haya variante de verso (folio exterior o running head).
    let even_odd = folio_outer || heads;
    // Idioma primario del documento (para `docDefaults`/guionado). El override por capítulo
    // se aplica solo cuando difiere de este.
    let primary_lang = lang_code(&meta.language);
    let toc = style.toc && chapters.len() >= 2;

    // Encabezados/pies presentes (par/impar). recto = `default` (impar con evenAndOddHeaders),
    // verso = `even`. Folio al borde exterior: recto→derecha, verso→izquierda.
    let mut hf: Vec<HdrFtr> = Vec::new();
    if folio {
        let recto_jc = if folio_outer { "right" } else { "center" };
        hf.push(HdrFtr::footer("footer1.xml", "rIdFtrD", "default", docx_footer_xml(recto_jc)));
        if folio_outer {
            hf.push(HdrFtr::footer("footer2.xml", "rIdFtrE", "even", docx_footer_xml("left")));
        }
    }
    if heads {
        hf.push(HdrFtr::header("header1.xml", "rIdHdrD", "default", docx_header_xml("right", &meta.title)));
        hf.push(HdrFtr::header("header2.xml", "rIdHdrE", "even", docx_header_xml("left", &meta.author)));
    }

    add(&mut zip, deflate, "[Content_Types].xml", &docx_content_types(embed, &hf))?;
    add(&mut zip, deflate, "_rels/.rels", DOCX_ROOT_RELS)?;
    add(&mut zip, deflate, "word/_rels/document.xml.rels", &docx_doc_rels(embed, &hf))?;
    add(&mut zip, deflate, "word/styles.xml", &docx_styles(style, primary_lang))?;
    add(&mut zip, deflate, "word/settings.xml", &docx_settings(style, embed, toc, even_odd))?;
    add(&mut zip, deflate, "docProps/core.xml", &docx_core(meta))?;
    add(&mut zip, deflate, "word/document.xml", &docx_document(&blocks, style, &langs, primary_lang, toc, &hf, specials))?;
    for p in &hf {
        add(&mut zip, deflate, &format!("word/{}", p.part), &p.xml)?;
    }

    if !fonts.is_empty() {
        add(&mut zip, deflate, "word/fontTable.xml", &docx_font_table(&style.font_family, &fonts))?;
        add(&mut zip, deflate, "word/_rels/fontTable.xml.rels", &docx_font_rels(&fonts))?;
        for f in &fonts {
            zip.start_file(format!("word/fonts/{}", f.file), store).map_err(z)?;
            zip.write_all(&f.data).map_err(zio)?;
        }
    }

    let cur = zip.finish().map_err(z)?;
    Ok(cur.into_inner())
}

fn docx_content_types(embed: bool, hf: &[HdrFtr]) -> String {
    let font_default = if embed {
        "\n  <Default Extension=\"odttf\" ContentType=\"application/vnd.openxmlformats-officedocument.obfuscatedFont\"/>"
    } else {
        ""
    };
    let font_part = if embed {
        "\n  <Override PartName=\"/word/fontTable.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.fontTable+xml\"/>"
    } else {
        ""
    };
    // Un override por cada header/footer presente.
    let mut hf_parts = String::new();
    for p in hf {
        hf_parts.push_str(&format!("\n  <Override PartName=\"/word/{part}\" ContentType=\"{ct}\"/>", part = p.part, ct = p.ct()));
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>{font_default}
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
  <Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
  <Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/>
  <Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>{font_part}{hf_parts}
</Types>
"#
    )
}

const DOCX_ROOT_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>
</Relationships>
"#;

fn docx_doc_rels(embed: bool, hf: &[HdrFtr]) -> String {
    let font_rel = if embed {
        "\n  <Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/fontTable\" Target=\"fontTable.xml\"/>"
    } else {
        ""
    };
    // Una relación por cada header/footer (su rId casa con el `sectPr`).
    let mut hf_rels = String::new();
    for p in hf {
        hf_rels.push_str(&format!(
            "\n  <Relationship Id=\"{rid}\" Type=\"{ty}\" Target=\"{part}\"/>",
            rid = p.rid, ty = p.rel_type(), part = p.part,
        ));
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings" Target="settings.xml"/>{font_rel}{hf_rels}
</Relationships>
"#
    )
}

/// `styles.xml` con la tipografía cableada: `docDefaults` fija fuente + cuerpo + idioma (de
/// ahí heredan TODOS los párrafos/runs), y los títulos escalan del cuerpo.
fn docx_styles(s: &DocStyle, primary_lang: &str) -> String {
    // rFonts con la familia pedida (en las 3 ranuras que mira Word). Vacío → sin override.
    let rfonts = if s.font_family.trim().is_empty() {
        String::new()
    } else {
        let f = esc(&s.font_family);
        format!("<w:rFonts w:ascii=\"{f}\" w:hAnsi=\"{f}\" w:cs=\"{f}\"/>")
    };
    let body = px_halfpt(s.body_px);
    // Escala editorial: título 2.0×, H1 1.6×, H2 1.3×, H3 1.1×, H4 1.0× (todos negrita).
    let sz = |k: f32| px_halfpt(s.body_px * k);
    // pPr del cuerpo (estilo Normal): justificado + sangría 1ª línea + interlineado +
    // separación de párrafo. Es lo que convierte el "texto plano" en un cuerpo de libro.
    let jc = if s.justify { "<w:jc w:val=\"both\"/>" } else { "<w:jc w:val=\"left\"/>" };
    let ind = if s.first_line_indent_px > 0.5 {
        format!("<w:ind w:firstLine=\"{}\"/>", px_twip(s.first_line_indent_px))
    } else {
        String::new()
    };
    // lineRule=auto → `w:line` en 240avos (240 = sencillo). after en twips.
    let line = (s.line_ratio.max(0.1) * 240.0).round() as i64;
    // Viudas/huérfanas: control activo en el cuerpo (evita líneas sueltas al cambiar de hoja).
    let normal_ppr = format!(
        "<w:widowControl/><w:spacing w:after=\"{after}\" w:line=\"{line}\" w:lineRule=\"auto\"/>{jc}{ind}",
        after = px_twip(s.para_after_px),
    );
    let lang = esc(primary_lang);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:docDefaults><w:rPrDefault><w:rPr>{rfonts}<w:sz w:val="{body}"/><w:szCs w:val="{body}"/><w:lang w:val="{lang}"/></w:rPr></w:rPrDefault></w:docDefaults>
  <w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:pPr>{normal_ppr}</w:pPr></w:style>
  <w:style w:type="paragraph" w:styleId="Title"><w:name w:val="Title"/><w:pPr><w:jc w:val="center"/><w:spacing w:before="240" w:after="240"/></w:pPr><w:rPr>{rfonts}<w:b/><w:sz w:val="{t}"/></w:rPr></w:style>
  <w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:pPr><w:jc w:val="center"/><w:spacing w:before="240" w:after="120"/><w:keepNext/></w:pPr><w:rPr>{rfonts}<w:b/><w:sz w:val="{h1}"/></w:rPr></w:style>
  <w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:pPr><w:jc w:val="center"/><w:spacing w:before="200" w:after="100"/><w:keepNext/></w:pPr><w:rPr>{rfonts}<w:b/><w:sz w:val="{h2}"/></w:rPr></w:style>
  <w:style w:type="paragraph" w:styleId="Heading3"><w:name w:val="heading 3"/><w:pPr><w:spacing w:before="160" w:after="80"/><w:keepNext/></w:pPr><w:rPr>{rfonts}<w:b/><w:sz w:val="{h3}"/></w:rPr></w:style>
  <w:style w:type="paragraph" w:styleId="Heading4"><w:name w:val="heading 4"/><w:pPr><w:spacing w:before="120" w:after="60"/><w:keepNext/></w:pPr><w:rPr>{rfonts}<w:b/><w:sz w:val="{h4}"/></w:rPr></w:style>
  <w:style w:type="paragraph" w:styleId="Scene"><w:name w:val="Scene"/><w:pPr><w:jc w:val="center"/><w:spacing w:before="120" w:after="120"/></w:pPr></w:style>
</w:styles>
"#,
        t = sz(2.0),
        h1 = sz(1.6),
        h2 = sz(1.3),
        h3 = sz(1.1),
        h4 = body,
    )
}

/// `settings.xml`: espejo de márgenes, flags de fuente embebida, guionado automático y, si
/// hay índice, `updateFields` (Word/LO recalculan el campo TOC al abrir).
fn docx_settings(s: &DocStyle, embed: bool, toc: bool, even_odd: bool) -> String {
    let mut inner = String::new();
    if s.mirror {
        inner.push_str("<w:mirrorMargins/>");
    }
    // Headers/footers distintos en par e impar (verso vs recto).
    if even_odd {
        inner.push_str("<w:evenAndOddHeaders/>");
    }
    if embed {
        inner.push_str("<w:embedTrueTypeFonts/><w:embedSystemFonts/><w:saveSubsetFonts/>");
    }
    if s.hyphenate {
        inner.push_str("<w:autoHyphenation/>");
    }
    if toc {
        inner.push_str("<w:updateFields w:val=\"true\"/>");
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:settings xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">{inner}</w:settings>\n"
    )
}

fn docx_core(meta: &BookMeta) -> String {
    let subject = if meta.subject.trim().is_empty() {
        String::new()
    } else {
        format!("<dc:subject>{}</dc:subject>", esc(&meta.subject))
    };
    let keywords = if meta.keywords.is_empty() {
        String::new()
    } else {
        format!("<cp:keywords>{}</cp:keywords>", esc(&meta.keywords.join(", ")))
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n<dc:title>{title}</dc:title>\n<dc:creator>{author}</dc:creator>\n<dc:language>{lang}</dc:language>{subject}{keywords}</cp:coreProperties>\n",
        title = esc(&meta.title),
        author = esc(&meta.author),
        lang = esc(&meta.language),
        subject = subject,
        keywords = keywords,
    )
}

fn docx_document(blocks: &[Vec<Block>], style: &DocStyle, langs: &[&str], primary_lang: &str, toc: bool, hf: &[HdrFtr], specials: &[crate::special::SpecialPage]) -> String {
    let mut body = String::new();
    let has_indent = style.first_line_indent_px > 0.5;
    let n = blocks.len();
    let emit_specials = |body: &mut String, at: usize| {
        for sp in specials.iter().filter(|s| s.before_chapter == at) {
            if let Some(xml) = docx_special_xml(sp, style) {
                body.push_str(&xml);
            }
        }
    };

    // Propiedades comunes de sección (refs de header/footer + hoja + márgenes). Orden OOXML:
    // headerReference antes que footerReference.
    let mut hf_refs = String::new();
    for p in hf.iter().filter(|p| p.is_header) {
        hf_refs.push_str(&p.sect_ref());
    }
    for p in hf.iter().filter(|p| !p.is_header) {
        hf_refs.push_str(&p.sect_ref());
    }
    let sect_inner = format!(
        "{hf_refs}<w:pgSz w:w=\"{w}\" w:h=\"{h}\"/><w:pgMar w:top=\"{top}\" w:right=\"{outer}\" w:bottom=\"{bottom}\" w:left=\"{inner}\" w:header=\"720\" w:footer=\"720\" w:gutter=\"0\"/>",
        hf_refs = hf_refs,
        w = px_twip(style.page_w_px),
        h = px_twip(style.page_h_px),
        top = px_twip(style.margin_top_px),
        bottom = px_twip(style.margin_bottom_px),
        inner = px_twip(style.margin_inner_px),
        outer = px_twip(style.margin_outer_px),
    );
    // Folio fino: si hay front matter (specials bc==0 o índice) y está activo, el front va en
    // SECCIÓN aparte con folio romano; el cuerpo reinicia a 1 arábigo.
    let has_front = toc || specials.iter().any(|s| s.before_chapter == 0);
    let split = style.folio_roman_front && style.page_numbers && has_front;

    // Front matter (antes de todo): portada/título/créditos/dedicatoria.
    emit_specials(&mut body, 0);

    // Índice navegable: campo TOC (Word/LO lo rellenan al abrir, ver `updateFields`). Toma los
    // estilos `Heading1-4` que ya usan los títulos. Va tras el front matter, en hoja propia.
    if toc {
        body.push_str("<w:p><w:pPr><w:pStyle w:val=\"Title\"/></w:pPr><w:r><w:t>Índice</w:t></w:r></w:p>\n");
        body.push_str("<w:p><w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText xml:space=\"preserve\"> TOC \\o &quot;1-4&quot; \\h \\z \\u </w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r><w:r><w:t xml:space=\"preserve\">Actualice el índice (clic derecho → Actualizar campos / F9).</w:t></w:r><w:r><w:fldChar w:fldCharType=\"end\"/></w:r></w:p>\n");
        body.push_str("<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>\n");
    }

    // Cierre de la sección de front matter (folio romano). El párrafo que la lleva PERTENECE
    // a esa sección; el cuerpo (siguientes párrafos) abre la sección con folio arábigo.
    if split {
        body.push_str(&format!(
            "<w:p><w:pPr><w:sectPr>{sect_inner}<w:pgNumType w:fmt=\"lowerRoman\"/></w:sectPr></w:pPr></w:p>\n",
            sect_inner = sect_inner,
        ));
    }

    for (chap_idx, chap) in blocks.iter().enumerate() {
        // Specials intercalados (parte/divisor) antes del capítulo k≥1 (los de bc==0 ya van arriba).
        if chap_idx >= 1 {
            emit_specials(&mut body, chap_idx);
        }
        // Idioma del capítulo: override de run solo si difiere del primario (corrector +
        // guionado). El primario ya va en `docDefaults`.
        let clang = langs.get(chap_idx).copied().unwrap_or(primary_lang);
        let lang_ov = if clang != primary_lang { format!("<w:lang w:val=\"{}\"/>", clang) } else { String::new() };
        // El PRIMER párrafo de cuerpo de cada capítulo —y el primero tras un título/escena/
        // salto— NO sangra (convención editorial; el motor la suprime tras la capital).
        let mut opening = true;
        // Cada capítulo (salvo el primero) ARRANCA EN PÁGINA NUEVA: pageBreakBefore en su
        // primer bloque (el título), sin párrafo vacío de por medio.
        let mut chap_start = chap_idx > 0;
        for b in chap {
            match b {
                Block::Heading { level, text } => {
                    let hstyle = match *level {
                        1 => "Heading1",
                        2 => "Heading2",
                        3 => "Heading3",
                        _ => "Heading4",
                    };
                    let brk = if chap_start { "<w:pageBreakBefore/>" } else { "" };
                    let rpr = if lang_ov.is_empty() { String::new() } else { format!("<w:rPr>{lang_ov}</w:rPr>") };
                    body.push_str(&format!(
                        "<w:p><w:pPr><w:pStyle w:val=\"{hstyle}\"/>{brk}</w:pPr><w:r>{rpr}<w:t xml:space=\"preserve\">{t}</w:t></w:r></w:p>\n",
                        hstyle = hstyle,
                        brk = brk,
                        rpr = rpr,
                        t = esc(text),
                    ));
                    opening = true;
                    chap_start = false;
                }
                Block::OpeningLabel(lines) => {
                    // Rótulo antes del título: si es el primer bloque del capítulo, se lleva el
                    // salto de página (keepNext mantiene rótulo+título juntos).
                    body.push_str(&docx_label_xml(lines, chap_start));
                    chap_start = false;
                    opening = true;
                }
                Block::Scene => {
                    body.push_str("<w:p><w:pPr><w:pStyle w:val=\"Scene\"/></w:pPr><w:r><w:t>* * *</w:t></w:r></w:p>\n");
                    opening = true;
                }
                Block::PageBreak => {
                    body.push_str("<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>\n");
                    opening = true;
                }
                Block::Para(spans) => {
                    // Override solo de la sangría de 1ª línea en el párrafo de apertura (el
                    // resto del flujo lo da el estilo Normal). Sin indent global → no hace falta.
                    if opening && has_indent {
                        body.push_str("<w:p><w:pPr><w:ind w:firstLine=\"0\"/></w:pPr>");
                    } else {
                        body.push_str("<w:p>");
                    }
                    for s in spans {
                        body.push_str(&docx_run(s, &lang_ov));
                    }
                    body.push_str("</w:p>\n");
                    opening = false;
                }
            }
        }
    }
    // Back matter (después de todo): colofón/agradecimientos. `before_chapter >= n`.
    for sp in specials.iter().filter(|s| s.before_chapter >= n) {
        if let Some(xml) = docx_special_xml(sp, style) {
            body.push_str(&xml);
        }
    }
    // sectPr final (sección del cuerpo): mismas props comunes; si hubo split, reinicia el
    // folio a 1 arábigo (el front quedó en romano).
    let body_num = if split { "<w:pgNumType w:fmt=\"decimal\" w:start=\"1\"/>" } else { "" };
    let sect = format!("<w:sectPr>{sect_inner}{body_num}</w:sectPr>", sect_inner = sect_inner, body_num = body_num);
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\n<w:body>\n{body}{sect}\n</w:body>\n</w:document>\n",
        body = body,
        sect = sect,
    )
}

fn docx_run(s: &Span, lang: &str) -> String {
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
    // Idioma del capítulo (corrector + guionado), solo si difiere del primario.
    rpr.push_str(lang);
    let rpr = if rpr.is_empty() { String::new() } else { format!("<w:rPr>{}</w:rPr>", rpr) };
    format!("<w:r>{rpr}<w:t xml:space=\"preserve\">{t}</w:t></w:r>", rpr = rpr, t = esc(&s.text))
}

/// Renderiza una página especial (front/back matter) a párrafos DOCX: vuelca sus
/// `elements` (texto con tamaño px→half-pt, versalitas/itálica, alineación) y cierra con
/// salto de página. `Rule` sin texto → separador centrado. `None` si no hay nada textual
/// (special solo-imagen: las imágenes son Tier 3).
fn docx_special_xml(sp: &crate::special::SpecialPage, style: &DocStyle) -> Option<String> {
    use crate::opening::{Align, ElemKind, ElemStyle};
    let q = crate::hyphen::DocLang::from_code(&sp.lang).quotes();
    let mut out = String::new();
    let mut any = false;
    for el in &sp.elements {
        let jc = match el.align {
            Align::Left => "left",
            Align::Center => "center",
            Align::Right => "right",
        };
        if el.kind == ElemKind::Rule && el.text.trim().is_empty() {
            out.push_str("<w:p><w:pPr><w:jc w:val=\"center\"/><w:spacing w:before=\"120\" w:after=\"120\"/></w:pPr><w:r><w:t>* * *</w:t></w:r></w:p>\n");
            any = true;
            continue;
        }
        if el.text.trim().is_empty() {
            continue;
        }
        let txt = if style.smart_quotes { crate::engine::smartify(&el.text, q) } else { el.text.clone() };
        let sz = px_halfpt(el.font_size);
        let mut rpr = format!("<w:sz w:val=\"{sz}\"/><w:szCs w:val=\"{sz}\"/>", sz = sz);
        match el.style {
            ElemStyle::Italic => rpr.push_str("<w:i/>"),
            ElemStyle::SmallCaps => rpr.push_str("<w:smallCaps/>"),
            ElemStyle::Normal => {}
        }
        let before = (el.space_before.max(0.0) * 15.0).round() as i64;
        let after = (el.space_after.max(0.0) * 15.0).round() as i64;
        out.push_str(&format!(
            "<w:p><w:pPr><w:jc w:val=\"{jc}\"/><w:spacing w:before=\"{before}\" w:after=\"{after}\"/></w:pPr><w:r><w:rPr>{rpr}</w:rPr><w:t xml:space=\"preserve\">{t}</w:t></w:r></w:p>\n",
            jc = jc, before = before, after = after, rpr = rpr, t = esc(&txt),
        ));
        any = true;
    }
    if !any {
        return None;
    }
    out.push_str("<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>\n");
    Some(out)
}

/// Rótulo de apertura → párrafos DOCX (con `keepNext` para no separarse del título). El
/// primer párrafo lleva `pageBreakBefore` si `break_before` (capítulo nuevo).
fn docx_label_xml(lines: &[LabelLine], break_before: bool) -> String {
    let mut out = String::new();
    for (i, ln) in lines.iter().enumerate() {
        let jc = match ln.align {
            0 => "left",
            1 => "center",
            _ => "right",
        };
        let brk = if break_before && i == 0 { "<w:pageBreakBefore/>" } else { "" };
        let sz = px_halfpt(ln.size_px);
        let mut rpr = format!("<w:sz w:val=\"{sz}\"/><w:szCs w:val=\"{sz}\"/>", sz = sz);
        if ln.italic {
            rpr.push_str("<w:i/>");
        }
        if ln.small_caps {
            rpr.push_str("<w:smallCaps/>");
        }
        out.push_str(&format!(
            "<w:p><w:pPr>{brk}<w:jc w:val=\"{jc}\"/><w:keepNext/><w:spacing w:before=\"60\" w:after=\"60\"/></w:pPr><w:r><w:rPr>{rpr}</w:rPr><w:t xml:space=\"preserve\">{t}</w:t></w:r></w:p>\n",
            brk = brk, jc = jc, rpr = rpr, t = esc(&ln.text),
        ));
    }
    out
}

// ===================== ODT (OpenDocument Text, OASIS) =====================
//
// ODF es un ZIP de XML como DOCX, pero abierto OASIS y SIN el hack de ofuscación de
// fuentes: las faces van en PLANO bajo `Fonts/` y se referencian con `svg:font-face-uri`.
// Reúsa el MISMO `DocStyle` (hoja/fuente/flujo/embed) y el modelo `Block`/`Span`.
// Unidades ODF en cm/pt reales (no px@96): convertimos aquí.

// px@96 → cm (ODF mide en unidades reales): px/96·2.54.
fn px_cm(px: f32) -> String {
    format!("{:.3}cm", px / 96.0 * 2.54)
}
// px@96 → pt (tamaño de fuente ODF): px·0.75.
fn px_pt(px: f32) -> String {
    format!("{:.1}pt", px * 0.75)
}

/// Exporta el libro a `.odt` con el estilo por defecto (6×9"). Para hoja/fuente reales
/// usa [`export_odt_styled`].
pub fn export_odt(meta: &BookMeta, chapters: &[Chapter]) -> Result<Vec<u8>, String> {
    export_odt_styled(meta, chapters, &DocStyle::default())
}

/// Exporta a `.odt` respetando `style` (hoja, fuente, flujo, folio, running heads). Sin
/// páginas especiales; para front/back matter usa [`export_odt_book`].
pub fn export_odt_styled(meta: &BookMeta, chapters: &[Chapter], style: &DocStyle) -> Result<Vec<u8>, String> {
    export_odt_book(meta, chapters, &[], None, style)
}

/// Como [`export_odt_styled`] pero con `specials` (front/back matter) y `opening` (rótulo de
/// apertura). Mismo criterio que [`export_docx_book`].
pub fn export_odt_book(meta: &BookMeta, chapters: &[Chapter], specials: &[crate::special::SpecialPage], opening: Option<&crate::opening::OpeningConfig>, style: &DocStyle) -> Result<Vec<u8>, String> {
    let blocks = book_blocks(chapters, style.smart_quotes, opening);
    let langs: Vec<&'static str> = chapters.iter().map(|c| lang_code(&c.lang)).collect();
    let faces = style.embed.as_ref().map(odt_faces).unwrap_or_default();

    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let store = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflate = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    // `mimetype` PRIMERO y SIN comprimir (requisito OASIS, igual que EPUB).
    zip.start_file("mimetype", store).map_err(z)?;
    zip.write_all(b"application/vnd.oasis.opendocument.text").map_err(zio)?;

    let primary_lang = lang_code(&meta.language);
    let toc = style.toc && chapters.len() >= 2;
    add(&mut zip, deflate, "META-INF/manifest.xml", &odt_manifest(&faces))?;
    add(&mut zip, deflate, "meta.xml", &odt_meta(meta))?;
    add(&mut zip, deflate, "styles.xml", &odt_styles(style, &faces, primary_lang, meta))?;
    add(&mut zip, deflate, "content.xml", &odt_content(&blocks, style, &langs, primary_lang, toc, specials))?;
    for f in &faces {
        zip.start_file(format!("Fonts/{}", f.file), deflate).map_err(z)?;
        zip.write_all(&f.data).map_err(zio)?;
    }

    let cur = zip.finish().map_err(z)?;
    Ok(cur.into_inner())
}

/// Una face para ODF: bytes EN PLANO + el (peso, estilo) que la mapea dentro de la familia.
struct OdtFace {
    file: String,
    data: Vec<u8>,
    weight: &'static str, // "normal" | "bold"
    fstyle: &'static str, // "normal" | "italic"
}

/// Lee las 4 faces del catálogo SIN ofuscar (ODF las embebe tal cual). Las ausentes se
/// omiten. Vacío si ninguna existe → documento sin embebido (Word/LO sustituye).
fn odt_faces(cat: &crate::engine::FontCatalog) -> Vec<OdtFace> {
    let roles: [(&std::path::Path, &str, &str); 4] = [
        (&cat.regular, "normal", "normal"),
        (&cat.bold, "bold", "normal"),
        (&cat.italic, "normal", "italic"),
        (&cat.bold_italic, "bold", "italic"),
    ];
    let mut out = Vec::new();
    for (i, (path, weight, fstyle)) in roles.iter().enumerate() {
        let Ok(data) = std::fs::read(path) else { continue };
        out.push(OdtFace { file: format!("font{}.otf", i + 1), data, weight, fstyle });
    }
    out
}

const ODT_NS: &str = "xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" \
xmlns:style=\"urn:oasis:names:tc:opendocument:xmlns:style:1.0\" \
xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" \
xmlns:fo=\"urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0\" \
xmlns:svg=\"urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0\" \
xmlns:xlink=\"http://www.w3.org/1999/xlink\" \
xmlns:loext=\"urn:org:documentfoundation:names:experimental:office:xmlns:loext:1.0\"";

fn odt_manifest(faces: &[OdtFace]) -> String {
    let mut entries = String::new();
    for f in faces {
        entries.push_str(&format!(
            "\n <manifest:file-entry manifest:full-path=\"Fonts/{}\" manifest:media-type=\"application/vnd.ms-opentype\"/>",
            f.file
        ));
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<manifest:manifest xmlns:manifest=\"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\" manifest:version=\"1.3\">\n <manifest:file-entry manifest:full-path=\"/\" manifest:media-type=\"application/vnd.oasis.opendocument.text\"/>\n <manifest:file-entry manifest:full-path=\"content.xml\" manifest:media-type=\"text/xml\"/>\n <manifest:file-entry manifest:full-path=\"styles.xml\" manifest:media-type=\"text/xml\"/>\n <manifest:file-entry manifest:full-path=\"meta.xml\" manifest:media-type=\"text/xml\"/>{entries}\n</manifest:manifest>\n"
    )
}

fn odt_meta(meta: &BookMeta) -> String {
    let subject = if meta.subject.trim().is_empty() {
        String::new()
    } else {
        format!("<dc:subject>{}</dc:subject>", esc(&meta.subject))
    };
    // ODF: una etiqueta `<meta:keyword>` por palabra clave.
    let mut keywords = String::new();
    for k in &meta.keywords {
        if !k.trim().is_empty() {
            keywords.push_str(&format!("<meta:keyword>{}</meta:keyword>", esc(k)));
        }
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<office:document-meta xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:meta=\"urn:oasis:names:tc:opendocument:xmlns:meta:1.0\" office:version=\"1.3\">\n<office:meta><dc:title>{title}</dc:title><meta:initial-creator>{author}</meta:initial-creator><dc:creator>{author}</dc:creator><dc:language>{lang}</dc:language>{subject}{keywords}</office:meta>\n</office:document-meta>\n",
        title = esc(&meta.title),
        author = esc(&meta.author),
        lang = esc(&meta.language),
        subject = subject,
        keywords = keywords,
    )
}

/// `<office:font-face-decls>` con la familia y, si hay faces, las 4 uris embebidas (en
/// plano) mapeadas por peso/estilo. Compartido por styles.xml y content.xml.
fn odt_font_decls(style: &DocStyle, faces: &[OdtFace]) -> String {
    if style.font_family.trim().is_empty() {
        return "<office:font-face-decls/>".to_string();
    }
    let fam = esc(&style.font_family);
    let mut src = String::new();
    for f in faces {
        src.push_str(&format!(
            "<svg:font-face-uri xlink:href=\"Fonts/{file}\" xlink:type=\"simple\" loext:font-style=\"{fstyle}\" loext:font-weight=\"{weight}\"><svg:font-face-format svg:string=\"opentype\"/></svg:font-face-uri>",
            file = f.file, fstyle = f.fstyle, weight = f.weight,
        ));
    }
    let body = if src.is_empty() {
        String::new()
    } else {
        format!("<svg:font-face-src>{src}</svg:font-face-src>")
    };
    format!(
        "<office:font-face-decls><style:font-face style:name=\"BodyFont\" svg:font-family=\"{fam}\" style:font-family-generic=\"roman\">{body}</style:font-face></office:font-face-decls>",
        fam = fam, body = body,
    )
}

fn odt_styles(s: &DocStyle, faces: &[OdtFace], primary_lang: &str, meta: &BookMeta) -> String {
    let decls = odt_font_decls(s, faces);
    let font_name = if s.font_family.trim().is_empty() { String::new() } else { " style:font-name=\"BodyFont\"".to_string() };
    let body_pt = px_pt(s.body_px);
    let pt = |k: f32| px_pt(s.body_px * k);
    let line_pct = format!("{}%", (s.line_ratio.max(0.1) * 100.0).round() as i64);
    let align = if s.justify { "justify" } else { "start" };
    let indent = if s.first_line_indent_px > 0.5 { px_cm(s.first_line_indent_px) } else { "0cm".to_string() };
    let after = px_cm(s.para_after_px);
    // Hoja: master-page espejada (interior=lomo). margin-left=inner, margin-right=outer.
    let usage = if s.mirror { " style:page-usage=\"mirrored\"" } else { "" };
    // Idioma + guionado del cuerpo (LO usa el idioma para el diccionario de guiones).
    let hy = if s.hyphenate { " fo:hyphenate=\"true\"" } else { "" };
    let lang_props = format!(" fo:language=\"{l}\" fo:country=\"none\"{hy}", l = esc(primary_lang), hy = hy);

    // Encabezado corriente: recto (header) = título a la derecha; verso (header-left) = autor a
    // la izquierda. ODF: `header` aplica a páginas derechas, `header-left` a izquierdas.
    let header = if s.running_heads {
        format!(
            "<style:header><text:p text:style-name=\"HRight\">{title}</text:p></style:header><style:header-left><text:p text:style-name=\"HLeft\">{author}</text:p></style:header-left>",
            title = esc(&meta.title), author = esc(&meta.author),
        )
    } else {
        String::new()
    };
    // Folio: al borde exterior (recto derecha / verso izquierda) o centrado.
    let footer = if !s.page_numbers {
        String::new()
    } else if s.folio_outer {
        "<style:footer><text:p text:style-name=\"HRight\"><text:page-number text:select-page=\"current\"/></text:p></style:footer><style:footer-left><text:p text:style-name=\"HLeft\"><text:page-number text:select-page=\"current\"/></text:p></style:footer-left>".to_string()
    } else {
        "<style:footer><text:p text:style-name=\"Footer\"><text:page-number text:select-page=\"current\"/></text:p></style:footer>".to_string()
    };
    let master_inner = format!("{header}{footer}");
    // Reserva del área de encabezado en la hoja (solo si hay running head).
    let header_style = if s.running_heads {
        "<style:header-style><style:header-footer-properties fo:min-height=\"0.6cm\" fo:margin-bottom=\"0.25cm\"/></style:header-style>"
    } else {
        ""
    };

    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-styles {ns} office:version="1.3">
{decls}
<office:styles>
 <style:default-style style:family="paragraph"><style:paragraph-properties fo:orphans="2" fo:widows="2"/><style:text-properties{font_name} fo:font-size="{body_pt}"{lang_props}/></style:default-style>
 <style:style style:name="Standard" style:family="paragraph" style:class="text"><style:paragraph-properties fo:text-align="{align}" fo:text-indent="{indent}" fo:line-height="{line_pct}" fo:margin-bottom="{after}" fo:orphans="2" fo:widows="2"/><style:text-properties{font_name} fo:font-size="{body_pt}"{lang_props}/></style:style>
 <style:style style:name="Title" style:family="paragraph" style:display-name="Title" style:parent-style-name="Standard"><style:paragraph-properties fo:text-align="center" fo:text-indent="0cm" fo:margin-top="0.4cm" fo:margin-bottom="0.4cm"/><style:text-properties{font_name} fo:font-size="{t}" fo:font-weight="bold"/></style:style>
 <style:style style:name="Heading_20_1" style:family="paragraph" style:display-name="Heading 1" style:parent-style-name="Standard" style:default-outline-level="1"><style:paragraph-properties fo:text-align="center" fo:text-indent="0cm" fo:margin-top="0.4cm" fo:margin-bottom="0.2cm" fo:keep-with-next="always"/><style:text-properties{font_name} fo:font-size="{h1}" fo:font-weight="bold"/></style:style>
 <style:style style:name="Heading_20_2" style:family="paragraph" style:display-name="Heading 2" style:parent-style-name="Standard" style:default-outline-level="2"><style:paragraph-properties fo:text-align="center" fo:text-indent="0cm" fo:margin-top="0.35cm" fo:margin-bottom="0.18cm" fo:keep-with-next="always"/><style:text-properties{font_name} fo:font-size="{h2}" fo:font-weight="bold"/></style:style>
 <style:style style:name="Heading_20_3" style:family="paragraph" style:display-name="Heading 3" style:parent-style-name="Standard" style:default-outline-level="3"><style:paragraph-properties fo:text-indent="0cm" fo:margin-top="0.3cm" fo:margin-bottom="0.15cm" fo:keep-with-next="always"/><style:text-properties{font_name} fo:font-size="{h3}" fo:font-weight="bold"/></style:style>
 <style:style style:name="Heading_20_4" style:family="paragraph" style:display-name="Heading 4" style:parent-style-name="Standard" style:default-outline-level="4"><style:paragraph-properties fo:text-indent="0cm" fo:margin-top="0.25cm" fo:margin-bottom="0.12cm" fo:keep-with-next="always"/><style:text-properties{font_name} fo:font-size="{h4}" fo:font-weight="bold"/></style:style>
 <style:style style:name="Scene" style:family="paragraph" style:display-name="Scene" style:parent-style-name="Standard"><style:paragraph-properties fo:text-align="center" fo:text-indent="0cm" fo:margin-top="0.3cm" fo:margin-bottom="0.3cm"/></style:style>
 <style:style style:name="Footer" style:family="paragraph" style:display-name="Footer"><style:paragraph-properties fo:text-align="center" fo:text-indent="0cm"/><style:text-properties{font_name} fo:font-size="{body_pt}"/></style:style>
 <style:style style:name="HRight" style:family="paragraph" style:parent-style-name="Footer"><style:paragraph-properties fo:text-align="end"/></style:style>
 <style:style style:name="HLeft" style:family="paragraph" style:parent-style-name="Footer"><style:paragraph-properties fo:text-align="start"/></style:style>
 <style:style style:name="Contents_20_1" style:family="paragraph" style:display-name="Contents 1" style:parent-style-name="Standard"><style:paragraph-properties fo:text-align="start" fo:text-indent="0cm" fo:margin-left="0cm" fo:margin-bottom="0.06cm"/></style:style>
 <style:style style:name="Contents_20_2" style:family="paragraph" style:display-name="Contents 2" style:parent-style-name="Contents_20_1"><style:paragraph-properties fo:margin-left="0.5cm"/></style:style>
 <style:style style:name="Contents_20_3" style:family="paragraph" style:display-name="Contents 3" style:parent-style-name="Contents_20_1"><style:paragraph-properties fo:margin-left="1cm"/></style:style>
 <style:style style:name="Contents_20_4" style:family="paragraph" style:display-name="Contents 4" style:parent-style-name="Contents_20_1"><style:paragraph-properties fo:margin-left="1.5cm"/></style:style>
</office:styles>
<office:automatic-styles>
 <style:page-layout style:name="pm1"{usage}><style:page-layout-properties fo:page-width="{pw}" fo:page-height="{ph}" fo:margin-top="{mt}" fo:margin-bottom="{mb}" fo:margin-left="{ml}" fo:margin-right="{mr}" style:print-orientation="portrait"/>{header_style}<style:footer-style><style:header-footer-properties fo:min-height="0.6cm" fo:margin-top="0.25cm"/></style:footer-style></style:page-layout>
</office:automatic-styles>
<office:master-styles>
 <style:master-page style:name="Standard" style:page-layout-name="pm1">{master_inner}</style:master-page>
</office:master-styles>
</office:document-styles>
"#,
        ns = ODT_NS,
        decls = decls,
        font_name = font_name,
        body_pt = body_pt,
        t = pt(2.0),
        h1 = pt(1.6),
        h2 = pt(1.3),
        h3 = pt(1.1),
        h4 = body_pt,
        align = align,
        indent = indent,
        line_pct = line_pct,
        after = after,
        usage = usage,
        pw = px_cm(s.page_w_px),
        ph = px_cm(s.page_h_px),
        mt = px_cm(s.margin_top_px),
        mb = px_cm(s.margin_bottom_px),
        ml = px_cm(s.margin_inner_px),
        mr = px_cm(s.margin_outer_px),
    )
}

/// Atributos `<style:text-properties>` para un span (vacío si es estilo por defecto).
fn odt_text_props(st: &RunStyle) -> String {
    let mut p = String::new();
    if st.bold {
        p.push_str(" fo:font-weight=\"bold\"");
    }
    if st.italic {
        p.push_str(" fo:font-style=\"italic\"");
    }
    if st.underline {
        p.push_str(" style:text-underline-style=\"solid\" style:text-underline-width=\"auto\" style:text-underline-color=\"font-color\"");
    }
    if st.strike {
        p.push_str(" style:text-line-through-style=\"solid\"");
    }
    match st.script {
        crate::engine::ScriptPos::Super => p.push_str(" style:text-position=\"super 58%\""),
        crate::engine::ScriptPos::Sub => p.push_str(" style:text-position=\"sub 58%\""),
        crate::engine::ScriptPos::Normal => {}
    }
    if let Some(c) = st.color {
        p.push_str(&format!(" fo:color=\"#{:02X}{:02X}{:02X}\"", c[0], c[1], c[2]));
    }
    if let Some(h) = st.highlight {
        p.push_str(&format!(" fo:background-color=\"#{:02X}{:02X}{:02X}\"", h[0], h[1], h[2]));
    }
    p
}

/// Renderiza una página especial a ODT: devuelve (párrafos del cuerpo, estilos automáticos
/// `MP{n}` que necesita). `None` si no hay texto. `counter` da nombres únicos de estilo.
fn odt_special_xml(sp: &crate::special::SpecialPage, style: &DocStyle, counter: &mut usize) -> Option<(String, String)> {
    use crate::opening::{Align, ElemKind, ElemStyle};
    let q = crate::hyphen::DocLang::from_code(&sp.lang).quotes();
    let mut body = String::new();
    let mut styles = String::new();
    let mut any = false;
    for el in &sp.elements {
        if el.kind == ElemKind::Rule && el.text.trim().is_empty() {
            body.push_str("<text:p text:style-name=\"Scene\">* * *</text:p>\n");
            any = true;
            continue;
        }
        if el.text.trim().is_empty() {
            continue;
        }
        let txt = if style.smart_quotes { crate::engine::smartify(&el.text, q) } else { el.text.clone() };
        *counter += 1;
        let name = format!("MP{}", *counter);
        let align = match el.align {
            Align::Left => "start",
            Align::Center => "center",
            Align::Right => "end",
        };
        let italic = if el.style == ElemStyle::Italic { " fo:font-style=\"italic\"" } else { "" };
        let sc = if el.style == ElemStyle::SmallCaps { " fo:font-variant=\"small-caps\"" } else { "" };
        styles.push_str(&format!(
            "<style:style style:name=\"{name}\" style:family=\"paragraph\" style:parent-style-name=\"Standard\"><style:paragraph-properties fo:text-align=\"{align}\" fo:text-indent=\"0cm\" fo:margin-top=\"{mt}\" fo:margin-bottom=\"{mb}\"/><style:text-properties fo:font-size=\"{pt}\"{italic}{sc}/></style:style>",
            name = name, align = align, mt = px_cm(el.space_before.max(0.0)), mb = px_cm(el.space_after.max(0.0)), pt = px_pt(el.font_size), italic = italic, sc = sc,
        ));
        body.push_str(&format!("<text:p text:style-name=\"{name}\">{t}</text:p>\n", name = name, t = esc(&txt)));
        any = true;
    }
    if !any {
        return None;
    }
    body.push_str("<text:p text:style-name=\"Pbreak\"/>\n");
    Some((body, styles))
}

fn odt_content(blocks: &[Vec<Block>], style: &DocStyle, langs: &[&str], primary_lang: &str, toc: bool, specials: &[crate::special::SpecialPage]) -> String {
    let has_indent = style.first_line_indent_px > 0.5;
    let n = blocks.len();
    // Estilos automáticos de las páginas especiales (front/back matter): se acumulan aquí y
    // se vuelcan al final junto a los demás.
    let mut matter_styles = String::new();
    let mut matter_n = 0usize;
    // Estilos de texto automáticos, deduplicados por sus props (firma): props → nombre Tn.
    let mut text_styles: Vec<(String, String)> = Vec::new();
    let name_for = |props: String, styles: &mut Vec<(String, String)>| -> Option<String> {
        if props.is_empty() {
            return None;
        }
        if let Some((_, n)) = styles.iter().find(|(p, _)| *p == props) {
            return Some(n.clone());
        }
        let name = format!("T{}", styles.len() + 1);
        styles.push((props, name.clone()));
        Some(name)
    };

    let mut body = String::new();
    let mut need_break = false; // se usó algún estilo de título con salto de página
    // Entradas del índice: (nivel, texto, marcador) para enlazar desde el ToC.
    let mut toc_entries: Vec<(u8, String, String)> = Vec::new();

    // Front matter (antes de todo): se construye aparte para anteponerlo al índice.
    let mut front = String::new();
    for sp in specials.iter().filter(|s| s.before_chapter == 0) {
        if let Some((b, st)) = odt_special_xml(sp, style, &mut matter_n) {
            front.push_str(&b);
            matter_styles.push_str(&st);
        }
    }

    for (chap_idx, chap) in blocks.iter().enumerate() {
        // Specials intercalados antes del capítulo k≥1 (los de bc==0 ya van en `front`).
        if chap_idx >= 1 {
            for sp in specials.iter().filter(|s| s.before_chapter == chap_idx) {
                if let Some((b, st)) = odt_special_xml(sp, style, &mut matter_n) {
                    body.push_str(&b);
                    matter_styles.push_str(&st);
                }
            }
        }
        // Idioma del capítulo: props extra en los spans cuando difiere del primario.
        let clang = langs.get(chap_idx).copied().unwrap_or(primary_lang);
        let lang_attr = if clang != primary_lang {
            format!(" fo:language=\"{}\" fo:country=\"none\"", esc(clang))
        } else {
            String::new()
        };
        let mut opening = true;
        // Cada capítulo (salvo el primero) arranca en página nueva: su primer título usa
        // el estilo automático con `break-before` (Hbrk{n}).
        let mut chap_start = chap_idx > 0;
        for b in chap {
            match b {
                Block::Heading { level, text } => {
                    let lvl = (*level).clamp(1, 4);
                    let sname = if chap_start {
                        need_break = true;
                        format!("Hbrk{lvl}")
                    } else {
                        format!("Heading_20_{lvl}")
                    };
                    // Marcador para el enlace del índice (rodea el texto del título).
                    let bm = format!("__toc{}", toc_entries.len() + 1);
                    let t = esc(text);
                    body.push_str(&format!(
                        "<text:h text:style-name=\"{sname}\" text:outline-level=\"{lvl}\"><text:bookmark-start text:name=\"{bm}\"/>{t}<text:bookmark-end text:name=\"{bm}\"/></text:h>\n",
                        sname = sname, lvl = lvl, bm = bm, t = t,
                    ));
                    toc_entries.push((lvl, t, bm));
                    opening = true;
                    chap_start = false;
                }
                Block::OpeningLabel(lines) => {
                    // Rótulo antes del título: estilos automáticos ML{n}; la 1ª línea rompe
                    // página si es el primer bloque del capítulo. keep-with-next pega al título.
                    for (i, ln) in lines.iter().enumerate() {
                        matter_n += 1;
                        let name = format!("ML{}", matter_n);
                        let align = match ln.align {
                            0 => "start",
                            1 => "center",
                            _ => "end",
                        };
                        let italic = if ln.italic { " fo:font-style=\"italic\"" } else { "" };
                        let sc = if ln.small_caps { " fo:font-variant=\"small-caps\"" } else { "" };
                        let brk = if chap_start && i == 0 { " fo:break-before=\"page\"" } else { "" };
                        matter_styles.push_str(&format!(
                            "<style:style style:name=\"{name}\" style:family=\"paragraph\" style:parent-style-name=\"Standard\"><style:paragraph-properties fo:text-align=\"{align}\" fo:text-indent=\"0cm\" fo:keep-with-next=\"always\"{brk} fo:margin-top=\"0.1cm\" fo:margin-bottom=\"0.1cm\"/><style:text-properties fo:font-size=\"{pt}\"{italic}{sc}/></style:style>",
                            name = name, align = align, brk = brk, pt = px_pt(ln.size_px), italic = italic, sc = sc,
                        ));
                        body.push_str(&format!("<text:p text:style-name=\"{name}\">{t}</text:p>\n", name = name, t = esc(&ln.text)));
                    }
                    chap_start = false;
                    opening = true;
                }
                Block::Scene => {
                    body.push_str("<text:p text:style-name=\"Scene\">* * *</text:p>\n");
                    opening = true;
                }
                Block::PageBreak => {
                    // Salto: párrafo vacío con estilo automático que rompe página antes.
                    body.push_str("<text:p text:style-name=\"Pbreak\"/>\n");
                    opening = true;
                }
                Block::Para(spans) => {
                    // Apertura (1º del capítulo / tras título/escena) sin sangría → estilo Popen.
                    let pstyle = if opening && has_indent { "Popen" } else { "Standard" };
                    body.push_str(&format!("<text:p text:style-name=\"{pstyle}\">", pstyle = pstyle));
                    for s in spans {
                        let t = esc(&s.text);
                        // props del run + idioma del capítulo (si difiere).
                        let props = format!("{}{}", odt_text_props(&s.style), lang_attr);
                        match name_for(props, &mut text_styles) {
                            Some(n) => body.push_str(&format!("<text:span text:style-name=\"{n}\">{t}</text:span>", n = n, t = t)),
                            None => body.push_str(&t),
                        }
                    }
                    body.push_str("</text:p>\n");
                    opening = false;
                }
            }
        }
    }

    // Back matter (después de todo): `before_chapter >= n`.
    for sp in specials.iter().filter(|s| s.before_chapter >= n) {
        if let Some((b, st)) = odt_special_xml(sp, style, &mut matter_n) {
            body.push_str(&b);
            matter_styles.push_str(&st);
        }
    }

    // Índice navegable: enlaces a los marcadores de los títulos. Va tras el front matter, en
    // hoja propia (LO lo reconoce como `text:table-of-content` y puede regenerarlo).
    let toc_block = if toc && toc_entries.len() >= 2 {
        let mut entries = String::new();
        for (lvl, text, bm) in &toc_entries {
            entries.push_str(&format!(
                "<text:p text:style-name=\"Contents_20_{lvl}\"><text:a xlink:type=\"simple\" xlink:href=\"#{bm}\">{t}</text:a></text:p>",
                lvl = lvl, bm = bm, t = text,
            ));
        }
        format!(
            "<text:table-of-content text:name=\"Indice\"><text:table-of-content-source text:outline-level=\"4\"><text:index-title-template text:style-name=\"Title\">Índice</text:index-title-template></text:table-of-content-source><text:index-body><text:index-title text:name=\"Indice_Head\"><text:p text:style-name=\"Title\">Índice</text:p></text:index-title>{entries}</text:index-body></text:table-of-content>\n<text:p text:style-name=\"Pbreak\"/>\n",
            entries = entries,
        )
    } else {
        String::new()
    };
    // Antepone: front matter → índice → (capítulos/back ya en `body`).
    body.insert_str(0, &format!("{front}{toc_block}"));

    // Estilos automáticos: párrafos auxiliares (apertura/salto) + los Tn de texto.
    let mut auto = String::new();
    if has_indent {
        auto.push_str("<style:style style:name=\"Popen\" style:family=\"paragraph\" style:parent-style-name=\"Standard\"><style:paragraph-properties fo:text-indent=\"0cm\"/></style:style>");
    }
    auto.push_str("<style:style style:name=\"Pbreak\" style:family=\"paragraph\" style:parent-style-name=\"Standard\"><style:paragraph-properties fo:break-before=\"page\"/></style:style>");
    if need_break {
        // Variantes de título que arrancan página (capítulo nuevo): heredan el título y rompen.
        for lvl in 1..=4 {
            auto.push_str(&format!(
                "<style:style style:name=\"Hbrk{lvl}\" style:family=\"paragraph\" style:parent-style-name=\"Heading_20_{lvl}\"><style:paragraph-properties fo:break-before=\"page\"/></style:style>",
                lvl = lvl,
            ));
        }
    }
    for (props, name) in &text_styles {
        auto.push_str(&format!(
            "<style:style style:name=\"{name}\" style:family=\"text\"><style:text-properties{props}/></style:style>",
            name = name, props = props,
        ));
    }
    // Estilos de párrafo de las páginas especiales (MP{n}).
    auto.push_str(&matter_styles);

    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<office:document-content {ns} office:version=\"1.3\">\n<office:automatic-styles>{auto}</office:automatic-styles>\n<office:body><office:text>\n{body}</office:text></office:body>\n</office:document-content>\n",
        ns = ODT_NS,
        auto = auto,
        body = body,
    )
}

// ---- Embebido de fuentes (ODTTF ofuscado, ECMA-376 §17.8) ----

/// Una face embebida ya ofuscada y lista para el ZIP.
struct EmbeddedFace {
    /// Etiqueta del elemento en `fontTable.xml`: embedRegular/Bold/Italic/BoldItalic.
    tag: &'static str,
    /// Nombre dentro de `word/fonts/`.
    file: String,
    /// rId de la relación en `fontTable.xml.rels`.
    rid: String,
    /// GUID hex (mayúsculas, formato 8-4-4-4-12) para `w:fontKey`.
    key: String,
    /// Bytes ya ofuscados (primeros 32 XOR con la clave invertida).
    data: Vec<u8>,
}

/// Lee las 4 faces del catálogo y las ofusca. Las que falten en disco se omiten (la
/// regular es la importante). Vacío si NINGUNA existe → el documento sale sin embebido.
fn embed_faces(cat: &crate::engine::FontCatalog) -> Vec<EmbeddedFace> {
    let roles: [(&str, &std::path::Path); 4] = [
        ("embedRegular", &cat.regular),
        ("embedBold", &cat.bold),
        ("embedItalic", &cat.italic),
        ("embedBoldItalic", &cat.bold_italic),
    ];
    let mut out = Vec::new();
    for (i, (tag, path)) in roles.iter().enumerate() {
        let Ok(raw) = std::fs::read(path) else { continue };
        if raw.len() < 32 {
            continue;
        }
        let guid = guid16(&raw, i);
        let data = obfuscate(raw, &guid);
        out.push(EmbeddedFace {
            tag,
            file: format!("font{}.odttf", i + 1),
            rid: format!("rIdF{}", i + 1),
            key: guid_string(&guid),
            data,
        });
    }
    out
}

/// 16 bytes "GUID" deterministas a partir de los bytes de la fuente + rol (FNV-1a sobre
/// dos semillas distintas). No necesita aleatoriedad real: solo ser único por face y
/// casar con la clave usada al ofuscar.
fn guid16(bytes: &[u8], role: usize) -> [u8; 16] {
    let fnv = |seed: u64| -> u64 {
        let mut h = seed ^ (role as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        for &b in bytes.iter().step_by(7) {
            h ^= b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01B3);
        }
        h
    };
    let a = fnv(0xCBF2_9CE4_8422_2325);
    let b = fnv(0x84D5_3F1E_22A7_9C11);
    let mut g = [0u8; 16];
    g[..8].copy_from_slice(&a.to_be_bytes());
    g[8..].copy_from_slice(&b.to_be_bytes());
    g
}

/// Ofuscación ECMA-376: XOR de los primeros 32 bytes con la clave de 16 bytes INVERTIDA
/// (la clave es el GUID en orden de cadena; Word la lee igual y des-ofusca). Reversible.
fn obfuscate(mut data: Vec<u8>, guid: &[u8; 16]) -> Vec<u8> {
    for i in 0..32 {
        data[i] ^= guid[15 - (i % 16)];
    }
    data
}

/// GUID en texto mayúsculo "XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX" para `w:fontKey`.
fn guid_string(g: &[u8; 16]) -> String {
    let h: String = g.iter().map(|b| format!("{b:02X}")).collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

fn docx_font_table(family: &str, faces: &[EmbeddedFace]) -> String {
    let mut embeds = String::new();
    for f in faces {
        embeds.push_str(&format!("<w:{tag} r:id=\"{rid}\" w:fontKey=\"{{{key}}}\"/>", tag = f.tag, rid = f.rid, key = f.key));
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:fonts xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\n<w:font w:name=\"{name}\">{embeds}</w:font>\n</w:fonts>\n",
        name = esc(family),
        embeds = embeds,
    )
}

fn docx_font_rels(faces: &[EmbeddedFace]) -> String {
    let mut rels = String::new();
    for f in faces {
        rels.push_str(&format!(
            "\n  <Relationship Id=\"{rid}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/font\" Target=\"fonts/{file}\"/>",
            rid = f.rid,
            file = f.file,
        ));
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{rels}\n</Relationships>\n",
        rels = rels,
    )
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
