//! Páginas especiales (front + back matter): portada ilustrada, legal, dedicatoria y
//! colofón intercaladas con capítulos. Demuestra `SpecialPage` + folio override +
//! numeración dual (romano front matter / árabe cuerpo) + imagen full-page.
//! Correr: `cargo run -p paged-rs --example special_pages`  ->  /tmp/special.pdf

use paged_rs::engine::Typesetter;
use paged_rs::folio::{BandConfig, Chapter, FieldKind, FolioConfig};
use paged_rs::layout::{ObjectFit, PageConfig};
use paged_rs::opening::{Align, CapAlign, CapitalConfig, ElemKind, ElemStyle, LabelElement, OpeningConfig, ScapsScope};
use paged_rs::render::{render_document_pdf, ImageData, RenderOpts, SpecialInput};
use paged_rs::special::{FolioMode, SpecialKind, SpecialPage, TocLeader, VBlock};
use tiny_skia::Pixmap;

const LOREM: &str = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat.";

/// Una línea de texto libre (reusa `Rule` con texto = línea suelta).
fn line(text: &str, font_size: f32, style: ElemStyle, align: Align, before: f32, after: f32) -> LabelElement {
    LabelElement { kind: ElemKind::Rule, text: text.into(), font_size, style, align, space_before: before, space_after: after }
}
/// Un filete decorativo (Rule con texto vacío).
fn rule(before: f32, after: f32) -> LabelElement {
    LabelElement { kind: ElemKind::Rule, text: String::new(), font_size: 18.0, style: ElemStyle::Normal, align: Align::Center, space_before: before, space_after: after }
}
/// Página especial de solo texto (sin imagen).
fn sp(kind: SpecialKind, before_chapter: usize, block: VBlock, folio: FolioMode, force_recto: bool, elements: Vec<LabelElement>) -> SpecialPage {
    SpecialPage { kind, before_chapter, elements, block, folio, force_recto, image_src: String::new(), image_fit: ObjectFit::Cover, image_bleed: false, page_span: 1, toc_size: 0.0, toc_show_folio: true, toc_leader: TocLeader::Dots, toc_indent: 0.0, toc_leading_mult: 1.0, lang: "es".into() }
}

fn main() {
    let page = PageConfig { width: 760.0, height: 940.0, margin: 64.0, font_size: 18.0, line_height: 26.0, margins: Default::default() };
    let mut ts = Typesetter::new(page.font_size, page.line_height);

    let band = BandConfig { left: FieldKind::None, center: FieldKind::None, right: FieldKind::PageNumber, mirror: true };
    let folio = FolioConfig {
        enabled: true, header_h: 38.0, footer_h: 34.0, number_start: 1, folio_size: 0.0,
        book_title: "El Hueco".into(), author: "N. Maquetador".into(), fixed_text: String::new(),
        chapter_start_recto: true, hide_header_on_chapter_start: true, hide_footer_on_chapter_start: false,
        header: band, footer: band, uppercase: false, fixed_recto: String::new(), fixed_verso: String::new(), side: Default::default(),
    };
    let opening = OpeningConfig { enabled: false, sink: 0.0, label_gap: 0.0, show_folio: true, elements: vec![], capital: CapitalConfig { enabled: false, lines: 3, align: CapAlign::Drop, gutter: 8.0, font_size: 60.0, small_caps: ScapsScope::None } };
    let opts = RenderOpts { justify: true, hyphenate: true, widows: true, debug: false, paragraph_indent: 0.0, para_spacing_em: 0.4, smart_quotes: false, scene_break: Default::default(), print: Default::default(), scene_image: None, folio_ornaments: vec![], hanging_punct: false, baseline_grid: false, auto_gutter: None };

    let text = std::iter::repeat(LOREM).take(8).collect::<Vec<_>>().join("\n\n");
    let chapters: Vec<Chapter> = (0..3).map(|i| Chapter { title: format!("Capítulo {}", i + 1), text: text.clone(), lang: "es".into(), runs: vec![], section_title: String::new(), group_label: String::new(), show_in_toc: true, allow_capital: true, opening_number: None, opening_unnumbered: false }).collect();

    // Portada ILUSTRADA: imagen a sangre con título encima.
    let cover_img = "e785d71c-6a99-4dad-8819-03be096f8ab7.png";
    let cover = SpecialPage {
        kind: SpecialKind::Cover, before_chapter: 0, block: VBlock::Bottom, folio: FolioMode::None, force_recto: true,
        elements: vec![line("EL HUECO", 44.0, ElemStyle::Normal, Align::Center, 0.0, 0.0)],
        image_src: cover_img.into(), image_fit: ObjectFit::Cover, image_bleed: true, page_span: 1, toc_size: 0.0, toc_show_folio: true, toc_leader: TocLeader::Dots, toc_indent: 0.0, toc_leading_mult: 1.0, lang: "es".into(),
    };

    let specials = vec![
        // --- FRONT MATTER (before_chapter = 0): folio en ROMANOS ---
        cover,
        sp(SpecialKind::Legal, 0, VBlock::Bottom, FolioMode::Roman, false, vec![
            line("© 2026 N. Maquetador", 13.0, ElemStyle::Normal, Align::Left, 0.0, 2.0),
            line("Todos los derechos reservados.", 13.0, ElemStyle::Normal, Align::Left, 0.0, 2.0),
            line("ISBN 978-0-000000-00-0", 13.0, ElemStyle::Normal, Align::Left, 0.0, 0.0),
        ]),
        sp(SpecialKind::Dedication, 0, VBlock::Center, FolioMode::Roman, true, vec![
            line("Para quien lee los márgenes.", 18.0, ElemStyle::Italic, Align::Center, 0.0, 0.0),
        ]),
        // --- BACK MATTER (before_chapter >= chapters.len()) ---
        sp(SpecialKind::Colophon, 99, VBlock::Bottom, FolioMode::None, true, vec![
            rule(0.0, 16.0),
            line("Compuesto con paged-rs", 14.0, ElemStyle::SmallCaps, Align::Center, 0.0, 4.0),
            line("Junio de 2026", 13.0, ElemStyle::Italic, Align::Center, 0.0, 0.0),
        ]),
    ];

    // Decodifica la imagen de portada y empareja cada especial con sus píxeles.
    let (cw, ch, crgba) = {
        let path = format!("{}/../{}", env!("CARGO_MANIFEST_DIR"), cover_img);
        let pm = Pixmap::decode_png(&std::fs::read(&path).expect("read cover")).expect("decode cover");
        (pm.width(), pm.height(), pm.data().to_vec())
    };
    let specials_in: Vec<SpecialInput> = specials
        .iter()
        .map(|p| {
            let image = if p.image_src.is_empty() { None } else { Some(ImageData { rgba: &crgba, w: cw, h: ch }) };
            SpecialInput { page: p.clone(), image }
        })
        .collect();

    let pdf = render_document_pdf(&mut ts, &page, &opts, &chapters, &folio, &opening, &specials_in, &[], &[], &[], &Default::default()).unwrap();
    std::fs::write("/tmp/special.pdf", &pdf).unwrap();
    println!("special.pdf: {} bytes ({} especiales, {} capítulos)", pdf.len(), specials.len(), chapters.len());
}
