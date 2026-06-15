//! Inserto REPETIDO (motivo): un adorno que se dibuja en CADA hoja del libro, anclado a
//! la esquina superior exterior (se espeja por paridad). Decoración pura: no toca el flujo.
//! Correr: `cargo run -p paged-rs --example running_insert`  ->  /tmp/run-*.png

use paged_rs::engine::Typesetter;
use paged_rs::folio::{BandConfig, Chapter, FieldKind, FolioConfig};
use paged_rs::layout::{CaptionSide, FrameSpec, FrameStyle, Gutter, ImageMode, ImageSpec, ObjectFit, PageConfig};
use paged_rs::opening::{CapAlign, CapitalConfig, OpeningConfig, ScapsScope};
use paged_rs::render::{render_document, ImageData, RenderOpts, RunningInput};
use paged_rs::running::{RunScope, RunningInsert};
use tiny_skia::Pixmap;

const LOREM: &str = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat.";

fn main() {
    let page = PageConfig { width: 760.0, height: 940.0, margin: 64.0, font_size: 18.0, line_height: 26.0, margins: Default::default() };
    let mut ts = Typesetter::new(page.font_size, page.line_height);

    let band = BandConfig { left: FieldKind::None, center: FieldKind::None, right: FieldKind::PageNumber, mirror: true };
    let folio = FolioConfig {
        enabled: true, header_h: 38.0, footer_h: 34.0, number_start: 1, folio_size: 0.0,
        book_title: "Motivo".into(), author: "Autor".into(), fixed_text: String::new(),
        chapter_start_recto: false, hide_header_on_chapter_start: false, hide_footer_on_chapter_start: false,
        header: band, footer: band, uppercase: false, fixed_recto: String::new(), fixed_verso: String::new(), side: Default::default(),
    };
    let opening = OpeningConfig { enabled: false, sink: 0.0, label_gap: 0.0, show_folio: true, elements: vec![], capital: CapitalConfig { enabled: false, lines: 3, align: CapAlign::Drop, gutter: 8.0, font_size: 60.0, small_caps: ScapsScope::None } };
    let opts = RenderOpts { justify: true, hyphenate: true, widows: true, debug: false, paragraph_indent: 0.0, para_spacing_em: 0.4, smart_quotes: false, scene_break: Default::default(), print: Default::default(), scene_image: None, folio_ornaments: vec![], hanging_punct: false, baseline_grid: false, auto_gutter: None };

    let text = std::iter::repeat(LOREM).take(16).collect::<Vec<_>>().join("\n\n");
    let chapters = vec![Chapter { title: "Capítulo único".into(), text, lang: "es".into(), runs: vec![], section_title: String::new(), group_label: String::new(), show_in_toc: true, allow_capital: true, opening_number: None, opening_unnumbered: false }];

    // Motivo: adorno chico anclado arriba-exterior (posición 3 = arriba-derecha en recto,
    // se espeja a arriba-izquierda en verso). Box + Contain, sin marco.
    let motif = "e785d71c-6a99-4dad-8819-03be096f8ab7.png";
    let (mw, mh, mrgba) = {
        let path = format!("{}/../{}", env!("CARGO_MANIFEST_DIR"), motif);
        let pm = Pixmap::decode_png(&std::fs::read(&path).expect("read motif")).expect("decode motif");
        (pm.width(), pm.height(), pm.data().to_vec())
    };
    let spec = ImageSpec {
        mode: ImageMode::Box, position: 3, w: 70.0, h: 70.0, pad_x: 0.0, pad_y: 0.0,
        gutter: Gutter::uniform(0.0),
        frame: FrameSpec { style: FrameStyle::None, offset: 0.0, thin: 1.5, thick: 4.0, sep: 3.0, thick_outside: true, bracket_len: 40.0, color: [0, 0, 0] },
        caption_side: CaptionSide::None, object_fit: ObjectFit::Contain,
        stack_dir: Default::default(), stack_gap: 16.0,
    };
    let running = vec![RunningInput {
        cfg: RunningInsert { spec, image_src: String::new(), scope: RunScope::Book, skip_chapter_start: false },
        image: Some(ImageData { rgba: &mrgba, w: mw, h: mh }),
    }];

    let pngs = render_document(&mut ts, &page, &opts, &chapters, &folio, &opening, &[], &[], &[], &running).unwrap();
    for (i, p) in pngs.iter().enumerate() {
        std::fs::write(format!("/tmp/run-{}.png", i + 1), &p.png).unwrap();
    }
    println!("running: {} hojas con motivo repetido", pngs.len());
}
