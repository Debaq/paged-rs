//! Multi-inserto headless: VARIOS insertos en una misma página, cada uno con su config
//! (un rect-caja + una silueta), texto fluyendo alrededor de TODOS. + continuidad.
//!
//!   cargo run --example render_inserts   ->  /tmp/inserts_*.png

use paged_rs::engine::{ChapterFlow, FlowConfig, InsertGeom, PageLayout, Typesetter};
use paged_rs::folio::{BandConfig, Chapter, FieldKind, FolioConfig};
use paged_rs::hyphen::DocLang;
use paged_rs::layout::{
    place_image, CaptionSide, FrameSpec, FrameStyle, Gutter, ImageMode, ImageSpec, ObjectFit,
    PageConfig,
};
use paged_rs::opening::{CapAlign, CapitalConfig, OpeningConfig, ScapsScope};
use paged_rs::render::{render_document, ImageData, InsertInput, PageOverride, RenderOpts, SilParams};
use paged_rs::silhouette::{BlockMode, SilMode, Silhouette};
use tiny_skia::Pixmap;

const BODY: &str = "La paginación tipográfica con varios insertos exige que el texto fluya \
alrededor de TODOS los huecos de la página a la vez. El otorrinolaringólogo y el \
anticonstitucionalmente célebre paralelepípedo conviven en la misma hoja: una caja rectangular \
arriba a la izquierda y una silueta recortada por alfa a la derecha, cada una con su propio \
gutter y su propia geometría. Constantinopla y esternocleidomastoideo demuestran que el motor \
combina ambas exclusiones por banda sin ramas nuevas, porque line_segments ya resta N huecos.";

fn folio_off() -> FolioConfig {
    let band = BandConfig { left: FieldKind::None, center: FieldKind::None, right: FieldKind::None, mirror: false };
    FolioConfig {
        enabled: false, header_h: 0.0, footer_h: 0.0, number_start: 1, folio_size: 0.0,
        book_title: String::new(), author: String::new(), fixed_text: String::new(),
        chapter_start_recto: false, hide_header_on_chapter_start: false, hide_footer_on_chapter_start: false,
        header: band, footer: band, uppercase: false, fixed_recto: String::new(), fixed_verso: String::new(), side: Default::default(),
    }
}
fn opening_off() -> OpeningConfig {
    OpeningConfig {
        enabled: false, sink: 0.0, label_gap: 0.0, show_folio: true, elements: vec![],
        capital: CapitalConfig { enabled: false, lines: 3, align: CapAlign::Drop, gutter: 8.0, font_size: 60.0, small_caps: ScapsScope::None },
    }
}
fn no_frame() -> FrameSpec {
    FrameSpec { style: FrameStyle::None, offset: 0.0, thin: 1.5, thick: 4.0, sep: 3.0, thick_outside: true, bracket_len: 40.0, color: [0, 0, 0] }
}
fn spec(mode: ImageMode, pos: u8, w: f32, h: f32, frame: FrameStyle) -> ImageSpec {
    let mut fr = no_frame();
    fr.style = frame;
    fr.offset = 8.0;
    ImageSpec { mode, position: pos, w, h, pad_x: 0.0, pad_y: 0.0, gutter: Gutter::uniform(12.0), frame: fr, caption_side: CaptionSide::None, object_fit: ObjectFit::Fill, stack_dir: Default::default(), stack_gap: 16.0 }
}
fn decode(name: &str) -> (u32, u32, Vec<u8>) {
    let path = format!("{}/../{}", env!("CARGO_MANIFEST_DIR"), name);
    let pm = Pixmap::decode_png(&std::fs::read(&path).expect("read")).expect("decode");
    (pm.width(), pm.height(), pm.data().to_vec())
}
fn reconstruct(pages: &[PageLayout]) -> Vec<String> {
    let mut toks = Vec::new();
    let mut buf = String::new();
    for pg in pages {
        for p in &pg.placements {
            if p.soft_hyphen {
                buf.push_str(&p.text[..p.text.len() - 1]);
            } else {
                buf.push_str(&p.text);
                toks.push(std::mem::take(&mut buf));
            }
        }
    }
    if !buf.is_empty() {
        toks.push(buf);
    }
    toks
}

