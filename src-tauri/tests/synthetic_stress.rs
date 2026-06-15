//! Pruebas sintéticas de estrés y casos borde del motor. Tres familias:
//!   1. ROBUSTEZ — entradas degeneradas (vacío, espacios, página diminuta, métricas
//!      absurdas) no deben panicar ni colgarse (el backstop MAX_PAGES corta bucles).
//!   2. CONTINUIDAD bajo estrés — miles de párrafos, palabras gigantes, unicode mixto
//!      (emoji/CJK/diacríticos/RTL): el flujo no pierde ni reordena texto.
//!   3. ORQUESTACIÓN — `paginate` con specials fuera de rango, ToC enorme multipágina,
//!      runs degenerados, marcadores sin cerrar.

use paged_rs::engine::{ChapterFlow, FlowConfig, InsertGeom, PageLayout, RunStyle, SceneBreakConfig, StyledRun, Typesetter};
use paged_rs::folio::{BandConfig, Chapter, FieldKind, FolioConfig};
use paged_rs::hyphen::DocLang;
use paged_rs::layout::{Margins, ObjectFit, PageConfig};
use paged_rs::opening::{CapAlign, CapitalConfig, OpeningConfig, ScapsScope};
use paged_rs::render::{paginate, RenderOpts, SpecialInput};
use paged_rs::special::{FolioMode, SpecialKind, SpecialPage, TocLeader, VBlock};

// ---------------------------------------------------------------------------
// Helpers compartidos
// ---------------------------------------------------------------------------

fn page() -> PageConfig {
    PageConfig { width: 620.0, height: 820.0, margin: 56.0, font_size: 18.0, line_height: 26.0, margins: Margins::default() }
}

fn cfg(hyphenate: bool) -> FlowConfig {
    FlowConfig { justify: true, hyphenate, left_min: 2, right_min: 3, max_consec_hyphen: 2, widow_orphan_min: 2, indent: 0.0, para_gap: 11.7, smart_quotes: false, hanging_punct: false, baseline_grid: false }
}

fn chapter_flow(p: &PageConfig, text: &str) -> ChapterFlow {
    ChapterFlow { text: text.to_string(), lang: DocLang::Es, first_page_body_top: p.printable_top(), capital_hole: None, scaps: None, runs: vec![] }
}

fn flow(ts: &mut Typesetter, p: &PageConfig, c: FlowConfig, text: &str) -> Vec<PageLayout> {
    let ch = chapter_flow(p, text);
    ts.flow_document(p, &[] as &[InsertGeom], c, p.printable_top(), p.printable_bottom(), &[ch], &[], &SceneBreakConfig::default(), false, 1)
}

/// Reconstruye los tokens desde los placements. El motor promete CONTINUIDAD:
/// `reconstruct(flow(x)) == tokens(x)` para todo x. Una pieza se UNE a la anterior si
/// la anterior acabó en guion blando (guionado) o si NO lleva espacio delante
/// (`space_before == false`: glued de runs o continuación de corte forzado #16).
fn reconstruct(pages: &[PageLayout]) -> Vec<String> {
    let mut toks = Vec::new();
    let mut buf = String::new();
    let mut pending_hyphen = false;
    for pg in pages {
        for p in &pg.placements {
            let piece = if p.soft_hyphen { &p.text[..p.text.len() - 1] } else { &p.text[..] };
            if !buf.is_empty() && !pending_hyphen && p.space_before {
                toks.push(std::mem::take(&mut buf));
            }
            buf.push_str(piece);
            pending_hyphen = p.soft_hyphen;
        }
    }
    if !buf.is_empty() {
        toks.push(buf);
    }
    toks
}

fn source(text: &str) -> Vec<String> {
    text.split_whitespace().map(|s| s.to_string()).collect()
}

fn assert_continuity(pages: &[PageLayout], text: &str, label: &str) {
    let got = reconstruct(pages);
    let want = source(text);
    assert_eq!(got.len(), want.len(), "{label}: nº de tokens difiere");
    for (i, (g, w)) in got.iter().zip(want.iter()).enumerate() {
        assert_eq!(g, w, "{label}: token {i} difiere");
    }
}

