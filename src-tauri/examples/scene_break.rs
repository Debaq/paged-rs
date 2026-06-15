//! Separadores de escena: detecta párrafos `***` / `---` / `* * *` y los reemplaza por
//! un ornamento centrado. Correr: `cargo run -p paged-rs --example scene_break`

use paged_rs::engine::{SceneBreakConfig, SceneStyle, Typesetter};
use paged_rs::folio::{BandConfig, Chapter, FieldKind, FolioConfig};
use paged_rs::layout::PageConfig;
use paged_rs::opening::{CapAlign, CapitalConfig, OpeningConfig, ScapsScope};
use paged_rs::render::{render_document, RenderOpts};

const A: &str = "Primera escena: el detective entró en la sala vacía y encendió la lámpara. El polvo flotaba en el haz de luz mientras revisaba los cajones uno por uno buscando la carta perdida.";
const B: &str = "Segunda escena: tres días después, en otra ciudad, la misma carta ardía en una chimenea. Nadie sospechaba que su contenido cambiaría el destino de la familia entera.";
const C: &str = "Tercera escena: el epílogo se escribió solo, como suelen hacerlo las historias que nadie quiere recordar pero todos terminan contando en voz baja.";

fn main() {
    let page = PageConfig { width: 760.0, height: 940.0, margin: 72.0, font_size: 18.0, line_height: 26.0, margins: Default::default() };
    let mut ts = Typesetter::new(page.font_size, page.line_height);

    let band = BandConfig { left: FieldKind::None, center: FieldKind::None, right: FieldKind::PageNumber, mirror: true };
    let folio = FolioConfig {
        enabled: true, header_h: 0.0, footer_h: 34.0, number_start: 1, folio_size: 0.0,
        book_title: "Escenas".into(), author: "Autor".into(), fixed_text: String::new(),
        chapter_start_recto: false, hide_header_on_chapter_start: false, hide_footer_on_chapter_start: false,
        header: band, footer: band, uppercase: false, fixed_recto: String::new(), fixed_verso: String::new(), side: Default::default(),
    };
    let opening = OpeningConfig { enabled: false, sink: 0.0, label_gap: 0.0, show_folio: true, elements: vec![], capital: CapitalConfig { enabled: false, lines: 3, align: CapAlign::Drop, gutter: 8.0, font_size: 60.0, small_caps: ScapsScope::None } };

    // El texto del capítulo trae separadores como párrafos sueltos: *** y ---
    let text = format!("{A}\n\n***\n\n{B}\n\n---\n\n{C}");
    let chapters = vec![Chapter { title: "Capítulo".into(), text, lang: "es".into(), runs: vec![], section_title: String::new(), group_label: String::new(), show_in_toc: true, allow_capital: true, opening_number: None, opening_unnumbered: false }];

    // Modo ornamento "* * *", con aire arriba y abajo.
    let scene_glyph = SceneBreakConfig { style: SceneStyle::Glyph, glyph: "* * *".into(), space_before: 8.0, space_after: 8.0, rule_width_frac: 0.30, image_h: 24.0, image_src: String::new() };
    let opts = RenderOpts { justify: true, hyphenate: true, widows: true, debug: false, paragraph_indent: 22.0, para_spacing_em: 0.3, smart_quotes: true, scene_break: scene_glyph, print: Default::default(), scene_image: None, folio_ornaments: vec![], hanging_punct: false, baseline_grid: false, auto_gutter: None };
    let pngs = render_document(&mut ts, &page, &opts, &chapters, &folio, &opening, &[], &[], &[], &[]).unwrap();
    std::fs::write("/tmp/scene-glyph.png", &pngs[0].png).unwrap();
    println!("scene glyph: {} hojas ('* * *')", pngs.len());

    // Modo filete: regla fina centrada (30% del ancho del cuerpo).
    let scene_line = SceneBreakConfig { style: SceneStyle::Line, glyph: String::new(), space_before: 10.0, space_after: 10.0, rule_width_frac: 0.30, image_h: 24.0, image_src: String::new() };
    let opts = RenderOpts { scene_break: scene_line, ..opts };
    let pngs = render_document(&mut ts, &page, &opts, &chapters, &folio, &opening, &[], &[], &[], &[]).unwrap();
    std::fs::write("/tmp/scene-line.png", &pngs[0].png).unwrap();
    println!("scene line:  {} hojas (filete)", pngs.len());

    // Modo viñeta (imagen): una imagen decorativa centrada entre escenas.
    let img_path = format!("{}/../e785d71c-6a99-4dad-8819-03be096f8ab7.png", env!("CARGO_MANIFEST_DIR"));
    if let Ok(pm) = tiny_skia::Pixmap::decode_png(&std::fs::read(&img_path).unwrap_or_default()) {
        let scene_img = SceneBreakConfig { style: SceneStyle::Image, glyph: String::new(), space_before: 10.0, space_after: 10.0, rule_width_frac: 0.30, image_h: 48.0, image_src: String::new() };
        let scene_image = Some(paged_rs::render::SceneImage { rgba: pm.data().to_vec(), w: pm.width(), h: pm.height() });
        let opts = RenderOpts { scene_break: scene_img, scene_image, ..opts };
        let pngs = render_document(&mut ts, &page, &opts, &chapters, &folio, &opening, &[], &[], &[], &[]).unwrap();
        std::fs::write("/tmp/scene-image.png", &pngs[0].png).unwrap();
        println!("scene image: {} hojas (viñeta)", pngs.len());
    }
}
