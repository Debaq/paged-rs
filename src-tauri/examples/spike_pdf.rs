//! Spike: ¿printpdf 0.9 embebe nuestras OTF (outlines CFF) y sale texto nítido?
//! Genera /tmp/spike.pdf con: texto en las 4 faces, un rect relleno y una imagen real.
//! Correr: `cargo run -p paged-rs --example spike_pdf` y abrir /tmp/spike.pdf.

use printpdf::*;
use std::fs;

fn load_font(doc: &mut PdfDocument, path: &str, warnings: &mut Vec<PdfFontParseWarning>) -> FontId {
    let bytes = fs::read(path).unwrap_or_else(|e| panic!("leer {path}: {e}"));
    let font = ParsedFont::from_bytes(&bytes, 0, warnings)
        .unwrap_or_else(|| panic!("parsear {path} (¿CFF no soportado?)"));
    doc.add_font(&font)
}

fn text_line(font: &FontId, size: f32, x: f32, y: f32, s: &str) -> Vec<Op> {
    vec![
        Op::StartTextSection,
        Op::SetFont { font: PdfFontHandle::External(font.clone()), size: Pt(size) },
        Op::SetFillColor { col: Color::Rgb(Rgb { r: 0.08, g: 0.08, b: 0.1, icc_profile: None }) },
        Op::SetTextCursor { pos: Point { x: Mm(x).into(), y: Mm(y).into() } },
        Op::ShowText { items: vec![TextItem::Text(s.to_string())] },
        Op::EndTextSection,
    ]
}

fn main() {
    let mut warnings: Vec<PdfWarnMsg> = Vec::new();
    let mut fwarn: Vec<PdfFontParseWarning> = Vec::new();
    let mut doc = PdfDocument::new("spike-pdf");

    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../fonts");
    let regular = load_font(&mut doc, &format!("{dir}/AmazonEndure-Book.otf"), &mut fwarn);
    let bold = load_font(&mut doc, &format!("{dir}/AmazonEndure-SemiBold.otf"), &mut fwarn);
    let italic = load_font(&mut doc, &format!("{dir}/AmazonEndure-BookItalic.otf"), &mut fwarn);
    let bolditalic = load_font(&mut doc, &format!("{dir}/AmazonEndure-SemiBoldItalic.otf"), &mut fwarn);

    let (w, h) = (Mm(148.0), Mm(210.0));

    // Página 1: las 4 faces.
    let mut ops = Vec::new();
    ops.extend(text_line(&regular, 14.0, 20.0, 185.0, "AmazonEndure Book — Había una vez, en un reino lejano."));
    ops.extend(text_line(&bold, 14.0, 20.0, 170.0, "SemiBold — el guardián del puente cobraba peaje."));
    ops.extend(text_line(&italic, 14.0, 20.0, 155.0, "Book Italic — nadie recordaba su rostro."));
    ops.extend(text_line(&bolditalic, 14.0, 20.0, 140.0, "SemiBold Italic — pero todos temían su voz."));
    // Rect relleno (marco simulado).
    ops.push(Op::SetFillColor { col: Color::Rgb(Rgb { r: 0.27, g: 0.51, b: 0.71, icc_profile: None }) });
    ops.push(Op::DrawPolygon {
        polygon: Polygon {
            rings: vec![PolygonRing {
                points: vec![
                    LinePoint { p: Point { x: Mm(20.0).into(), y: Mm(60.0).into() }, bezier: false },
                    LinePoint { p: Point { x: Mm(128.0).into(), y: Mm(60.0).into() }, bezier: false },
                    LinePoint { p: Point { x: Mm(128.0).into(), y: Mm(110.0).into() }, bezier: false },
                    LinePoint { p: Point { x: Mm(20.0).into(), y: Mm(110.0).into() }, bezier: false },
                ],
            }],
            mode: PaintMode::Fill,
            winding_order: WindingOrder::NonZero,
        },
    });

    // Imagen real (la foto grande).
    let img_path = concat!(env!("CARGO_MANIFEST_DIR"), "/../872c0175-4a51-40eb-a964-da276f37d9a3.png");
    let img_bytes = fs::read(img_path).unwrap();
    let image = RawImage::decode_from_bytes(&img_bytes, &mut warnings).unwrap();
    let image_id = doc.add_image(&image);
    ops.push(Op::UseXobject {
        id: image_id.clone(),
        transform: XObjectTransform {
            translate_x: Some(Mm(20.0).into()),
            translate_y: Some(Mm(115.0).into()),
            scale_x: Some(0.15),
            scale_y: Some(0.15),
            ..Default::default()
        },
    });

    let page = PdfPage::new(w, h, ops);

    let bytes = doc.with_pages(vec![page]).save(&PdfSaveOptions::default(), &mut warnings);
    fs::write("/tmp/spike.pdf", &bytes).unwrap();
    println!("OK /tmp/spike.pdf ({} bytes)", bytes.len());
    if !warnings.is_empty() {
        println!("warnings ({}):", warnings.len());
        for w in &warnings {
            println!("  - {w:?}");
        }
    }
}
