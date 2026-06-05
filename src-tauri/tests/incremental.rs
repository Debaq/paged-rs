//! Render incremental por capítulo: `paginate` (offsets baratos) + `render_chapter`
//! (rasteriza uno con su offset). Equivalencia con render_document, paridad y blank.

use paged_rs::folio::{BandConfig, Chapter, FieldKind, FolioConfig};
use paged_rs::layout::{Margins, PageConfig};
use paged_rs::opening::{CapAlign, CapitalConfig, OpeningConfig, ScapsScope};
use paged_rs::render::{paginate, render_chapter, render_document, RenderOpts};

const BODY: &str = "La paginación tipográfica del otorrinolaringólogo exige una justificación \
impecable: el electroencefalografista anticonstitucionalmente meticuloso comprueba que el \
paralelepípedo esternocleidomastoideo y el desoxirribonucleico no desbordan la columna ni abren \
ríos de espacio entre las palabras de cada renglón del párrafo en Constantinopla repetido para \
ocupar al menos un par de hojas por capítulo y poder verificar los offsets entre capítulos.";

fn page(margins: Margins) -> PageConfig {
    PageConfig { width: 620.0, height: 820.0, margin: 56.0, font_size: 18.0, line_height: 26.0, margins }
}
fn opts() -> RenderOpts {
    RenderOpts { justify: true, hyphenate: true, widows: true, debug: false, paragraph_indent: 0.0, para_spacing_em: 0.4, smart_quotes: false, scene_break: Default::default() }
}
fn folio(recto: bool) -> FolioConfig {
    let band = BandConfig { left: FieldKind::None, center: FieldKind::None, right: FieldKind::None, mirror: false };
    FolioConfig {
        enabled: false, header_h: 0.0, footer_h: 0.0, number_start: 1,
        book_title: String::new(), author: String::new(), fixed_text: String::new(),
        chapter_start_recto: recto, hide_header_on_chapter_start: false, hide_footer_on_chapter_start: false,
        header: band, footer: band, uppercase: false, fixed_recto: String::new(), fixed_verso: String::new(), side: Default::default(),
    }
}
fn opening_off() -> OpeningConfig {
    OpeningConfig {
        enabled: false, sink: 0.0, label_gap: 0.0, show_folio: true, elements: vec![],
        capital: CapitalConfig { enabled: false, lines: 3, align: CapAlign::Drop, gutter: 8.0, font_size: 60.0, small_caps: ScapsScope::None },
    }
}
fn chapters(n: usize) -> Vec<Chapter> {
    (0..n)
        .map(|i| Chapter {
            title: format!("Cap {i}"),
            text: format!("{BODY}\n\n{BODY}"),
            lang: "es".into(),
            runs: vec![],
        })
        .collect()
}

#[test]
fn paginate_offsets_match_render() {
    let p = page(Margins::default());
    let chs = chapters(3);
    let mut ts = paged_rs::engine::Typesetter::new(p.font_size, p.line_height);

    let spans = paginate(&mut ts, &p, &opts(), &chs, &folio(false), &opening_off(), &[]);
    let full = render_document(&mut ts, &p, &opts(), &chs, &folio(false), &opening_off(), &[], &[], &[], &[]).unwrap();

    // Total de páginas coincide.
    let span_total: usize = spans.iter().map(|s| s.page_count).sum();
    assert_eq!(span_total, full.len(), "paginate y render deben coincidir en total de hojas");

    // Cada span: start_number y page_count coinciden con la numeración real.
    let mut acc = 0usize;
    for (k, s) in spans.iter().enumerate() {
        assert_eq!(s.chapter_index, k);
        assert_eq!(s.start_number, acc as i32 + 1, "start_number del cap {k}");
        // Las páginas reales con ese chapter_index == page_count.
        let real = full.iter().filter(|pg| pg.chapter_index == k).count();
        assert_eq!(s.page_count, real, "page_count del cap {k}");
        acc += s.page_count;
    }
}

#[test]
fn render_chapter_equals_full_slice() {
    let p = page(Margins::default());
    let chs = chapters(3);
    let mut ts = paged_rs::engine::Typesetter::new(p.font_size, p.line_height);

    let full = render_document(&mut ts, &p, &opts(), &chs, &folio(false), &opening_off(), &[], &[], &[], &[]).unwrap();
    let spans = paginate(&mut ts, &p, &opts(), &chs, &folio(false), &opening_off(), &[]);

    for (k, s) in spans.iter().enumerate() {
        let chap_pages = render_chapter(&mut ts, &p, &opts(), &chs[k], &folio(false), &opening_off(), &[], s.start_number).unwrap();
        let full_slice: Vec<_> = full.iter().filter(|pg| pg.chapter_index == k).collect();
        assert_eq!(chap_pages.len(), full_slice.len(), "cap {k}: nº de hojas");
        for (a, b) in chap_pages.iter().zip(full_slice.iter()) {
            // PNG byte-idéntico: misma maqueta, misma numeración, mismo folio/paridad.
            assert_eq!(a.png, b.png, "cap {k}: render_chapter debe igualar el slice del libro");
        }
    }
}

#[test]
fn render_chapter_parity_mirror() {
    // Márgenes espejados (inner 80, outer 20). Capítulo con start impar = recto
    // (izq=inner) vs par = verso (izq=outer). Comparamos la x de la 1ª línea.
    let p = page(Margins { top: None, bottom: None, inner: Some(80.0), outer: Some(20.0) });
    let ch = &chapters(1)[0];
    let mut ts = paged_rs::engine::Typesetter::new(p.font_size, p.line_height);

    let recto_pages = render_chapter(&mut ts, &p, &opts(), ch, &folio(false), &opening_off(), &[], 1).unwrap(); // impar
    let verso_pages = render_chapter(&mut ts, &p, &opts(), ch, &folio(false), &opening_off(), &[], 2).unwrap(); // par
    // Mismo contenido, distinto offset → el PNG difiere (el bloque se espeja).
    assert_ne!(recto_pages[0].png, verso_pages[0].png, "recto y verso deben maquetar distinto (espejo)");
}

#[test]
fn recto_blank_respects_offset() {
    // chapter_start_recto: un capítulo con start_number PAR (verso) debe anteponer
    // una hoja en blanco para arrancar en recto; con start_number IMPAR, no.
    let p = page(Margins::default());
    let ch = &chapters(1)[0];
    let mut ts = paged_rs::engine::Typesetter::new(p.font_size, p.line_height);

    let from_even = render_chapter(&mut ts, &p, &opts(), ch, &folio(true), &opening_off(), &[], 2).unwrap();
    let from_odd = render_chapter(&mut ts, &p, &opts(), ch, &folio(true), &opening_off(), &[], 1).unwrap();

    assert!(from_even[0].is_blank, "start par (verso) + recto → 1ª hoja en blanco");
    assert!(!from_odd[0].is_blank, "start impar (recto) → sin blank inicial");
    assert_eq!(from_even.len(), from_odd.len() + 1, "el par lleva una hoja extra (el blank)");
}
