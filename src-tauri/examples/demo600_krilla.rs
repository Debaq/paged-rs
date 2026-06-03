//! Demo a escala con krilla: 600 páginas con fuente embebida. Mismo test que
//! demo600_pdf (printpdf) para comparar peso/tiempo/fidelidad de frente.
//! Correr: `cargo run --release -p paged-rs --example demo600_krilla`

use krilla::Document;
use krilla::geom::Point;
use krilla::page::PageSettings;
use krilla::text::{Font, TextDirection};
use std::fs;
use std::sync::Arc;
use std::time::Instant;

const LOREM: &str = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat. Duis aute irure dolor in reprehenderit in voluptate velit esse cillum dolore eu fugiat nulla pariatur. Excepteur sint occaecat cupidatat non proident, sunt in culpa qui officia deserunt mollit anim id est laborum.";

const PAGES: usize = 600;
const LINES_PER_PAGE: usize = 34;
const WORDS_PER_LINE: usize = 12;

fn main() {
    let t0 = Instant::now();
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../fonts");
    let bytes = fs::read(format!("{dir}/AmazonEndure-Book.otf")).unwrap();
    let font = Font::new(Arc::new(bytes).into(), 0).expect("parse OTF");

    let words: Vec<&str> = LOREM.split_whitespace().collect();
    let lines: Vec<String> = (0..LINES_PER_PAGE)
        .map(|i| {
            let start = (i * WORDS_PER_LINE) % words.len();
            (0..WORDS_PER_LINE).map(|k| words[(start + k) % words.len()]).collect::<Vec<_>>().join(" ")
        })
        .collect();

    // mm → pt (krilla trabaja en pt). 148x210 mm.
    let (w, h) = (148.0 * 72.0 / 25.4, 210.0 * 72.0 / 25.4);

    let mut document = Document::new();
    for p in 0..PAGES {
        let mut page = document.start_page_with(PageSettings::from_wh(w, h).unwrap());
        let mut surface = page.surface();
        surface.draw_text(Point::from_xy(56.0, 30.0), font.clone(), 9.0, &format!("— {} —", p + 1), false, TextDirection::Auto);
        let mut y = 55.0_f32;
        for line in &lines {
            surface.draw_text(Point::from_xy(56.0, y), font.clone(), 10.5, line, false, TextDirection::Auto);
            y += 14.0;
        }
        surface.finish();
        page.finish();
    }
    let t_build = t0.elapsed();

    let t1 = Instant::now();
    let pdf = document.finish().unwrap();
    let t_save = t1.elapsed();

    fs::write("/tmp/demo600_krilla.pdf", &pdf).unwrap();
    let mb = pdf.len() as f64 / 1_048_576.0;
    println!("=== DEMO 600 PÁGINAS (krilla) ===");
    println!("build:        {:.0} ms", t_build.as_secs_f64() * 1000.0);
    println!("finish:       {:.0} ms", t_save.as_secs_f64() * 1000.0);
    println!("total:        {:.0} ms", t0.elapsed().as_secs_f64() * 1000.0);
    println!("PESO PDF:     {:.2} MB  ({} bytes)", mb, pdf.len());
    println!("por página:   {:.1} KB", pdf.len() as f64 / 1024.0 / PAGES as f64);
}