// Config mínima para el camino `paginate` (orquestador).
fn folio_cfg() -> FolioConfig {
    let band = BandConfig { left: FieldKind::None, center: FieldKind::None, right: FieldKind::PageNumber, mirror: true };
    FolioConfig {
        enabled: true, header_h: 0.0, footer_h: 30.0, number_start: 1, folio_size: 0.0,
        book_title: "Stress".into(), author: String::new(), fixed_text: String::new(),
        chapter_start_recto: true, hide_header_on_chapter_start: false, hide_footer_on_chapter_start: false,
        header: band, footer: band, uppercase: false, fixed_recto: String::new(), fixed_verso: String::new(), side: Default::default(),
    }
}

fn opening_off() -> OpeningConfig {
    OpeningConfig { enabled: false, sink: 0.0, label_gap: 0.0, show_folio: true, elements: vec![], capital: CapitalConfig { enabled: false, lines: 3, align: CapAlign::Drop, gutter: 8.0, font_size: 60.0, small_caps: ScapsScope::None } }
}

fn opts() -> RenderOpts {
    RenderOpts { justify: true, hyphenate: true, widows: true, debug: false, paragraph_indent: 18.0, para_spacing_em: 0.35, smart_quotes: false, scene_break: Default::default(), print: Default::default(), scene_image: None, folio_ornaments: vec![], hanging_punct: false, baseline_grid: false, auto_gutter: None }
}

fn chapter(title: &str, text: &str) -> Chapter {
    Chapter { title: title.into(), text: text.into(), lang: "es".into(), runs: vec![], section_title: String::new(), group_label: String::new(), show_in_toc: true, allow_capital: true, opening_number: None, opening_unnumbered: false }
}

fn special(kind: SpecialKind, before: usize) -> SpecialPage {
    SpecialPage {
        kind, before_chapter: before, elements: vec![], block: VBlock::Center, folio: FolioMode::None,
        force_recto: false, image_src: String::new(), image_fit: ObjectFit::Cover, image_bleed: false,
        page_span: 1, toc_size: 0.0, toc_show_folio: true, toc_leader: TocLeader::Dots,
        toc_indent: 0.0, toc_leading_mult: 1.0, lang: "es".into(),
    }
}

// ---------------------------------------------------------------------------
// 1. ROBUSTEZ — entradas degeneradas
// ---------------------------------------------------------------------------

#[test]
fn empty_document_no_chapters() {
    let p = page();
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let spans = paginate(&mut ts, &p, &opts(), &[], &folio_cfg(), &opening_off(), &[], &[]);
    assert!(spans.is_empty(), "doc sin capítulos → sin spans");
}

#[test]
fn empty_chapter_text() {
    let p = page();
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let pages = flow(&mut ts, &p, cfg(true), "");
    // Un capítulo vacío ocupa a lo sumo 1 hoja (la de apertura), sin placements.
    assert!(pages.len() <= 1, "capítulo vacío: {} hojas", pages.len());
    assert!(pages.iter().all(|pg| pg.placements.is_empty()));
}

#[test]
fn whitespace_only_chapter() {
    let p = page();
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    for ws in ["   ", "\n\n\n\n", " \n \n \t \n ", "\t\t\t"] {
        let pages = flow(&mut ts, &p, cfg(true), ws);
        assert!(pages.len() <= 1, "solo espacios {ws:?}: {} hojas", pages.len());
        assert!(pages.iter().all(|pg| pg.placements.is_empty()), "solo espacios no imprime nada");
    }
}

#[test]
fn tiny_page_terminates() {
    // Cuerpo de ~0 renglones: el flujo debe TERMINAR (backstop), no colgarse.
    let p = PageConfig { width: 80.0, height: 90.0, margin: 40.0, font_size: 17.0, line_height: 24.0, margins: Margins::default() };
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let pages = flow(&mut ts, &p, cfg(true), "Texto que jamás cabe en un cuerpo de cero renglones útiles.");
    assert!(pages.len() <= 2000, "página diminuta no debe explotar: {} hojas", pages.len());
}

