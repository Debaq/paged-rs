//! Demo a escala: 600 páginas PDF con la fuente embebida. Mide peso + tiempo y
//! lo contrasta con el costo del camino PNG actual (raster por hoja).
//! Correr: `cargo run --release -p paged-rs --example demo600_pdf`

use printpdf::*;
use std::fs;
use std::time::Instant;

const LOREM: &str = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat. Duis aute irure dolor in reprehenderit in voluptate velit esse cillum dolore eu fugiat nulla pariatur. Excepteur sint occaecat cupidatat non proident, sunt in culpa qui officia deserunt mollit anim id est laborum.";

const PAGES: usize = 600;
const LINES_PER_PAGE: usize = 34;
const WORDS_PER_LINE: usize = 12;

fn main() {
    let t0 = Instant::now();
    let mut fwarn: Vec<PdfFontParseWarning> = Vec::new();
    let mut doc = PdfDocument::new("demo-600");

    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../fonts");
    let bytes = fs::read(format!("{dir}/AmazonEndure-Book.otf")).unwrap();
    let font = ParsedFont::from_bytes(&bytes, 0, &mut fwarn).expect("parse OTF");
    let font_id = doc.add_font(&font);

    // Banco de líneas (palabras del lorem cortadas a WORDS_PER_LINE).
    let words: Vec<&str> = LOREM.split_whitespace().collect();
    let lines: Vec<String> = (0..LINES_PER_PAGE)
        .map(|i| {
            let start = (i * WORDS_PER_LINE) % words.len();
            (0..WORDS_PER_LINE).map(|k| words[(start + k) % words.len()]).collect::<Vec<_>>().join(" ")
        })
        .collect();

    let (w, h) = (Mm(148.0), Mm(210.0));
    let ink = Color::Rgb(Rgb { r: 0.08, g: 0.08, b: 0.1, icc_profile: None });

    let mut pages = Vec::with_capacity(PAGES);
    for p in 0..PAGES {
        let mut ops = Vec::with_capacity(LINES_PER_PAGE * 4 + 2);
        ops.push(Op::SetFillColor { col: ink.clone() });
        let mut y = 195.0_f32;
        // Folio simple arriba.
        ops.push(Op::StartTextSection);
        ops.push(Op::SetFont { font: PdfFontHandle::External(font_id.clone()), size: Pt(9.0) });
        ops.push(Op::SetTextCursor { pos: Point { x: Mm(20.0).into(), y: Mm(200.0).into() } });
        ops.push(Op::ShowText { items: vec![TextItem::Text(format!("— {} —", p + 1))] });
        ops.push(Op::EndTextSection);
        for line in &lines {
            ops.push(Op::StartTextSection);
            ops.push(Op::SetFont { font: PdfFontHandle::External(font_id.clone()), size: Pt(10.5) });
            ops.push(Op::SetTextCursor { pos: Point { x: Mm(20.0).into(), y: Mm(y).into() } });
            ops.push(Op::ShowText { items: vec![TextItem::Text(line.clone())] });
            ops.push(Op::EndTextSection);
            y -= 5.0;
        }
        pages.push(PdfPage::new(w, h, ops));
    }
    let t_build = t0.elapsed();

    let t1 = Instant::now();
    let mut warnings: Vec<PdfWarnMsg> = Vec::new();
    let pdf = doc.with_pages(pages).save(&PdfSaveOptions::default(), &mut warnings);
    let t_save = t1.elapsed();

    fs::write("/tmp/demo600.pdf", &pdf).unwrap();

    let mb = pdf.len() as f64 / 1_048_576.0;
    println!("=== DEMO 600 PÁGINAS (printpdf) ===");
    println!("páginas:      {PAGES}");
    println!("build ops:    {:.0} ms", t_build.as_secs_f64() * 1000.0);
    println!("save/encode:  {:.0} ms", t_save.as_secs_f64() * 1000.0);
    println!("total:        {:.0} ms", t0.elapsed().as_secs_f64() * 1000.0);
    println!("PESO PDF:     {:.2} MB  ({} bytes)", mb, pdf.len());
    println!("por página:   {:.1} KB", pdf.len() as f64 / 1024.0 / PAGES as f64);
    println!();
    // Contraste PNG: una hoja 760x940 RGBA cruda = 2.86 MB; el PNG comprimido típico
    // de texto ~30-120 KB. base64 (lo que viaja al webview) infla +33%.
    let png_each_kb = 70.0_f64; // estimación conservadora de hoja de texto
    let png_total_b64 = png_each_kb * 1.33 * PAGES as f64 / 1024.0;
    println!("Contraste camino PNG (estimado, texto):");
    println!("  ~{:.0} KB/hoja PNG → 600 hojas base64 ≈ {:.0} MB en el DOM", png_each_kb, png_total_b64);
}
