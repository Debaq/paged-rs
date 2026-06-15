//! Reproduce el caso del editor vivo: un inserto "box" (sin silueta, image:None) en la
//! hoja 2, debug on. ¿Aparece la caja azul placeholder en el PDF? Rasteriza pág 2.
use paged_rs::engine::Typesetter;
use paged_rs::folio::{BandConfig, Chapter, FieldKind, FolioConfig};
use paged_rs::layout::{CaptionSide, FrameSpec, FrameStyle, Gutter, ImageMode, ImageSpec, ObjectFit, PageConfig};
use paged_rs::opening::{CapAlign, CapitalConfig, OpeningConfig, ScapsScope};
use paged_rs::render::{render_document_pdf, InsertInput, RenderOpts};

const LOREM: &str = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat.";

fn main() {
    let page = PageConfig { width: 760.0, height: 940.0, margin: 56.0, font_size: 18.0, line_height: 26.0, margins: Default::default() };
    let mut ts = Typesetter::new(page.font_size, page.line_height);
    let band = BandConfig { left: FieldKind::BookTitle, center: FieldKind::ChapterTitle, right: FieldKind::PageNumber, mirror: true };
    let folio = FolioConfig { enabled: true, header_h: 38.0, footer_h: 34.0, number_start: 1, folio_size: 0.0, book_title: "T".into(), author: "A".into(), fixed_text: String::new(), chapter_start_recto: false, hide_header_on_chapter_start: false, hide_footer_on_chapter_start: false, header: band, footer: band, uppercase: false, fixed_recto: String::new(), fixed_verso: String::new(), side: Default::default() };
    let opening = OpeningConfig { enabled: false, sink: 0.0, label_gap: 0.0, show_folio: true, elements: vec![], capital: CapitalConfig { enabled: false, lines: 3, align: CapAlign::Drop, gutter: 8.0, font_size: 60.0, small_caps: ScapsScope::None } };
    let opts = RenderOpts { justify: true, hyphenate: true, widows: true, debug: true, paragraph_indent: 0.0, para_spacing_em: 0.4, smart_quotes: false, scene_break: Default::default(), print: Default::default(), scene_image: None, folio_ornaments: vec![], hanging_punct: false, baseline_grid: false, auto_gutter: None };
    let text = std::iter::repeat(LOREM).take(40).collect::<Vec<_>>().join("\n\n");
    let chapters = vec![Chapter { title: "Uno".into(), text, lang: "es".into(), runs: vec![], section_title: String::new(), group_label: String::new(), show_in_toc: true, allow_capital: true, opening_number: None, opening_unnumbered: false }];

    let mut fr = FrameSpec { style: FrameStyle::Scotch, offset: 8.0, thin: 1.5, thick: 4.0, sep: 3.0, thick_outside: true, bracket_len: 40.0, color: [35, 35, 42] };
    let spec = ImageSpec { mode: ImageMode::Box, position: 5, w: 240.0, h: 180.0, pad_x: 0.0, pad_y: 0.0, gutter: Gutter::uniform(14.0), frame: fr, caption_side: CaptionSide::None, object_fit: ObjectFit::Fill, stack_dir: Default::default(), stack_gap: 16.0 };
    fr.style = FrameStyle::None;
    let inserts = vec![InsertInput { page: 2, spec, caption: String::new(), columns: false, image: None, sil: None }];

    let pdf = render_document_pdf(&mut ts, &page, &opts, &chapters, &folio, &opening, &[], &inserts, &[], &[], &Default::default()).unwrap();
    std::fs::write("/tmp/repro_box.pdf", &pdf).unwrap();
    println!("repro_box.pdf escrito ({} bytes)", pdf.len());
}