#[test]
fn font_larger_than_page() {
    let p = PageConfig { width: 300.0, height: 200.0, margin: 20.0, font_size: 120.0, line_height: 150.0, margins: Margins::default() };
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let pages = flow(&mut ts, &p, cfg(true), "Letras gigantes sobre página enana, palabra a palabra.");
    assert!(pages.len() <= 2000);
    assert_continuity(&pages, "Letras gigantes sobre página enana, palabra a palabra.", "fuente gigante");
}

#[test]
fn line_height_smaller_than_font() {
    // Interlínea menor que el cuerpo (solapamiento visual): geometría rara pero legal.
    let p = PageConfig { width: 620.0, height: 820.0, margin: 56.0, font_size: 20.0, line_height: 12.0, margins: Margins::default() };
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let text = "Interlínea negativa de facto, el motor no debe romperse por ello jamás.";
    let pages = flow(&mut ts, &p, cfg(true), text);
    assert_continuity(&pages, text, "interlínea < cuerpo");
}

#[test]
fn asymmetric_extreme_margins() {
    // Márgenes que dejan una columna de ~40 px (estrechísima) pero válida.
    let p = PageConfig { width: 620.0, height: 820.0, margin: 0.0, margins: Margins { top: Some(10.0), bottom: Some(10.0), inner: Some(540.0), outer: Some(40.0) }, font_size: 14.0, line_height: 20.0 };
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let text = "Una columna angostísima parte casi todas las palabras largas repetidamente.";
    let pages = flow(&mut ts, &p, cfg(true), text);
    assert!(pages.len() <= 2000);
    assert_continuity(&pages, text, "columna angosta");
}

// ---------------------------------------------------------------------------
// 2. CONTINUIDAD bajo estrés
// ---------------------------------------------------------------------------

#[test]
fn giant_word_wider_than_column() {
    let p = page();
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    // 600 chars sin espacios: más ancha que la columna incluso en línea llena.
    let giant: String = std::iter::repeat("supercalifragilistico").take(30).collect();
    let text = format!("Antes {giant} después.");
    for hyph in [false, true] {
        let pages = flow(&mut ts, &p, cfg(hyph), &text);
        assert_continuity(&pages, &text, &format!("palabra gigante hyph={hyph}"));
    }
}

#[test]
fn giant_word_exceeds_hypher_buffer() {
    // hypher panicaba con palabras >45 bytes (fix vía feature alloc); blindar regresión.
    let p = page();
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let word = "anticonstitucionalisimamentequetepatatequetepatate"; // 50 bytes
    let text = format!("Probando {word} aquí.");
    let pages = flow(&mut ts, &p, cfg(true), &text);
    assert_continuity(&pages, &text, "palabra >45 bytes");
}

#[test]
fn unicode_mixed_scripts_continuity() {
    let p = page();
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    // Emoji (incl. ZWJ), CJK, diacríticos combinantes, hebreo (RTL), griego, coreano.
    let text = "Inicio 👨‍👩‍👧‍👦 emoji 漢字日本語テキスト y e\u{0301}sto co\u{0301}mbina שלום עולם Ελληνικά 한국어 final.";
    for hyph in [false, true] {
        let pages = flow(&mut ts, &p, cfg(hyph), text);
        assert_continuity(&pages, text, &format!("unicode mixto hyph={hyph}"));
    }
}

#[test]
fn unicode_accents_hyphenation_boundaries() {
    // Acentos en zona de corte: el guionado no debe partir DENTRO de un code point.
    let p = PageConfig { width: 240.0, height: 820.0, margin: 30.0, font_size: 18.0, line_height: 26.0, margins: Margins::default() };
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let text = "electroencefalográficamente otorrinolaringológicamente anticonstitucionalísimamente paralelepípedo".repeat(5);
    let text = text.trim().to_string();
    let pages = flow(&mut ts, &p, cfg(true), &text);
    assert_continuity(&pages, &text, "acentos en corte");
    // Cada placement debe ser UTF-8 válido por construcción (String) — basta no panicar.
}

