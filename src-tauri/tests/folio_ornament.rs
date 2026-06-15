//! Folio decorado: `folio::page_number_line` ubica el número, y `RenderOpts.folio_ornaments`
//! dibuja una viñeta por arco detrás del folio (elegida por `Chapter.group_label`).

use paged_rs::engine::Typesetter;
use paged_rs::folio::{page_number_line, BandConfig, Chapter, FieldKind, FolioConfig, PageMeta};
use paged_rs::layout::PageConfig;
use paged_rs::opening::{CapAlign, CapitalConfig, OpeningConfig, ScapsScope};
use paged_rs::render::{render_document, FolioOrnament, RenderOpts, SceneImage};

fn page() -> PageConfig {
    PageConfig { width: 400.0, height: 600.0, margin: 48.0, font_size: 14.0, line_height: 20.0, margins: Default::default() }
}
fn folio_center() -> FolioConfig {
    let band = BandConfig { left: FieldKind::None, center: FieldKind::PageNumber, right: FieldKind::None, mirror: false };
    FolioConfig {
        enabled: true, header_h: 0.0, footer_h: 36.0, number_start: 1, folio_size: 0.0,
        book_title: String::new(), author: String::new(), fixed_text: String::new(),
        chapter_start_recto: false, hide_header_on_chapter_start: false, hide_footer_on_chapter_start: false,
        header: band, footer: band, uppercase: false, fixed_recto: String::new(), fixed_verso: String::new(), side: Default::default(),
    }
}
fn opening_off() -> OpeningConfig {
    OpeningConfig { enabled: false, sink: 0.0, label_gap: 0.0, show_folio: true, elements: vec![], capital: CapitalConfig { enabled: false, lines: 3, align: CapAlign::Drop, gutter: 8.0, font_size: 60.0, small_caps: ScapsScope::None } }
}
fn opts(folio_ornaments: Vec<FolioOrnament>) -> RenderOpts {
    RenderOpts { justify: true, hyphenate: true, widows: true, debug: false, paragraph_indent: 0.0, para_spacing_em: 0.4, smart_quotes: false, scene_break: Default::default(), print: Default::default(), scene_image: None, folio_ornaments, hanging_punct: false, baseline_grid: false, auto_gutter: None }
}
fn chapter(group: &str) -> Chapter {
    Chapter { title: "Cap".into(), text: "Uno.\n\nDos.".into(), lang: "es".into(), runs: vec![], section_title: String::new(), group_label: group.into(), show_in_toc: true, allow_capital: true, opening_number: None, opening_unnumbered: false }
}
/// Imagen sólida RGBA premultiplicada (opaca).
fn solid(w: u32, h: u32, r: u8, g: u8, b: u8) -> SceneImage {
    SceneImage { rgba: std::iter::repeat([r, g, b, 255]).take((w * h) as usize).flatten().collect(), w, h }
}

#[test]
fn page_number_line_found_in_footer_center() {
    let meta = PageMeta { number: 7, recto: true, chapter_title: String::new(), section_title: String::new(), is_chapter_start: false, is_blank: false };
    let l = page_number_line(&folio_center(), &page(), &meta).expect("hay número en el pie");
    assert_eq!(l.text, "7");
    // En blanco no hay folio (ni decorado).
    let blank = PageMeta { is_blank: true, ..meta_clone(&meta) };
    assert!(page_number_line(&folio_center(), &page(), &blank).is_none());
}

fn meta_clone(m: &PageMeta) -> PageMeta {
    PageMeta { number: m.number, recto: m.recto, chapter_title: m.chapter_title.clone(), section_title: m.section_title.clone(), is_chapter_start: m.is_chapter_start, is_blank: m.is_blank }
}

#[test]
fn ornament_changes_render_and_picks_by_arc() {
    let p = page();
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let chs = vec![chapter("Arco A"), chapter("Arco B")];

    let plain = render_document(&mut ts, &p, &opts(vec![]), &chs, &folio_center(), &opening_off(), &[], &[], &[], &[]).unwrap();

    // Una viñeta roja para "Arco A", verde para "Arco B".
    let orns = vec![
        FolioOrnament { group_label: "Arco A".into(), image: solid(8, 8, 220, 0, 0), width: 40.0, height: 24.0 },
        FolioOrnament { group_label: "Arco B".into(), image: solid(8, 8, 0, 180, 0), width: 40.0, height: 24.0 },
    ];
    let decorated = render_document(&mut ts, &p, &opts(orns), &chs, &folio_center(), &opening_off(), &[], &[], &[], &[]).unwrap();

    assert_eq!(plain.len(), decorated.len(), "el decorado no cambia la paginación");
    // El decorado dibuja algo → el PNG difiere del folio sin viñeta.
    assert_ne!(plain[0].png, decorated[0].png, "la viñeta de folio debe cambiar el render");
    // Hojas de arcos distintos llevan viñetas distintas → difieren entre sí.
    let last = decorated.len() - 1;
    assert_ne!(decorated[0].png, decorated[last].png, "cada arco usa su propia viñeta");
}
