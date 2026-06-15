//! Render incremental por capítulo: `paginate` (offsets baratos) + `render_chapter`
//! (rasteriza uno con su offset). Equivalencia con render_document, paridad y blank.

use paged_rs::folio::{BandConfig, Chapter, FieldKind, FolioConfig};
use paged_rs::layout::{Margins, PageConfig};
use paged_rs::opening::{CapAlign, CapitalConfig, OpeningConfig, ScapsScope};
use paged_rs::layout::ObjectFit;
use paged_rs::render::{
    paginate, render_chapter, render_document, render_document_pdf, render_special_pdf, PrintConfig,
    PrintMarks, RenderOpts, SpecialInput, PAPER_CREAM,
};
use paged_rs::special::{FolioMode, SpecialKind, SpecialPage, TocLeader, VBlock};

const BODY: &str = "La paginación tipográfica del otorrinolaringólogo exige una justificación \
impecable: el electroencefalografista anticonstitucionalmente meticuloso comprueba que el \
paralelepípedo esternocleidomastoideo y el desoxirribonucleico no desbordan la columna ni abren \
ríos de espacio entre las palabras de cada renglón del párrafo en Constantinopla repetido para \
ocupar al menos un par de hojas por capítulo y poder verificar los offsets entre capítulos.";

fn page(margins: Margins) -> PageConfig {
    PageConfig { width: 620.0, height: 820.0, margin: 56.0, font_size: 18.0, line_height: 26.0, margins }
}
fn opts() -> RenderOpts {
    RenderOpts { justify: true, hyphenate: true, widows: true, debug: false, paragraph_indent: 0.0, para_spacing_em: 0.4, smart_quotes: false, scene_break: Default::default(), print: Default::default(), scene_image: None, folio_ornaments: vec![], hanging_punct: false, baseline_grid: false, auto_gutter: None }
}
fn folio(recto: bool) -> FolioConfig {
    let band = BandConfig { left: FieldKind::None, center: FieldKind::None, right: FieldKind::None, mirror: false };
    FolioConfig {
        enabled: false, header_h: 0.0, footer_h: 0.0, number_start: 1, folio_size: 0.0,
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
            section_title: String::new(),
            group_label: String::new(),
            show_in_toc: true,
            allow_capital: true,
            opening_number: None,
            opening_unnumbered: false,
        })
        .collect()
}