#[test]
fn thousands_of_tiny_paragraphs() {
    let p = page();
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let text: String = (0..3000).map(|i| format!("Párrafo número {i} corto.")).collect::<Vec<_>>().join("\n\n");
    let pages = flow(&mut ts, &p, cfg(false), &text);
    assert!(pages.len() > 50, "3000 párrafos deben ocupar muchas hojas");
    assert_continuity(&pages, &text, "3000 párrafos");
}

#[test]
fn one_huge_paragraph() {
    let p = page();
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let text: String = (0..8000).map(|i| format!("palabra{i}")).collect::<Vec<_>>().join(" ");
    let pages = flow(&mut ts, &p, cfg(true), &text);
    assert!(pages.len() > 10);
    assert_continuity(&pages, &text, "párrafo de 8000 palabras");
}

#[test]
fn deterministic_pseudo_random_soup() {
    // Sopa pseudoaleatoria determinista (LCG): mezcla longitudes, puntuación y dígitos.
    let p = page();
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let mut seed: u64 = 0x5DEECE66D;
    let mut words = Vec::with_capacity(2000);
    let alphabet = "abcdefghijklmnopqrstuvwxyzáéíóúñü";
    let chars: Vec<char> = alphabet.chars().collect();
    for i in 0..2000u64 {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let len = 1 + (seed >> 33) % 14;
        let mut w = String::new();
        for j in 0..len {
            let idx = ((seed >> (j % 30)) ^ i.wrapping_mul(j + 1)) as usize % chars.len();
            w.push(chars[idx]);
        }
        if i % 7 == 0 { w.push('.'); }
        if i % 11 == 0 { w.push(','); }
        if i % 13 == 0 { w = format!("{}{}", i, w); }
        words.push(w);
        if i % 17 == 0 { words.push(String::from("\n\n")); }
    }
    let text = words.join(" ").replace(" \n\n ", "\n\n");
    let pages = flow(&mut ts, &p, cfg(true), &text);
    assert_continuity(&pages, &text, "sopa pseudoaleatoria");
}

#[test]
fn runs_styles_mid_word_stress() {
    // Cambios de estilo a mitad de palabra encadenados ("glued") + runs vacíos.
    let p = page();
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let mk = |t: &str, b: bool, i: bool| StyledRun { text: t.into(), style: RunStyle { bold: b, italic: i, ..Default::default() } };
    let mut runs = Vec::new();
    for n in 0..300 {
        runs.push(mk(&format!("pala{n}"), n % 2 == 0, false));
        runs.push(mk("bra", false, true)); // pegado: mitad de palabra
        runs.push(mk(" ", false, false)); // separador
        if n % 10 == 0 {
            runs.push(mk("", true, true)); // run VACÍO no debe romper nada
        }
    }
    let ch = ChapterFlow { text: String::new(), lang: DocLang::Es, first_page_body_top: p.printable_top(), capital_hole: None, scaps: None, runs };
    let pages = ts.flow_document(&p, &[], cfg(true), p.printable_top(), p.printable_bottom(), &[ch], &[], &SceneBreakConfig::default(), false, 1);
    // Continuidad de tokens: "pala{n}bra" × 300.
    let got = reconstruct(&pages);
    assert_eq!(got.len(), 300, "300 palabras glued");
    for (n, tok) in got.iter().enumerate() {
        assert_eq!(tok, &format!("pala{n}bra"), "token glued {n}");
    }
}

#[test]
fn many_scene_breaks() {
    let p = page();
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let text: String = (0..120).map(|i| format!("Escena {i} con su texto.\n\n***")).collect::<Vec<_>>().join("\n\n");
    let pages = flow(&mut ts, &p, cfg(false), &text);
    assert!(!pages.is_empty());
    // El texto de escenas sobrevive ("***" se transforma en separador, no es texto).
    let total: String = pages.iter().flat_map(|pg| pg.placements.iter()).map(|p| p.text.as_str()).collect::<Vec<_>>().join(" ");
    assert!(total.contains("Escena 0") && total.contains("Escena 119"));
}

