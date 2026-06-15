//! Render INCREMENTAL por capítulo. La idea: editar un capítulo re-renderiza SOLO sus
//! ~N hojas (rápido), no el libro entero. Como el siguiente capítulo está a N hojas de
//! distancia, hay tiempo de sobra para resolver antes de que el lector llegue ahí.
//!
//!   cargo run --release -p paged-rs --example per_chapter_pdf

use paged_rs::engine::Typesetter;
use paged_rs::folio::{BandConfig, Chapter, FieldKind, FolioConfig};
use paged_rs::layout::PageConfig;
use paged_rs::opening::{CapAlign, CapitalConfig, OpeningConfig, ScapsScope};
use paged_rs::render::{paginate, render_chapter_pdf, render_document_pdf, RenderOpts};
use std::time::Instant;

const LOREM: &str = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat. Duis aute irure dolor in reprehenderit in voluptate velit esse cillum dolore eu fugiat nulla pariatur.";

fn main() {
    let page = PageConfig { width: 760.0, height: 940.0, margin: 56.0, font_size: 18.0, line_height: 26.0, margins: Default::default() };
    let mut ts = Typesetter::new(page.font_size, page.line_height);
    let band = BandConfig { left: FieldKind::BookTitle, center: FieldKind::ChapterTitle, right: FieldKind::PageNumber, mirror: true };
    let folio = FolioConfig { enabled: true, header_h: 38.0, footer_h: 34.0, number_start: 1, folio_size: 0.0, book_title: "Libro".into(), author: "Autor".into(), fixed_text: String::new(), chapter_start_recto: false, hide_header_on_chapter_start: false, hide_footer_on_chapter_start: false, header: band, footer: band, uppercase: false, fixed_recto: String::new(), fixed_verso: String::new(), side: Default::default() };
    let opening = OpeningConfig { enabled: false, sink: 0.0, label_gap: 0.0, show_folio: true, elements: vec![], capital: CapitalConfig { enabled: false, lines: 3, align: CapAlign::Drop, gutter: 8.0, font_size: 60.0, small_caps: ScapsScope::None } };
    let opts = RenderOpts { justify: true, hyphenate: true, widows: true, debug: false, paragraph_indent: 0.0, para_spacing_em: 0.4, smart_quotes: false, scene_break: Default::default(), print: Default::default(), scene_image: None, folio_ornaments: vec![], hanging_punct: false, baseline_grid: false, auto_gutter: None };

    let body = std::iter::repeat(LOREM).take(40).collect::<Vec<_>>().join("\n\n");
    let chapters: Vec<Chapter> = (0..8).map(|i| Chapter { title: format!("Capítulo {}", i + 1), text: body.clone(), lang: "es".into(), runs: vec![], section_title: String::new(), group_label: String::new(), show_in_toc: true, allow_capital: true, opening_number: None, opening_unnumbered: false }).collect();

    // 1) Offsets por capítulo (barato, solo layout).
    let spans = paginate(&mut ts, &page, &opts, &chapters, &folio, &opening, &[], &[]);
    let total: usize = spans.iter().map(|s| s.page_count).sum();
    println!("=== RENDER POR CAPÍTULO ===");
    println!("libro: {} capítulos, {} hojas\n", spans.len(), total);

    // 2) Libro entero (lo que hacía el editor en cada edición — lento).
    let t = Instant::now();
    let whole = render_document_pdf(&mut ts, &page, &opts, &chapters, &folio, &opening, &[], &[], &[], &[], &Default::default()).unwrap();
    let ms_whole = t.elapsed().as_secs_f64() * 1000.0;
    println!("LIBRO ENTERO:  {} hojas  {:.0} ms  {:.2} MB", total, ms_whole, whole.len() as f64 / 1_048_576.0);

    // 3) Cada capítulo a su propio PDF, arrancando en su folio real.
    let mut ms_each = Vec::new();
    for (i, s) in spans.iter().enumerate() {
        let t = Instant::now();
        let pdf = render_chapter_pdf(&mut ts, &page, &opts, &chapters[i], &folio, &opening, &[], s.start_number, s.start_physical).unwrap();
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        ms_each.push(ms);
        std::fs::write(format!("/tmp/chap_{}.pdf", i + 1), &pdf).unwrap();
        println!("  cap {} (folio {}, {} hojas): {:.0} ms", i + 1, s.start_number, s.page_count, ms);
    }

    // 4) Simula una edición: re-render SOLO del capítulo 3.
    let t = Instant::now();
    let _ = render_chapter_pdf(&mut ts, &page, &opts, &chapters[2], &folio, &opening, &[], spans[2].start_number, spans[2].start_physical).unwrap();
    let ms_edit = t.elapsed().as_secs_f64() * 1000.0;

    let avg = ms_each.iter().sum::<f64>() / ms_each.len() as f64;
    println!("\nEdición de 1 capítulo: {:.0} ms  (vs {:.0} ms libro entero = {:.0}x más rápido)", ms_edit, ms_whole, ms_whole / ms_edit);
    println!("promedio por capítulo: {:.0} ms", avg);
}
