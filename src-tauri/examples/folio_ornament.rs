//! Folio decorado: una viñeta por arco detrás del número de página (el nº va encima,
//! centrado en el hueco). Se elige por `Chapter.group_label`.
//! Correr: `cargo run -p paged-rs --example folio_ornament` → /tmp/folio-orn-*.png

use paged_rs::engine::Typesetter;
use paged_rs::folio::{BandConfig, Chapter, FieldKind, FolioConfig};
use paged_rs::layout::PageConfig;
use paged_rs::opening::{CapAlign, CapitalConfig, OpeningConfig, ScapsScope};
use paged_rs::render::{render_document, FolioOrnament, RenderOpts, SceneImage};

const LOREM: &str = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat.";

fn img(path: &str) -> Option<SceneImage> {
    let full = format!("{}/../{}", env!("CARGO_MANIFEST_DIR"), path);
    tiny_skia::Pixmap::decode_png(&std::fs::read(&full).ok()?)
        .ok()
        .map(|pm| SceneImage { rgba: pm.data().to_vec(), w: pm.width(), h: pm.height() })
}

fn main() {
    let page = PageConfig { width: 432.0, height: 648.0, margin: 54.0, font_size: 15.0, line_height: 22.0, margins: Default::default() };
    let mut ts = Typesetter::new(page.font_size, page.line_height);

    // Folio centrado al pie: el número va en el centro → la viñeta se centra ahí detrás.
    let band = BandConfig { left: FieldKind::None, center: FieldKind::PageNumber, right: FieldKind::None, mirror: false };
    let folio = FolioConfig {
        enabled: true, header_h: 0.0, footer_h: 40.0, number_start: 1, folio_size: 0.0,
        book_title: "Tomo".into(), author: "".into(), fixed_text: String::new(),
        chapter_start_recto: false, hide_header_on_chapter_start: false, hide_footer_on_chapter_start: false,
        header: band, footer: band, uppercase: false, fixed_recto: String::new(), fixed_verso: String::new(), side: Default::default(),
    };
    let opening = OpeningConfig { enabled: false, sink: 0.0, label_gap: 0.0, show_folio: true, elements: vec![], capital: CapitalConfig { enabled: false, lines: 3, align: CapAlign::Drop, gutter: 8.0, font_size: 60.0, small_caps: ScapsScope::None } };

    let body = std::iter::repeat(LOREM).take(8).collect::<Vec<_>>().join("\n\n");
    // 2 arcos con distinta viñeta de folio.
    let chapters: Vec<Chapter> = (0..4)
        .map(|i| {
            let arc = if i < 2 { "Primer arco" } else { "Segundo arco" };
            Chapter { title: format!("Capítulo {}", i + 1), text: body.clone(), lang: "es".into(), runs: vec![], section_title: arc.into(), group_label: arc.into(), show_in_toc: true, allow_capital: true, opening_number: None, opening_unnumbered: false }
        })
        .collect();

    // Una viñeta por arco (distinta imagen). Si falta el PNG, ese arco va sin decorado.
    let mut ornaments = Vec::new();
    if let Some(i) = img("e785d71c-6a99-4dad-8819-03be096f8ab7.png") {
        ornaments.push(FolioOrnament { group_label: "Primer arco".into(), image: i, width: 54.0, height: 30.0 });
    }
    if let Some(i) = img("872c0175-4a51-40eb-a964-da276f37d9a3.png") {
        ornaments.push(FolioOrnament { group_label: "Segundo arco".into(), image: i, width: 54.0, height: 30.0 });
    }

    let opts = RenderOpts {
        justify: true, hyphenate: true, widows: true, debug: false, paragraph_indent: 18.0,
        para_spacing_em: 0.3, smart_quotes: true, scene_break: Default::default(),
        print: Default::default(), scene_image: None, folio_ornaments: ornaments,
        hanging_punct: false, baseline_grid: false, auto_gutter: None,
    };

    let pngs = render_document(&mut ts, &page, &opts, &chapters, &folio, &opening, &[], &[], &[], &[]).unwrap();
    std::fs::write("/tmp/folio-orn-1.png", &pngs[0].png).unwrap();
    let last = pngs.len() - 1;
    std::fs::write("/tmp/folio-orn-last.png", &pngs[last].png).unwrap();
    println!("folio_ornament: {} hojas (viñeta por arco detrás del folio)", pngs.len());
}