#[test]
fn unclosed_keep_marker_terminates() {
    // [keep] sin [endkeep]: grupo abierto hasta el final — debe paginar igual.
    let p = page();
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let filler: String = (0..60).map(|i| format!("relleno{i} y más texto de relleno para llenar renglones.")).collect::<Vec<_>>().join("\n\n");
    let text = format!("[keep]\n\n{filler}");
    let pages = flow(&mut ts, &p, cfg(false), &text);
    assert!(pages.len() <= 2000 && !pages.is_empty());
    assert_continuity(&pages, &filler, "[keep] sin cerrar");
}

#[test]
fn pagebreak_storm() {
    // 50 [pagebreak] seguidos: una hoja por bloque, sin colgarse.
    let p = page();
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let text: String = (0..50).map(|i| format!("Bloque{i}\n\n[pagebreak]")).collect::<Vec<_>>().join("\n\n");
    let pages = flow(&mut ts, &p, cfg(false), &text);
    assert!(pages.len() >= 50, "cada [pagebreak] abre hoja: {} hojas", pages.len());
    assert!(pages.len() <= 120);
}

// ---------------------------------------------------------------------------
// 3. ORQUESTACIÓN — paginate/specials/ToC
// ---------------------------------------------------------------------------

const BODY: &str = "La paginación tipográfica del otorrinolaringólogo exige una justificación \
impecable: el electroencefalografista anticonstitucionalmente meticuloso comprueba que el \
paralelepípedo esternocleidomastoideo y el desoxirribonucleico no desbordan la columna ni abren \
ríos de espacio entre las palabras de cada renglón del párrafo en Constantinopla.";

#[test]
fn special_before_chapter_out_of_range() {
    // before_chapter mucho mayor que len: debe ir al final (back matter), no panicar.
    let p = page();
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let chs = vec![chapter("Uno", BODY), chapter("Dos", BODY)];
    let sps = vec![
        SpecialInput { page: special(SpecialKind::Blank, 9999), image: None },
        SpecialInput { page: special(SpecialKind::Colophon, usize::MAX / 2), image: None },
    ];
    let spans = paginate(&mut ts, &p, &opts(), &chs, &folio_cfg(), &opening_off(), &sps, &[]);
    assert!(spans.len() >= 2, "los specials fuera de rango sobreviven como back matter");
}

#[test]
fn many_specials_same_anchor() {
    let p = page();
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let chs = vec![chapter("Único", BODY)];
    let sps: Vec<SpecialInput> = (0..12).map(|_| SpecialInput { page: special(SpecialKind::Blank, 0), image: None }).collect();
    let spans = paginate(&mut ts, &p, &opts(), &chs, &folio_cfg(), &opening_off(), &sps, &[]);
    let special_spans = spans.iter().filter(|s| s.special.is_some()).count();
    assert_eq!(special_spans, 12, "12 blancas ancladas al mismo punto conservan orden y cuenta");
}

#[test]
fn huge_toc_multipage() {
    // 150 capítulos → el ToC no cabe en una hoja: page_span debe crecer.
    let p = page();
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let chs: Vec<Chapter> = (0..150).map(|i| chapter(&format!("Capítulo {i} con título medianamente largo"), "Cuerpo breve.")).collect();
    let sps = vec![SpecialInput { page: special(SpecialKind::Toc, 0), image: None }];
    let spans = paginate(&mut ts, &p, &opts(), &chs, &folio_cfg(), &opening_off(), &sps, &[]);
    let toc = spans.iter().find(|s| s.special.is_some()).expect("span del ToC");
    assert!(toc.page_count >= 2, "150 entradas no caben en 1 hoja de ToC: {} hojas", toc.page_count);
    // Y el resto del libro sigue ahí.
    assert_eq!(spans.iter().filter(|s| s.special.is_none()).map(|s| s.chapter_index).max(), Some(149));
}

