//! Folio LATERAL: número de página en el margen exterior (no en el pie), espejado por
//! paridad (derecha en recto, izquierda en verso) y centrado vertical.
//! Correr: `cargo run -p paged-rs --example side_folio`  ->  /tmp/side.pdf + /tmp/side-*.png

use paged_rs::engine::Typesetter;
use paged_rs::folio::{BandConfig, Chapter, FieldKind, FolioConfig, SideBandConfig};
use paged_rs::layout::{Margins, PageConfig};
use paged_rs::opening::{CapAlign, CapitalConfig, OpeningConfig, ScapsScope};
use paged_rs::render::{render_document, render_document_pdf, RenderOpts};

const LOREM: &str = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat.";

fn main() {
    // Margen exterior ancho para que el folio lateral se vea fuera del cuerpo.
    let margins = Margins { top: Some(56.0), bottom: Some(56.0), inner: Some(56.0), outer: Some(110.0) };
    let page = PageConfig { width: 760.0, height: 940.0, margin: 56.0, font_size: 18.0, line_height: 26.0, margins };
    let mut ts = Typesetter::new(page.font_size, page.line_height);

    // Header: solo título de capítulo centrado. Footer: NADA (el folio va al lateral).
    let header = BandConfig { left: FieldKind::None, center: FieldKind::ChapterTitle, right: FieldKind::None, mirror: false };
    let footer = BandConfig { left: FieldKind::None, center: FieldKind::None, right: FieldKind::None, mirror: false };
    let folio = FolioConfig {
        enabled: true, header_h: 38.0, footer_h: 0.0, number_start: 1, folio_size: 0.0,
        book_title: "Lateral".into(), author: "Autor".into(), fixed_text: String::new(),
        chapter_start_recto: false, hide_header_on_chapter_start: false, hide_footer_on_chapter_start: false,
        header, footer, uppercase: false, fixed_recto: String::new(), fixed_verso: String::new(),
        // FOLIO LATERAL: número en el margen exterior, a media altura.
        side: SideBandConfig { enabled: true, field: FieldKind::PageNumber, vpos: 0.5 },
    };
    let opening = OpeningConfig { enabled: false, sink: 0.0, label_gap: 0.0, show_folio: true, elements: vec![], capital: CapitalConfig { enabled: false, lines: 3, align: CapAlign::Drop, gutter: 8.0, font_size: 60.0, small_caps: ScapsScope::None } };
    let opts = RenderOpts { justify: true, hyphenate: true, widows: true, debug: false, paragraph_indent: 0.0, para_spacing_em: 0.4, smart_quotes: false, scene_break: Default::default(), print: Default::default(), scene_image: None, folio_ornaments: vec![], hanging_punct: false, baseline_grid: false, auto_gutter: None };

    let text = std::iter::repeat(LOREM).take(20).collect::<Vec<_>>().join("\n\n");
    let chapters = vec![Chapter { title: "Capítulo único".into(), text, lang: "es".into(), runs: vec![], section_title: String::new(), group_label: String::new(), show_in_toc: true, allow_capital: true, opening_number: None, opening_unnumbered: false }];

    let pngs = render_document(&mut ts, &page, &opts, &chapters, &folio, &opening, &[], &[], &[], &[]).unwrap();
    for (i, p) in pngs.iter().enumerate() {
        std::fs::write(format!("/tmp/side-{}.png", i + 1), &p.png).unwrap();
    }
    let pdf = render_document_pdf(&mut ts, &page, &opts, &chapters, &folio, &opening, &[], &[], &[], &[], &Default::default()).unwrap();
    std::fs::write("/tmp/side.pdf", &pdf).unwrap();
    println!("side: {} hojas (folio lateral exterior)", pngs.len());
}