fn main() {
    let page = PageConfig { width: 760.0, height: 960.0, margin: 56.0, font_size: 18.0, line_height: 26.0, margins: Default::default() };
    let mut ts = Typesetter::new(page.font_size, page.line_height);
    let text = format!("{BODY}\n\n{BODY}\n\n{BODY}");
    let doc = vec![Chapter { title: "Multi".into(), text: text.clone(), lang: "es".into(), runs: vec![], section_title: String::new(), group_label: String::new(), show_in_toc: true, allow_capital: true, opening_number: None, opening_unnumbered: false }];
    let opts = |debug: bool| RenderOpts { justify: true, hyphenate: true, widows: true, debug, paragraph_indent: 0.0, para_spacing_em: 0.4, smart_quotes: false, scene_break: Default::default(), print: Default::default(), scene_image: None, folio_ornaments: vec![], hanging_punct: false, baseline_grid: false, auto_gutter: None };

    // Silueta (demonio) a la derecha.
    let (sw, sh, srgba) = decode("e785d71c-6a99-4dad-8819-03be096f8ab7.png");

    // DOS insertos en la página 1: caja con marco arriba-izq + silueta a la derecha.
    let box_spec = spec(ImageMode::Box, 1, 180.0, 150.0, FrameStyle::Scotch);
    let sil_spec = spec(ImageMode::Box, 6, 230.0, 230.0 * sh as f32 / sw as f32, FrameStyle::None);

    let make_inserts = || vec![
        // Caja sin píxeles: sigue siendo placeholder (image:None).
        InsertInput { page: 1, spec: box_spec, caption: String::new(), columns: false, image: None, sil: None },
        // Silueta: píxeles (image) + params de silueta (sil), separados.
        InsertInput {
            page: 1,
            spec: sil_spec,
            caption: String::new(),
            columns: false,
            image: Some(ImageData { rgba: &srgba, w: sw, h: sh }),
            sil: Some(SilParams { threshold: 128, swap: 10.0, mode: SilMode::A, epsilon: 2.0, infiltrate: false, block: BlockMode::Auto }),
        },
    ];

    for (lbl, dbg) in [("dbg", true), ("clean", false)] {
        let pages = render_document(&mut ts, &page, &opts(dbg), &doc, &folio_off(), &opening_off(), &[], &make_inserts(), &[], &[]).unwrap();
        for (i, p) in pages.iter().enumerate() {
            std::fs::write(format!("/tmp/inserts_{lbl}_p{}.png", i + 1), &p.png).unwrap();
        }
        if lbl == "clean" {
            println!("multi-inserto: {} hojas", pages.len());
        }
    }

    // Continuidad con 2 insertos (caja-rect + silueta) en la misma página.
    let box_pl = place_image(&page, &box_spec, true);
    let sil_pl = place_image(&page, &sil_spec, true);
    let alpha: Vec<u8> = srgba.chunks_exact(4).map(|p| p[3]).collect();
    let sil = Silhouette::new(&alpha, sw, sh, sil_pl.visual, 128, 10.0, SilMode::A, false, BlockMode::Auto, 2.0, page.printable_left(), page.printable_right());
    let geom = vec![
        InsertGeom { page: 1, exclusion: box_pl.exclusion, silhouette: None, columns: false },
        InsertGeom { page: 1, exclusion: sil_pl.exclusion, silhouette: Some(&sil), columns: false },
    ];
    let cfg = FlowConfig { justify: true, hyphenate: true, left_min: 2, right_min: 3, max_consec_hyphen: 2, widow_orphan_min: 2, indent: 0.0, para_gap: 11.7, smart_quotes: false, hanging_punct: false, baseline_grid: false };
    let flows = vec![ChapterFlow { text: text.clone(), lang: DocLang::from_code("es"), first_page_body_top: page.printable_top(), capital_hole: None, scaps: None, runs: vec![] }];
    let pages = ts.flow_document(&page, &geom, cfg, page.printable_top(), page.printable_bottom(), &flows, &[], &paged_rs::engine::SceneBreakConfig::default(), false, 1);
    let got = reconstruct(&pages);
    let want: Vec<String> = text.split_whitespace().map(|s| s.to_string()).collect();
    assert_eq!(got, want, "CONTINUIDAD ROTA con multi-inserto");
    println!("continuidad multi-inserto: OK ({} tokens, {} hojas)", got.len(), pages.len());

    // Override por página: oculta el folio en la hoja 1 (con folios on).
    let mut f = folio_off();
    f.enabled = true; f.footer_h = 30.0; f.header_h = 30.0;
    f.footer = BandConfig { left: FieldKind::None, center: FieldKind::None, right: FieldKind::PageNumber, mirror: true };
    let ov = vec![PageOverride { page: 1, no_folio: true }];
    let pages = render_document(&mut ts, &page, &opts(false), &doc, &f, &opening_off(), &[], &make_inserts(), &ov, &[]).unwrap();
    std::fs::write("/tmp/inserts_override_p1.png", &pages[0].png).unwrap();
    if pages.len() > 1 {
        std::fs::write("/tmp/inserts_override_p2.png", &pages[1].png).unwrap();
    }
    println!("override no_folio en hoja 1: OK ({} hojas)", pages.len());
}