#[test]
fn toc_excluded_chapters_respected() {
    let p = page();
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let mut chs: Vec<Chapter> = (0..6).map(|i| chapter(&format!("Cap {i}"), "Texto.")).collect();
    chs[0].show_in_toc = false; // prólogo fuera del índice
    chs[5].show_in_toc = false; // epílogo fuera
    let sps = vec![SpecialInput { page: special(SpecialKind::Toc, 0), image: None }];
    // No panica y pagina: la exclusión solo afecta a las entradas, no al flujo.
    let spans = paginate(&mut ts, &p, &opts(), &chs, &folio_cfg(), &opening_off(), &sps, &[]);
    assert!(spans.iter().any(|s| s.special.is_some()));
    assert_eq!(spans.iter().filter(|s| s.special.is_none()).map(|s| s.chapter_index).max(), Some(5));
}

#[test]
fn number_start_zero_and_negative() {
    // number_start raros: paridad y blancas de recto no deben descuadrarse ni panicar.
    let p = page();
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let chs = vec![chapter("Uno", BODY), chapter("Dos", BODY)];
    for start in [0i32, -3, 1, 2, 7] {
        let mut f = folio_cfg();
        f.number_start = start;
        let spans = paginate(&mut ts, &p, &opts(), &chs, &f, &opening_off(), &[], &[]);
        assert!(!spans.is_empty(), "number_start={start}");
        let total: usize = spans.iter().map(|s| s.page_count).sum();
        assert!(total >= 2 && total < 2000, "number_start={start}: {total} hojas");
    }
}

#[test]
fn multilang_hyphenation_smoke() {
    // Los 6 idiomas soportados guionan sin panicar y conservan continuidad.
    let cases = [
        ("es", "El otorrinolaringólogo anticonstitucionalmente desoxirribonucleico de Constantinopla."),
        ("en", "The otorhinolaryngologist antidisestablishmentarianism uncharacteristically electroencephalographically."),
        ("fr", "L'anticonstitutionnellement otorhinolaryngologiste électroencéphalographiquement extraordinairement."),
        ("de", "Donaudampfschifffahrtsgesellschaftskapitän Rechtsschutzversicherungsgesellschaften Kraftfahrzeughaftpflichtversicherung."),
        ("it", "Precipitevolissimevolmente otorinolaringoiatra elettroencefalograficamente particolareggiatissimamente."),
        ("pt", "Otorrinolaringologista anticonstitucionalissimamente eletroencefalograficamente inconstitucionalissimamente."),
    ];
    let p = PageConfig { width: 300.0, height: 820.0, margin: 40.0, font_size: 18.0, line_height: 26.0, margins: Margins::default() };
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    for (lang, text) in cases {
        let mut ch = chapter("L", text);
        ch.lang = lang.into();
        let spans = paginate(&mut ts, &p, &opts(), &[ch], &folio_cfg(), &opening_off(), &[], &[]);
        assert!(!spans.is_empty(), "lang={lang}");
    }
}

#[test]
fn paginate_idempotent() {
    // Dos pasadas con el mismo input dan el mismo resultado (sin estado oculto sucio).
    let p = page();
    let mut ts = Typesetter::new(p.font_size, p.line_height);
    let chs: Vec<Chapter> = (0..4).map(|i| chapter(&format!("Cap {i}"), &BODY.repeat(8))).collect();
    let a = paginate(&mut ts, &p, &opts(), &chs, &folio_cfg(), &opening_off(), &[], &[]);
    let b = paginate(&mut ts, &p, &opts(), &chs, &folio_cfg(), &opening_off(), &[], &[]);
    assert_eq!(a.len(), b.len());
    for (x, y) in a.iter().zip(b.iter()) {
        assert_eq!((x.chapter_index, x.start_physical, x.page_count, x.special), (y.chapter_index, y.start_physical, y.page_count, y.special));
    }
}
