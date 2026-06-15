//! Verificación integral del backend PDF (krilla): activa TODAS las capacidades del
//! motor y compara contra el raster (PNG). Texto+runs, apertura (rótulo+capital),
//! folios espejo, insertos (rectangular objectFit:cover + silueta) con marco y caption,
//! y preview vs final (peso). Escribe /tmp/verify_*.{pdf,png} y reporta pesos/tiempos.
//!
//!   cargo run --release -p paged-rs --example verify_pdf

use paged_rs::engine::{RunStyle, StyledRun, Typesetter};
use paged_rs::folio::{BandConfig, Chapter, FieldKind, FolioConfig};
use paged_rs::layout::{CaptionSide, FrameSpec, FrameStyle, Gutter, ImageMode, ImageSpec, ObjectFit, PageConfig};
use paged_rs::opening::{Align, CapAlign, CapitalConfig, ElemKind, ElemStyle, LabelElement, OpeningConfig, ScapsScope};
use paged_rs::render::{render_document, render_document_pdf, ImageData, InsertInput, RenderOpts, SilParams};
use paged_rs::silhouette::{BlockMode, SilMode};
use std::time::Instant;
use tiny_skia::Pixmap;

const LOREM: &str = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat.";

fn decode(name: &str) -> (u32, u32, Vec<u8>) {
    let path = format!("{}/../{}", env!("CARGO_MANIFEST_DIR"), name);
    let pm = Pixmap::decode_png(&std::fs::read(&path).expect("read")).expect("decode");
    (pm.width(), pm.height(), pm.data().to_vec())
}

/// Downscale nearest a lado máximo (réplica simple del PREVIEW del comando).
fn downscale(w: u32, h: u32, rgba: &[u8], maxd: u32) -> (u32, u32, Vec<u8>) {
    let m = w.max(h);
    if m <= maxd {
        return (w, h, rgba.to_vec());
    }
    let s = maxd as f32 / m as f32;
    let (nw, nh) = (((w as f32 * s) as u32).max(1), ((h as f32 * s) as u32).max(1));
    let mut out = vec![0u8; (nw * nh * 4) as usize];
    for y in 0..nh {
        for x in 0..nw {
            let (sx, sy) = ((x * w / nw).min(w - 1), (y * h / nh).min(h - 1));
            let (si, di) = (((sy * w + sx) * 4) as usize, ((y * nw + x) * 4) as usize);
            out[di..di + 4].copy_from_slice(&rgba[si..si + 4]);
        }
    }
    (nw, nh, out)
}

fn st(bold: bool, italic: bool, underline: bool, strike: bool) -> RunStyle {
    RunStyle { bold, italic, underline, strike, ..Default::default() }
}

