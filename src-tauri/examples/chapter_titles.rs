//! Títulos de capítulo + folio fino: número en palabras (Uno, Dos…), header en
//! MAYÚSCULAS y texto fijo distinto por verso/recto.
//! Correr: `cargo run -p paged-rs --example chapter_titles`  ->  /tmp/chtitle-*.png

use paged_rs::engine::Typesetter;
use paged_rs::folio::{BandConfig, Chapter, FieldKind, FolioConfig};
use paged_rs::layout::PageConfig;
use paged_rs::opening::{Align, CapAlign, CapitalConfig, ElemKind, ElemStyle, LabelElement, OpeningConfig, ScapsScope};
use paged_rs::render::{render_document, RenderOpts};

const LOREM: &str = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat.";

fn el(kind: ElemKind, text: &str, fs: f32, style: ElemStyle, before: f32, after: f32) -> LabelElement {
    LabelElement { kind, text: text.into(), font_size: fs, style, align: Align::Center, space_before: before, space_after: after }
}

fn main() {
    let page = PageConfig { width: 760.0, height: 940.0, margin: 70.0, font_size: 18.0, line_height: 26.0, margins: Default::default() };
    let mut ts = Typesetter::new(page.font_size, page.line_height);

    // Header: texto fijo (distinto por paridad) centrado, en MAYÚSCULAS. Footer: folio.
    let header = BandConfig { left: FieldKind::None, center: FieldKind::FixedText, right: FieldKind::None, mirror: false };
    let footer = BandConfig { left: FieldKind::None, center: FieldKind::PageNumber, right: FieldKind::None, mirror: false };
    let folio = FolioConfig {
        enabled: true, header_h: 40.0, footer_h: 34.0, number_start: 1, folio_size: 0.0,
        book_title: "Libro".into(), author: "Autora".into(), fixed_text: String::new(),
        chapter_start_recto: false, hide_header_on_chapter_start: true, hide_footer_on_chapter_start: false,
        header, footer,
        uppercase: true,                          // E: header en mayúsculas
        fixed_recto: "el hueco".into(),            // F: recto
        fixed_verso: "autora invitada".into(),     // F: verso
        side: Default::default(),
    };

    // Rótulo de apertura: "Capítulo" + número en PALABRAS + título.
    let opening = OpeningConfig {
        enabled: true, sink: 40.0, label_gap: 16.0, show_folio: true,
        elements: vec![
            el(ElemKind::Labeled, "Capítulo", 16.0, ElemStyle::SmallCaps, 0.0, 6.0),
            el(ElemKind::Words, "", 30.0, ElemStyle::Normal, 0.0, 10.0),  // G: Uno, Dos, Tres
            el(ElemKind::Name, "", 22.0, ElemStyle::Italic, 0.0, 0.0),
        ],
        capital: CapitalConfig { enabled: false, lines: 3, align: CapAlign::Drop, gutter: 8.0, font_size: 60.0, small_caps: ScapsScope::None },
    };
    let opts = RenderOpts { justify: true, hyphenate: true, widows: true, debug: false, paragraph_indent: 22.0, para_spacing_em: 0.4, smart_quotes: true, scene_break: Default::default(), print: Default::default(), scene_image: None, folio_ornaments: vec![], hanging_punct: false, baseline_grid: false, auto_gutter: None };

    let text = std::iter::repeat(LOREM).take(10).collect::<Vec<_>>().join("\n\n");
    let chapters: Vec<Chapter> = (0..2).map(|i| Chapter { title: format!("El título {}", i + 1), text: text.clone(), lang: "es".into(), runs: vec![], section_title: String::new(), group_label: String::new(), show_in_toc: true, allow_capital: true, opening_number: None, opening_unnumbered: false }).collect();

    let pngs = render_document(&mut ts, &page, &opts, &chapters, &folio, &opening, &[], &[], &[], &[]).unwrap();
    for (i, p) in pngs.iter().enumerate() {
        std::fs::write(format!("/tmp/chtitle-{}.png", i + 1), &p.png).unwrap();
    }
    println!("chapter_titles: {} hojas", pngs.len());
}
