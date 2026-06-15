//! Micro-bench de `paginate()` (solo layout, sin dibujar) sobre un documento
//! pesado en guionado. Aísla el efecto de P3 (break temprano) + P5 (cache de guionado).
//! Correr: `cargo run --release -p paged-rs --example bench_paginate`

use paged_rs::engine::Typesetter;
use paged_rs::folio::{BandConfig, Chapter, FieldKind, FolioConfig};
use paged_rs::layout::PageConfig;
use paged_rs::opening::{CapAlign, CapitalConfig, OpeningConfig, ScapsScope};
use paged_rs::render::{paginate, RenderOpts};
use std::time::Instant;

const LOREM: &str = "La paginación tipográfica del otorrinolaringólogo exige una justificación impecable: el electroencefalografista anticonstitucionalmente meticuloso comprueba que el paralelepípedo esternocleidomastoideo y el desoxirribonucleico no desbordan la columna ni abren ríos de espacio entre las palabras de cada renglón del párrafo en Constantinopla, repetido para forzar muchísimo guionado en una mancha estrecha que parte palabras larguísimas constantemente.";

fn main() {
    // Columna estrecha + fuente grande ⇒ mucho guionado por línea.
    let page = PageConfig { width: 360.0, height: 640.0, margin: 40.0, font_size: 17.0, line_height: 24.0, margins: Default::default() };
    let mut ts = Typesetter::new(page.font_size, page.line_height);

    let band = BandConfig { left: FieldKind::None, center: FieldKind::None, right: FieldKind::PageNumber, mirror: true };
    let folio = FolioConfig {
        enabled: true, header_h: 0.0, footer_h: 30.0, number_start: 1, folio_size: 0.0,
        book_title: "Bench".into(), author: "".into(), fixed_text: String::new(),
        chapter_start_recto: true, hide_header_on_chapter_start: false, hide_footer_on_chapter_start: false,
        header: band, footer: band, uppercase: false, fixed_recto: String::new(), fixed_verso: String::new(), side: Default::default(),
    };
    let opening = OpeningConfig { enabled: false, sink: 0.0, label_gap: 0.0, show_folio: true, elements: vec![], capital: CapitalConfig { enabled: false, lines: 3, align: CapAlign::Drop, gutter: 8.0, font_size: 60.0, small_caps: ScapsScope::None } };
    let opts = RenderOpts { justify: true, hyphenate: true, widows: true, debug: false, paragraph_indent: 18.0, para_spacing_em: 0.35, smart_quotes: false, scene_break: Default::default(), print: Default::default(), scene_image: None, folio_ornaments: vec![], hanging_punct: false, baseline_grid: false, auto_gutter: None };

    let body = std::iter::repeat(LOREM).take(40).collect::<Vec<_>>().join("\n\n");
    let chapters: Vec<Chapter> = (0..8).map(|i| Chapter { title: format!("Cap {}", i + 1), text: body.clone(), lang: "es".into(), runs: vec![], section_title: String::new(), group_label: String::new(), show_in_toc: true, allow_capital: true, opening_number: None, opening_unnumbered: false }).collect();

    // Warmup + medición.
    let spans = paginate(&mut ts, &page, &opts, &chapters, &folio, &opening, &[], &[]);
    let total: usize = spans.iter().map(|s| s.page_count).sum();

    let iters = 20;
    paged_rs::engine::prof::reset();
    let t = Instant::now();
    for _ in 0..iters {
        let s = paginate(&mut ts, &page, &opts, &chapters, &folio, &opening, &[], &[]);
        std::hint::black_box(&s);
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0 / iters as f64;
    println!("paginate: {:.1} ms/iter ({} caps, {} hojas, {} iters)", ms, chapters.len(), total, iters);
    println!("prof (acumulado {iters} iters): {}", paged_rs::engine::prof::report());
}