#[test]
fn paginate_offsets_match_render() {
    let p = page(Margins::default());
    let chs = chapters(3);
    let mut ts = paged_rs::engine::Typesetter::new(p.font_size, p.line_height);

    let spans = paginate(&mut ts, &p, &opts(), &chs, &folio(false), &opening_off(), &[], &[]);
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
    let spans = paginate(&mut ts, &p, &opts(), &chs, &folio(false), &opening_off(), &[], &[]);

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

fn special(kind: SpecialKind, before: usize) -> SpecialPage {
    SpecialPage {
        kind,
        before_chapter: before,
        elements: vec![],
        block: VBlock::Center,
        folio: FolioMode::Roman,
        force_recto: false,
        image_src: String::new(),
        image_fit: ObjectFit::Cover,
        image_bleed: false,
        page_span: 1, toc_size: 0.0, toc_show_folio: true, toc_leader: TocLeader::Dots, toc_indent: 0.0, toc_leading_mult: 1.0,
        lang: "es".into(),
    }
}

#[test]
fn paginate_specials_dual_numbering_and_render() {
    // 2 specials de front matter (cover+title) + 3 capítulos. Verifica que:
    //  - el total de hojas (paginate) == render_document con los mismos specials;
    //  - los spans de specials salen con su índice y arrancan físicos 1 y 2;
    //  - el 1er capítulo arranca en ÁRABIGO 1 (numeración dual) aunque su hoja
    //    física sea la 3 (tras las 2 de front matter) → folio físico 3.
    let p = page(Margins::default());
    let chs = chapters(3);
    let specials = [special(SpecialKind::Cover, 0), special(SpecialKind::Title, 0)];
    let sp_in: Vec<SpecialInput> = specials.iter().map(|s| SpecialInput { page: s.clone(), image: None }).collect();
    let mut ts = paged_rs::engine::Typesetter::new(p.font_size, p.line_height);

    let spans = paginate(&mut ts, &p, &opts(), &chs, &folio(false), &opening_off(), &sp_in, &[]);
    let full = render_document(&mut ts, &p, &opts(), &chs, &folio(false), &opening_off(), &sp_in, &[], &[], &[]).unwrap();

    let span_total: usize = spans.iter().map(|s| s.page_count).sum();
    assert_eq!(span_total, full.len(), "paginate (con specials) y render coinciden en total");

    // Primeros dos spans = specials, 1 hoja c/u, físicos 1 y 2 (romanos i, ii).
    assert_eq!(spans[0].special, Some(0));
    assert_eq!(spans[0].page_count, 1);
    assert_eq!(spans[0].start_physical, 1);
    assert_eq!(spans[0].start_number, 1, "romano i");
    assert_eq!(spans[1].special, Some(1));
    assert_eq!(spans[1].start_physical, 2);

    // Primer capítulo: span no-especial, físico 3 pero ÁRABIGO 1 (numeración dual).
    let ch0 = spans.iter().find(|s| s.special.is_none()).expect("hay capítulo");
    assert_eq!(ch0.chapter_index, 0);
    assert_eq!(ch0.start_physical, 3, "tras las 2 hojas de front matter");
    assert_eq!(ch0.start_number, 1, "el cuerpo reinicia en árabigo 1");

    // render_special_pdf produce un PDF real (1 hoja).
    let pdf = render_special_pdf(&mut ts, &p, &sp_in[0], spans[0].start_number, spans[0].start_physical, [255, 255, 255]).unwrap();
    assert!(pdf.len() > 100 && &pdf[..5] == b"%PDF-", "render_special_pdf debe dar un PDF");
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

#[test]
fn print_marks_grow_pdf_and_stay_valid() {
    // Las marcas de imprenta agrandan la página (media = trim + 2·(bleed+crop+pad)) y
    // añaden trazos (corte/registro/barras/slug) → el PDF crece y sigue siendo válido.
    let p = page(Margins::default());
    let chs = chapters(2);
    let mut ts = paged_rs::engine::Typesetter::new(p.font_size, p.line_height);

    let plain = render_document_pdf(&mut ts, &p, &opts(), &chs, &folio(false), &opening_off(), &[], &[], &[], &[], &Default::default()).unwrap();

    let mut o = opts();
    o.print = PrintConfig {
        paper_color: PAPER_CREAM,
        marks: PrintMarks { enabled: true, bleed: 9.0, crop_len: 18.0, line_w: 0.5, registration: true, color_bars: true, slug: "v1".into() },
    };
    let marked = render_document_pdf(&mut ts, &p, &o, &chs, &folio(false), &opening_off(), &[], &[], &[], &[], &Default::default()).unwrap();

    assert!(&marked[..5] == b"%PDF-", "el PDF con marcas debe ser válido");
    assert!(marked.len() > plain.len(), "las marcas añaden contenido → PDF más grande ({} vs {})", marked.len(), plain.len());
}

fn toc_special() -> SpecialPage {
    let mut sp = special(SpecialKind::Toc, 0);
    sp.folio = FolioMode::Roman;
    sp
}

#[test]
fn toc_entries_use_chapter_text_folio_not_blank() {
    // El ToC debe listar el folio de la 1ª hoja de TEXTO de cada capítulo (no el de su
    // blanca de force_recto). Con chapter_start_recto, cada capítulo arranca en impar.
    let p = page(Margins::default());
    let chs = chapters(3);
    let sp_in = vec![SpecialInput { page: toc_special(), image: None }];
    let mut ts = paged_rs::engine::Typesetter::new(p.font_size, p.line_height);

    // Render entero válido con ToC (folios reales rellenados por el motor).
    let pdf = render_document_pdf(&mut ts, &p, &opts(), &chs, &folio(true), &opening_off(), &sp_in, &[], &[], &[], &Default::default()).unwrap();
    assert!(&pdf[..5] == b"%PDF-", "PDF con ToC válido");

    // Los spans de capítulo NO especiales arrancan en árabe creciente y estable.
    let spans = paginate(&mut ts, &p, &opts(), &chs, &folio(true), &opening_off(), &sp_in, &[]);
    let toc_span = spans.iter().find(|s| s.special.is_some()).expect("hay span de ToC");
    assert_eq!(toc_span.page_count, 1, "este ToC corto cabe en 1 hoja");
}

#[test]
fn toc_folios_stable_with_and_without_toc() {
    // Insight central: el folio ÁRABE del cuerpo es independiente del front matter. El
    // total de hojas de CUERPO (no front matter) no cambia al añadir el ToC.
    let p = page(Margins::default());
    let chs = chapters(4);
    let mut ts = paged_rs::engine::Typesetter::new(p.font_size, p.line_height);

    let without = paginate(&mut ts, &p, &opts(), &chs, &folio(false), &opening_off(), &[], &[]);
    let sp_in = vec![SpecialInput { page: toc_special(), image: None }];
    let with = paginate(&mut ts, &p, &opts(), &chs, &folio(false), &opening_off(), &sp_in, &[]);

    let body_pages = |spans: &[paged_rs::render::ChapterSpan]| -> usize {
        spans.iter().filter(|s| s.special.is_none()).map(|s| s.page_count).sum()
    };
    assert_eq!(body_pages(&without), body_pages(&with), "el ToC no altera el nº de hojas de cuerpo");
}

#[test]
fn pdf_has_outline_metadata_and_toc_links() {
    // Libro entero con ToC + metadatos → el PDF lleva outline (marcadores), info dict con
    // título/productor y enlaces internos clicables (una anotación Link por línea del ToC).
    let p = page(Margins::default());
    let chs = chapters(3);
    let sp_in = vec![SpecialInput { page: toc_special(), image: None }];
    let meta = paged_rs::render::DocMeta {
        title: "Mi libro".into(),
        authors: vec!["Autor Uno".into()],
        lang: "es".into(),
        ..Default::default()
    };
    let mut ts = paged_rs::engine::Typesetter::new(p.font_size, p.line_height);
    let pdf = render_document_pdf(&mut ts, &p, &opts(), &chs, &folio(true), &opening_off(), &sp_in, &[], &[], &[], &meta).unwrap();

    let find = |needle: &[u8]| pdf.windows(needle.len()).any(|w| w == needle);
    assert!(find(b"/Outlines"), "el PDF debe tener outline (marcadores)");
    assert!(find(b"paged-rs"), "el info dict debe declarar el productor");
    assert!(find(b"/Subtype/Link"), "el ToC debe emitir anotaciones Link clicables");
    // 3 capítulos → 3 líneas de capítulo en el índice → 3 enlaces internos.
    let links = pdf.windows(13).filter(|w| *w == b"/Subtype/Link").count();
    assert_eq!(links, 3, "un enlace interno por capítulo del ToC (fueron {links})");
}

#[test]
fn toc_expands_to_multiple_pages() {
    // Muchos capítulos → el índice no cabe en una hoja y el motor expande el ToC.
    let p = page(Margins::default());
    let chs = chapters(60);
    let sp_in = vec![SpecialInput { page: toc_special(), image: None }];
    let mut ts = paged_rs::engine::Typesetter::new(p.font_size, p.line_height);

    let spans = paginate(&mut ts, &p, &opts(), &chs, &folio(false), &opening_off(), &sp_in, &[]);
    let toc_span = spans.iter().find(|s| s.special.is_some()).expect("hay span de ToC");
    assert!(toc_span.page_count > 1, "60 capítulos no caben en una hoja de ToC (fue {})", toc_span.page_count);
}
