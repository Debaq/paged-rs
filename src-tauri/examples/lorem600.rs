//! DESECHABLE: render headless de ~600 páginas de lorem (valida el motor a escala).
use paged_rs::engine::Typesetter;
use paged_rs::folio::{BandConfig, Chapter, FieldKind, FolioConfig};
use paged_rs::layout::PageConfig;
use paged_rs::opening::{CapAlign, CapitalConfig, OpeningConfig, ScapsScope};
use paged_rs::render::{render_document, RenderOpts};
use std::time::Instant;
const LOREM: &str = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat. Duis aute irure dolor in reprehenderit in voluptate velit esse cillum dolore eu fugiat nulla pariatur. Excepteur sint occaecat cupidatat non proident, sunt in culpa qui officia deserunt mollit anim id est laborum.";
fn main() {
    let page = PageConfig { width: 760.0, height: 940.0, margin: 56.0, font_size: 18.0, line_height: 26.0, margins: Default::default() };
    let mut ts = Typesetter::new(page.font_size, page.line_height);
    let band = BandConfig { left: FieldKind::None, center: FieldKind::None, right: FieldKind::None, mirror: false };
    let folio = FolioConfig { enabled: false, header_h: 0.0, footer_h: 0.0, number_start: 1, folio_size: 0.0, book_title: String::new(), author: String::new(), fixed_text: String::new(), chapter_start_recto: false, hide_header_on_chapter_start: false, hide_footer_on_chapter_start: false, header: band, footer: band, uppercase: false, fixed_recto: String::new(), fixed_verso: String::new(), side: Default::default() };
    let opening = OpeningConfig { enabled: false, sink: 0.0, label_gap: 0.0, show_folio: true, elements: vec![], capital: CapitalConfig { enabled: false, lines: 3, align: CapAlign::Drop, gutter: 8.0, font_size: 60.0, small_caps: ScapsScope::None } };
    let opts = RenderOpts { justify: true, hyphenate: true, widows: true, debug: false, paragraph_indent: 0.0, para_spacing_em: 0.4, smart_quotes: false, scene_break: Default::default(), print: Default::default(), scene_image: None, folio_ornaments: vec![], hanging_punct: false, baseline_grid: false, auto_gutter: None };
    let text = std::iter::repeat(LOREM).take(330).collect::<Vec<_>>().join("\n\n");
    let chapters: Vec<Chapter> = (0..8).map(|i| Chapter { title: format!("Cap {i}"), text: text.clone(), lang: "es".into(), runs: vec![], section_title: String::new(), group_label: String::new(), show_in_toc: true, allow_capital: true, opening_number: None, opening_unnumbered: false }).collect();
    let t = Instant::now();
    let pages = render_document(&mut ts, &page, &opts, &chapters, &folio, &opening, &[], &[], &[], &[]).unwrap();
    println!("LOREM render: {} páginas en {:.0} ms", pages.len(), t.elapsed().as_secs_f64()*1000.0);
}