fn main() {
    let page = PageConfig { width: 760.0, height: 940.0, margin: 56.0, font_size: 18.0, line_height: 26.0, margins: Default::default() };
    let mut ts = Typesetter::new(page.font_size, page.line_height);

    // Folios espejo (exterior alterna par/impar) con running headers/footers.
    let band = BandConfig { left: FieldKind::BookTitle, center: FieldKind::ChapterTitle, right: FieldKind::PageNumber, mirror: true };
    let folio = FolioConfig {
        enabled: true, header_h: 38.0, footer_h: 34.0, number_start: 1, folio_size: 0.0,
        book_title: "Tipografía del Hueco".into(), author: "N. Maquetador".into(), fixed_text: String::new(),
        chapter_start_recto: false, hide_header_on_chapter_start: false, hide_footer_on_chapter_start: false,
        header: band, footer: band, uppercase: false, fixed_recto: String::new(), fixed_verso: String::new(), side: Default::default(),
    };

    // Apertura: rótulo (romano + filete + nombre) + capital colgante.
    let opening = OpeningConfig {
        enabled: true, sink: 10.0, label_gap: 22.0, show_folio: true,
        elements: vec![
            LabelElement { kind: ElemKind::Roman, text: String::new(), font_size: 48.0, style: ElemStyle::Normal, align: Align::Center, space_before: 2.0, space_after: 8.0 },
            LabelElement { kind: ElemKind::Rule, text: String::new(), font_size: 14.0, style: ElemStyle::Normal, align: Align::Center, space_before: 2.0, space_after: 8.0 },
            LabelElement { kind: ElemKind::Name, text: String::new(), font_size: 19.0, style: ElemStyle::SmallCaps, align: Align::Center, space_before: 2.0, space_after: 8.0 },
        ],
        capital: CapitalConfig { enabled: true, lines: 3, align: CapAlign::Drop, gutter: 10.0, font_size: 64.0, small_caps: ScapsScope::None },
    };

    // Capítulo 1 con RUNS (negrita/cursiva/subrayado/tachado). text == concat de runs.
    let runs = vec![
        StyledRun { text: "Había una vez un texto con estilos en línea: ".into(), style: st(false, false, false, false) },
        StyledRun { text: "negrita ".into(), style: st(true, false, false, false) },
        StyledRun { text: "cursiva ".into(), style: st(false, true, false, false) },
        StyledRun { text: "negrita-cursiva ".into(), style: st(true, true, false, false) },
        StyledRun { text: "subrayado ".into(), style: st(false, false, true, false) },
        StyledRun { text: "tachado ".into(), style: st(false, false, false, true) },
        StyledRun { text: "y vuelta al cuerpo regular para llenar varias líneas del párrafo de apertura. ".into(), style: st(false, false, false, false) },
    ];
    let body = std::iter::repeat(LOREM).take(30).collect::<Vec<_>>().join("\n\n");
    let runs_text: String = runs.iter().map(|r| r.text.clone()).collect();
    let ch1_text = format!("{runs_text}\n\n{body}");

    let chapters = vec![
        Chapter { title: "Estilos en línea".into(), text: ch1_text, lang: "es".into(), runs, section_title: String::new(), group_label: String::new(), show_in_toc: true, allow_capital: true, opening_number: None, opening_unnumbered: false },
        Chapter { title: "Imágenes".into(), text: body.clone(), lang: "es".into(), runs: vec![], section_title: String::new(), group_label: String::new(), show_in_toc: true, allow_capital: true, opening_number: None, opening_unnumbered: false },
        Chapter { title: "Silueta".into(), text: body.clone(), lang: "es".into(), runs: vec![], section_title: String::new(), group_label: String::new(), show_in_toc: true, allow_capital: true, opening_number: None, opening_unnumbered: false },
    ];

    let opts = RenderOpts { justify: true, hyphenate: true, widows: true, debug: false, paragraph_indent: 0.0, para_spacing_em: 0.4, smart_quotes: false, scene_break: Default::default(), print: Default::default(), scene_image: None, folio_ornaments: vec![], hanging_punct: false, baseline_grid: false, auto_gutter: None };

    // Imágenes: foto rectangular (opaca) y silueta (demonio, con alfa).
    let (fw, fh, foto) = decode("872c0175-4a51-40eb-a964-da276f37d9a3.png");
    let (sw, sh, demo) = decode("e785d71c-6a99-4dad-8819-03be096f8ab7.png");
    let (pfw, pfh, foto_prev) = downscale(fw, fh, &foto, 1000);
    let (psw, psh, demo_prev) = downscale(sw, sh, &demo, 1000);

    let mut frame = FrameSpec { style: FrameStyle::Scotch, offset: 8.0, thin: 1.5, thick: 4.0, sep: 3.0, thick_outside: true, bracket_len: 40.0, color: [35, 35, 42] };
    let foto_spec = ImageSpec { mode: ImageMode::Box, position: 5, w: 260.0, h: 200.0, pad_x: 0.0, pad_y: 0.0, gutter: Gutter::uniform(14.0), frame, caption_side: CaptionSide::Bottom, object_fit: ObjectFit::Cover, stack_dir: Default::default(), stack_gap: 16.0 };
    frame.style = FrameStyle::None;
    let sil_spec = ImageSpec { mode: ImageMode::Box, position: 6, w: 240.0, h: 240.0 * sh as f32 / sw as f32, pad_x: 0.0, pad_y: 0.0, gutter: Gutter::uniform(12.0), frame, caption_side: CaptionSide::None, object_fit: ObjectFit::Fill, stack_dir: Default::default(), stack_gap: 16.0 };

    // Insertos: foto en hoja 4 (cap.2), silueta en hoja 8 (aprox cap.3). Páginas físicas.
    fn mk<'a>(foto: (&'a [u8], u32, u32), demo: (&'a [u8], u32, u32), foto_spec: ImageSpec, sil_spec: ImageSpec) -> Vec<InsertInput<'a>> {
        vec![
            InsertInput { page: 4, spec: foto_spec, caption: "Figura 1 — foto a sangre (object-fit: cover).".into(), columns: false,
                image: Some(ImageData { rgba: foto.0, w: foto.1, h: foto.2 }), sil: None },
            InsertInput { page: 8, spec: sil_spec, caption: String::new(), columns: false,
                image: Some(ImageData { rgba: demo.0, w: demo.1, h: demo.2 }),
                sil: Some(SilParams { threshold: 128, swap: 10.0, mode: SilMode::A, epsilon: 2.0, infiltrate: false, block: BlockMode::Auto }) },
        ]
    }

    // --- PDF FINAL (imágenes a resolución completa) ---
    let t = Instant::now();
    let pdf_final = render_document_pdf(&mut ts, &page, &opts, &chapters, &folio, &opening, &[], &mk((&foto, fw, fh), (&demo, sw, sh), foto_spec, sil_spec), &[], &[], &Default::default()).unwrap();
    let ms_final = t.elapsed().as_secs_f64() * 1000.0;
    std::fs::write("/tmp/verify_final.pdf", &pdf_final).unwrap();

    // --- PDF PREVIEW (imágenes reducidas ~1000px) ---
    let t = Instant::now();
    let pdf_prev = render_document_pdf(&mut ts, &page, &opts, &chapters, &folio, &opening, &[], &mk((&foto_prev, pfw, pfh), (&demo_prev, psw, psh), foto_spec, sil_spec), &[], &[], &Default::default()).unwrap();
    let ms_prev = t.elapsed().as_secs_f64() * 1000.0;
    std::fs::write("/tmp/verify_preview.pdf", &pdf_prev).unwrap();

    // --- PNG (raster) de las mismas hojas, para comparar fidelidad ---
    let png_pages = render_document(&mut ts, &page, &opts, &chapters, &folio, &opening, &[], &mk((&foto, fw, fh), (&demo, sw, sh), foto_spec, sil_spec), &[], &[]).unwrap();
    for n in [1usize, 4, 8] {
        if let Some(p) = png_pages.get(n - 1) {
            std::fs::write(format!("/tmp/verify_png_p{n}.png"), &p.png).unwrap();
        }
    }

    println!("=== VERIFICACIÓN PDF (krilla) ===");
    println!("hojas (PNG):        {}", png_pages.len());
    println!("foto: {fw}x{fh} → preview {pfw}x{pfh}   demonio: {sw}x{sh} → preview {psw}x{psh}");
    println!("PDF FINAL:    {:.2} MB  ({:.0} ms)", pdf_final.len() as f64 / 1_048_576.0, ms_final);
    println!("PDF PREVIEW:  {:.2} MB  ({:.0} ms)", pdf_prev.len() as f64 / 1_048_576.0, ms_prev);
    println!("preview/final ratio peso: {:.1}%", 100.0 * pdf_prev.len() as f64 / pdf_final.len() as f64);
}
