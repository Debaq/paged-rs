//! Tipografía de párrafo: sangría de primera línea + espaciado entre párrafos +
//! comillas tipográficas. Correr: `cargo run -p paged-rs --example typography`

use paged_rs::engine::Typesetter;
use paged_rs::folio::{BandConfig, Chapter, FieldKind, FolioConfig};
use paged_rs::layout::PageConfig;
use paged_rs::opening::{CapAlign, CapitalConfig, OpeningConfig, ScapsScope};
use paged_rs::render::{render_document, RenderOpts};

const P: &str = "El editor dijo: \"esto es una prueba de comillas\", y el autor respondió 'con apóstrofos y comillas simples'. No hay rock'n'roll sin tipografía: las comillas rectas se vuelven curvas según el contexto. Constantinopla y otorrinolaringólogo demuestran el guionado.";

fn main() {
    let page = PageConfig { width: 760.0, height: 940.0, margin: 70.0, font_size: 18.0, line_height: 26.0, margins: Default::default() };
    let mut ts = Typesetter::new(page.font_size, page.line_height);

    let band = BandConfig { left: FieldKind::None, center: FieldKind::None, right: FieldKind::PageNumber, mirror: true };
    let folio = FolioConfig {
        enabled: true, header_h: 0.0, footer_h: 34.0, number_start: 1, folio_size: 0.0,
        book_title: "Tipo".into(), author: "Autor".into(), fixed_text: String::new(),
        chapter_start_recto: false, hide_header_on_chapter_start: false, hide_footer_on_chapter_start: false,
        header: band, footer: band, uppercase: false, fixed_recto: String::new(), fixed_verso: String::new(), side: Default::default(),
    };
    let opening = OpeningConfig { enabled: false, sink: 0.0, label_gap: 0.0, show_folio: true, elements: vec![], capital: CapitalConfig { enabled: false, lines: 3, align: CapAlign::Drop, gutter: 8.0, font_size: 60.0, small_caps: ScapsScope::None } };

    // Sangría 28px, espacio entre párrafos 0.8em, comillas tipográficas ON.
    let opts = RenderOpts { justify: true, hyphenate: true, widows: true, debug: false, paragraph_indent: 28.0, para_spacing_em: 0.8, smart_quotes: true, scene_break: Default::default(), print: Default::default(), scene_image: None, folio_ornaments: vec![], hanging_punct: false, baseline_grid: false, auto_gutter: None };

    let text = std::iter::repeat(P).take(7).collect::<Vec<_>>().join("\n\n");
    let chapters = vec![Chapter { title: "Tipografía".into(), text, lang: "es".into(), runs: vec![], section_title: String::new(), group_label: String::new(), show_in_toc: true, allow_capital: true, opening_number: None, opening_unnumbered: false }];

    let pngs = render_document(&mut ts, &page, &opts, &chapters, &folio, &opening, &[], &[], &[], &[]).unwrap();
    std::fs::write("/tmp/typo-1.png", &pngs[0].png).unwrap();
    println!("typo: {} hojas (sangría + espaciado + comillas)", pngs.len());
}
