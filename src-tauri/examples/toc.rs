//! Índice (ToC) auto-generado con agrupación + running head de sección.
//! El motor rellena la SpecialPage `Toc` con folios reales; `group_label` agrupa.
//! `section_title` alimenta `FieldKind::SectionTitle` (sección en verso).
//! Correr: `cargo run -p paged-rs --example toc`

use paged_rs::engine::Typesetter;
use paged_rs::folio::{BandConfig, Chapter, FieldKind, FolioConfig};
use paged_rs::layout::{ObjectFit, PageConfig};
use paged_rs::opening::{Align, CapAlign, CapitalConfig, ElemStyle, LabelElement, OpeningConfig, ScapsScope};
use paged_rs::opening::ElemKind;
use paged_rs::render::{paginate, render_document_pdf, RenderOpts, SpecialInput};
use paged_rs::special::{FolioMode, SpecialKind, SpecialPage, TocLeader, VBlock};

const LOREM: &str = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat.";

fn title_elem(text: &str, size: f32) -> LabelElement {
    LabelElement { kind: ElemKind::Rule, text: text.into(), font_size: size, style: ElemStyle::Normal, align: Align::Center, space_before: 0.0, space_after: 18.0 }
}

fn main() {
    let page = PageConfig { width: 432.0, height: 648.0, margin: 54.0, font_size: 15.0, line_height: 22.0, margins: Default::default() };
    let mut ts = Typesetter::new(page.font_size, page.line_height);

    // Banda: sección en verso (exterior izq), título de capítulo en recto, folio afuera.
    let header = BandConfig { left: FieldKind::SectionTitle, center: FieldKind::None, right: FieldKind::ChapterTitle, mirror: true };
    let footer = BandConfig { left: FieldKind::None, center: FieldKind::PageNumber, right: FieldKind::None, mirror: false };
    let folio = FolioConfig {
        enabled: true, header_h: 30.0, footer_h: 28.0, number_start: 1, folio_size: 0.0,
        book_title: "Tomo I".into(), author: "Autor".into(), fixed_text: String::new(),
        chapter_start_recto: true, hide_header_on_chapter_start: true, hide_footer_on_chapter_start: false,
        header, footer, uppercase: false, fixed_recto: String::new(), fixed_verso: String::new(), side: Default::default(),
    };
    let opening = OpeningConfig { enabled: false, sink: 0.0, label_gap: 0.0, show_folio: true, elements: vec![], capital: CapitalConfig { enabled: false, lines: 3, align: CapAlign::Drop, gutter: 8.0, font_size: 60.0, small_caps: ScapsScope::None } };
    let opts = RenderOpts { justify: true, hyphenate: true, widows: true, debug: false, paragraph_indent: 18.0, para_spacing_em: 0.3, smart_quotes: true, scene_break: Default::default(), print: Default::default(), scene_image: None, folio_ornaments: vec![], hanging_punct: false, baseline_grid: false, auto_gutter: None };

    let body = std::iter::repeat(LOREM).take(10).collect::<Vec<_>>().join("\n\n");
    // 6 capítulos en 2 arcos (group_label) con su section_title en el folio.
    let arcs = [("Primer arco", 3), ("Segundo arco", 3)];
    let mut chapters: Vec<Chapter> = Vec::new();
    let mut n = 0;
    for (arc, count) in arcs {
        for _ in 0..count {
            n += 1;
            chapters.push(Chapter {
                title: format!("Capítulo {n}"),
                text: body.clone(),
                lang: "es".into(),
                runs: vec![],
                section_title: arc.into(),
                group_label: arc.into(),
                show_in_toc: true,
                allow_capital: true,
                opening_number: None,
                opening_unnumbered: false,
            });
        }
    }

    // Front matter: portada (sin folio) + índice (romano). El Toc no trae texto: el
    // motor lo rellena. Sus `elements` son solo el encabezado ("Índice").
    let specials = vec![
        SpecialInput { page: SpecialPage { kind: SpecialKind::Title, before_chapter: 0, elements: vec![title_elem("TOMO I", 30.0)], block: VBlock::Center, folio: FolioMode::None, force_recto: true, image_src: String::new(), image_fit: ObjectFit::Cover, image_bleed: false, page_span: 1, toc_size: 0.0, toc_show_folio: true, toc_leader: TocLeader::Dots, toc_indent: 0.0, toc_leading_mult: 1.0, lang: "es".into() }, image: None },
        SpecialInput { page: SpecialPage { kind: SpecialKind::Toc, before_chapter: 0, elements: vec![title_elem("ÍNDICE", 22.0)], block: VBlock::Top, folio: FolioMode::Roman, force_recto: true, image_src: String::new(), image_fit: ObjectFit::Cover, image_bleed: false, page_span: 1, toc_size: 0.0, toc_show_folio: true, toc_leader: TocLeader::Dots, toc_indent: 0.0, toc_leading_mult: 1.0, lang: "es".into() }, image: None },
    ];

    let spans = paginate(&mut ts, &page, &opts, &chapters, &folio, &opening, &specials, &[]);
    let total: usize = spans.iter().map(|s| s.page_count).sum();
    println!("toc: {} spans, {} hojas totales", spans.len(), total);

    let pdf = render_document_pdf(&mut ts, &page, &opts, &chapters, &folio, &opening, &specials, &[], &[], &[], &Default::default()).unwrap();
    std::fs::write("/tmp/toc.pdf", &pdf).unwrap();
    println!("toc.pdf: {} bytes", pdf.len());
}
