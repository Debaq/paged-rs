//! Papel crema + marcas de imprenta (sangrado, corte, registro, barras de color, slug).
//! Genera dos PDFs: papel blanco sin marcas y papel crema con marcas print-pro.
//! Correr: `cargo run -p paged-rs --example print_marks`

use paged_rs::engine::Typesetter;
use paged_rs::folio::{BandConfig, Chapter, FieldKind, FolioConfig};
use paged_rs::layout::PageConfig;
use paged_rs::opening::{CapAlign, CapitalConfig, OpeningConfig, ScapsScope};
use paged_rs::render::{render_document_pdf, PrintConfig, PrintMarks, RenderOpts, PAPER_CREAM};

const LOREM: &str = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat. Duis aute irure dolor in reprehenderit in voluptate velit esse cillum dolore eu fugiat nulla pariatur.";

fn main() {
    let page = PageConfig { width: 432.0, height: 648.0, margin: 48.0, font_size: 16.0, line_height: 24.0, margins: Default::default() };
    let mut ts = Typesetter::new(page.font_size, page.line_height);

    let band = BandConfig { left: FieldKind::BookTitle, center: FieldKind::None, right: FieldKind::PageNumber, mirror: true };
    let folio = FolioConfig {
        enabled: true, header_h: 30.0, footer_h: 30.0, number_start: 1, folio_size: 0.0,
        book_title: "Impresión".into(), author: "Autor".into(), fixed_text: String::new(),
        chapter_start_recto: false, hide_header_on_chapter_start: false, hide_footer_on_chapter_start: false,
        header: band, footer: band, uppercase: false, fixed_recto: String::new(), fixed_verso: String::new(), side: Default::default(),
    };
    let opening = OpeningConfig { enabled: false, sink: 0.0, label_gap: 0.0, show_folio: true, elements: vec![], capital: CapitalConfig { enabled: false, lines: 3, align: CapAlign::Drop, gutter: 8.0, font_size: 60.0, small_caps: ScapsScope::None } };

    let text = std::iter::repeat(LOREM).take(40).collect::<Vec<_>>().join("\n\n");
    let chapters = vec![Chapter { title: "Capítulo".into(), text, lang: "es".into(), runs: vec![], section_title: String::new(), group_label: String::new(), show_in_toc: true, allow_capital: true, opening_number: None, opening_unnumbered: false }];

    // 1) Blanco, sin marcas (trim limpio).
    let opts = RenderOpts { justify: true, hyphenate: true, widows: true, debug: false, paragraph_indent: 0.0, para_spacing_em: 0.4, smart_quotes: false, scene_break: Default::default(), print: Default::default(), scene_image: None, folio_ornaments: vec![], hanging_punct: false, baseline_grid: false, auto_gutter: None };
    let pdf = render_document_pdf(&mut ts, &page, &opts, &chapters, &folio, &opening, &[], &[], &[], &[], &Default::default()).unwrap();
    std::fs::write("/tmp/print-plain.pdf", &pdf).unwrap();
    println!("print-plain.pdf: {} bytes (blanco, sin marcas)", pdf.len());

    // 2) Crema + marcas de imprenta completas.
    let print = PrintConfig {
        paper_color: PAPER_CREAM,
        marks: PrintMarks { enabled: true, bleed: 9.0, crop_len: 18.0, line_w: 0.5, registration: true, color_bars: true, slug: "Impresión — v1 — 2026".into() },
    };
    let opts = RenderOpts { print, ..opts };
    let pdf = render_document_pdf(&mut ts, &page, &opts, &chapters, &folio, &opening, &[], &[], &[], &[], &Default::default()).unwrap();
    std::fs::write("/tmp/print-marks.pdf", &pdf).unwrap();
    println!("print-marks.pdf: {} bytes (crema + marcas, media = trim + 2·27pt)", pdf.len());
}
