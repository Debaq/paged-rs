#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Spike paged-rs: flujo de texto con imagen anclada y hueco que el texto rodea.
//! Un comando `render_document` recibe la especificación completa (`ImageSpec`) +
//! opciones (marco, caption, justificación, debug, multipágina) y devuelve un PNG
//! por hoja. La geometría (rect visual vs rect de exclusión / "swap") se resuelve en
//! `layout::place_image`; el motor solo ve el rect de exclusión.

use std::collections::HashMap;
use std::sync::Mutex;

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use tauri::State;
use tiny_skia::Pixmap;

use paged_rs::engine::{SceneBreakConfig, Typesetter};
use paged_rs::folio::{Chapter, FolioConfig};
use paged_rs::layout::{place_image, ImageSpec, PageConfig, Rectf};
use paged_rs::opening::OpeningConfig;
use paged_rs::render::{self, ImageData, InsertInput, PageOverride, RenderOpts, SilParams};
use paged_rs::running::RunningInsert;
use paged_rs::special::SpecialPage;
use paged_rs::silhouette::{BlockMode, SilMode};

/// Estado compartido: el Typesetter reusa fuentes/glifos; `png_cache` evita re-decodificar
/// el PNG de la silueta en cada repaginado (cache por nombre de archivo).
struct AppState {
    ts: Mutex<Typesetter>,
    png_cache: Mutex<HashMap<String, (u32, u32, Vec<u8>)>>,
}

/// Decodifica un PNG del directorio raíz del proyecto a RGBA premultiplicado.
fn decode_png(name: &str) -> Result<(u32, u32, Vec<u8>), String> {
    // Solo el basename (sin traversal), bajo la raíz del proyecto (../ desde src-tauri).
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let path = format!("{}/../{}", env!("CARGO_MANIFEST_DIR"), base);
    let bytes = std::fs::read(&path).map_err(|e| format!("leer {path}: {e}"))?;
    let pm = Pixmap::decode_png(&bytes).map_err(|e| format!("decode {base}: {e}"))?;
    Ok((pm.width(), pm.height(), pm.data().to_vec()))
}

/// Reduce una imagen RGBA a un lado máximo `maxd` (box filter, promedia el bloque). Para
/// el modo PREVIEW: PDF ligero/rápido. Si ya cabe, devuelve el buffer tal cual.
fn downscale_max(w: u32, h: u32, rgba: Vec<u8>, maxd: u32) -> (u32, u32, Vec<u8>) {
    let m = w.max(h);
    if m <= maxd || w == 0 || h == 0 {
        return (w, h, rgba);
    }
    let scale = maxd as f32 / m as f32;
    let nw = ((w as f32 * scale).round() as u32).max(1);
    let nh = ((h as f32 * scale).round() as u32).max(1);
    let mut out = vec![0u8; (nw * nh * 4) as usize];
    for dy in 0..nh {
        let sy0 = (dy * h / nh).min(h - 1);
        let sy1 = (((dy + 1) * h / nh).max(sy0 + 1)).min(h);
        for dx in 0..nw {
            let sx0 = (dx * w / nw).min(w - 1);
            let sx1 = (((dx + 1) * w / nw).max(sx0 + 1)).min(w);
            let (mut r, mut g, mut b, mut a, mut n) = (0u32, 0u32, 0u32, 0u32, 0u32);
            for sy in sy0..sy1 {
                for sx in sx0..sx1 {
                    let i = ((sy * w + sx) * 4) as usize;
                    r += rgba[i] as u32;
                    g += rgba[i + 1] as u32;
                    b += rgba[i + 2] as u32;
                    a += rgba[i + 3] as u32;
                    n += 1;
                }
            }
            let n = n.max(1);
            let o = ((dy * nw + dx) * 4) as usize;
            out[o] = (r / n) as u8;
            out[o + 1] = (g / n) as u8;
            out[o + 2] = (b / n) as u8;
            out[o + 3] = (a / n) as u8;
        }
    }
    (nw, nh, out)
}

/// Resuelve el basename de la fuente de respaldo a una ruta bajo la raíz del proyecto
/// (mismo criterio que las imágenes: solo basename, sin traversal). Vacío = `None`.
fn fallback_path(name: &str) -> Option<std::path::PathBuf> {
    let n = name.trim();
    if n.is_empty() {
        return None;
    }
    let base = n.rsplit(['/', '\\']).next().unwrap_or(n);
    Some(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(base))
}

/// Lado máximo para PREVIEW.
const PREVIEW_MAXDIM: u32 = 1000;

/// Decodifica (y reduce si preview) una imagen. FINAL = resolución completa.
fn decode_image(name: &str, preview: bool) -> Result<(u32, u32, Vec<u8>), String> {
    let (w, h, rgba) = decode_png(name)?;
    if preview {
        Ok(downscale_max(w, h, rgba, PREVIEW_MAXDIM))
    } else {
        Ok((w, h, rgba))
    }
}

/// Clave de caché: por `src` Y calidad (preview/final no comparten buffer).
fn cache_key(src: &str, preview: bool) -> String {
    format!("{}|{}", src, if preview { "preview" } else { "final" })
}

/// Petición completa de render (un único objeto desde el frontend).
#[derive(Deserialize)]
struct RenderReq {
    page: PageConfig,
    spec: ImageSpec,
    caption: String,
    image_page: usize,
    justify: bool,
    hyphenate: bool,
    widows: bool,
    split_columns: bool,
    debug: bool,
    chapters: Vec<Chapter>,
    folio: FolioConfig,
    opening: OpeningConfig,
    /// Silueta por alfa: usa el contorno real del PNG en vez del rect de exclusión.
    silhouette: bool,
    /// Nombre del PNG (en la raíz del proyecto).
    image_src: String,
    alpha_threshold: u8,
    /// false = casco macizo (default); true = multi-tramo (infiltrar entre entrantes).
    silhouette_infiltrate: bool,
    /// Lado bloqueado: auto / left / right / none.
    silhouette_block: BlockMode,
    /// Camino A (polígono) o B (muestreo).
    silhouette_mode: SilMode,
    /// Epsilon Douglas-Peucker (Camino A).
    silhouette_epsilon: f32,
    /// NUEVO (aditivo): insertos múltiples por página. Si vacío, se sintetiza uno con
    /// los campos legacy de arriba → el contrato actual sigue válido.
    #[serde(default)]
    inserts: Vec<InsertReq>,
    /// NUEVO (aditivo): overrides por hoja física.
    #[serde(default)]
    page_overrides: Vec<PageOverrideReq>,
    /// NUEVO (aditivo): páginas especiales (front/back matter): portada, legal,
    /// dedicatoria, índice, colofón, blancas… Vacío = libro solo de capítulos (compat).
    #[serde(default)]
    specials: Vec<SpecialPage>,
    /// NUEVO (aditivo): motivos repetidos (imagen decorativa en cada hoja de un ámbito).
    #[serde(default)]
    running: Vec<RunningInsert>,
    /// NUEVO (aditivo): tipografía de párrafo. Sangría de 1ª línea (px), espacio entre
    /// párrafos (em del cuerpo) y comillas tipográficas. Defaults = comportamiento previo.
    #[serde(default)]
    paragraph_indent: f32,
    #[serde(default = "default_para_em")]
    para_spacing_em: f32,
    #[serde(default)]
    smart_quotes: bool,
    /// NUEVO (aditivo): separador de escena (***/--- → ornamento/espacio). Default None.
    #[serde(default)]
    scene_break: SceneBreakConfig,
    /// NUEVO (aditivo): impresión — color de papel (crema) + marcas de imprenta (sangrado,
    /// corte, registro, barras, slug). Default = papel blanco, sin marcas. Las marcas solo
    /// afectan al PDF (agrandan la hoja); el papel afecta PNG y PDF.
    #[serde(default)]
    print: render::PrintConfig,
    /// NUEVO (aditivo): folio decorado — viñeta (una por arco) detrás del número de página.
    #[serde(default)]
    folio_ornaments: Vec<FolioOrnamentReq>,
    /// Calidad de imágenes para el PDF: "preview" (reducidas ~1000px, PDF ligero) o
    /// "final" (originales a resolución completa). Solo afecta el buffer, no la geometría.
    #[serde(default = "default_quality")]
    quality: String,
    /// NUEVO (aditivo): metadatos del PDF (título/autor(es)/asunto/keywords/idioma).
    /// Default = todo vacío (solo se fija el productor "paged-rs"). Solo afecta al PDF.
    #[serde(default)]
    meta: render::DocMeta,
    /// NUEVO (aditivo): puntuación colgante / márgenes ópticos. Default false.
    #[serde(default)]
    hanging_punct: bool,
    /// NUEVO (aditivo): rejilla de base (baselines enganchadas a grilla de line_height).
    /// Default false.
    #[serde(default)]
    baseline_grid: bool,
    /// NUEVO (aditivo): medianil (margen interior) automático por recuento de páginas
    /// (tabla KDP tapa blanda). Default None = medianil manual de `page.margins.inner`.
    #[serde(default)]
    auto_gutter: Option<render::KdpGutter>,
    /// NUEVO (aditivo): fuente de RESPALDO (fallback) para glifos que el catálogo no cubre
    /// (emoji, CJK…). Basename de un archivo bajo la raíz del proyecto (como `image_src`).
    /// Vacío = sin respaldo (glifo ausente = tofu). El MISMO archivo alinea PNG y PDF.
    #[serde(default)]
    fallback_src: String,
    /// NUEVO (aditivo): familia tipográfica del CUERPO (fuente subida por el usuario).
    /// 4 basenames de archivos bajo la raíz del proyecto (como `fallback_src`). `regular`
    /// vacío = catálogo del repo (AmazonEndure). Las faces secundarias vacías caen a la
    /// regular. El backend PDF carga las MISMAS faces → PNG ≡ PDF y la fuente se empotra.
    #[serde(default)]
    font: FontReq,
}

/// Catálogo de fuente del cuerpo recibido del frontend: 4 basenames (vacío = sin definir).
#[derive(Deserialize, Default)]
struct FontReq {
    #[serde(default)]
    regular: String,
    #[serde(default)]
    bold: String,
    #[serde(default)]
    italic: String,
    #[serde(default)]
    bold_italic: String,
}

/// Construye el `FontCatalog` del request. `font.regular` vacío → catálogo del repo. Cada
/// face secundaria vacía cae a la regular resuelta (el motor también lo haría, pero así el
/// PDF recibe rutas coherentes). Basenames bajo la raíz del proyecto, sin traversal.
fn catalog_of(req: &RenderReq) -> paged_rs::engine::FontCatalog {
    use paged_rs::engine::FontCatalog;
    match fallback_path(&req.font.regular) {
        None => FontCatalog::repo_default(),
        Some(regular) => {
            let face = |s: &str| fallback_path(s).unwrap_or_else(|| regular.clone());
            FontCatalog {
                bold: face(&req.font.bold),
                italic: face(&req.font.italic),
                bold_italic: face(&req.font.bold_italic),
                regular,
            }
        }
    }
}

fn default_quality() -> String {
    "preview".to_string()
}

fn default_para_em() -> f32 {
    0.4
}

/// Un inserto del nuevo modelo (varios por página, cada uno con su config).
#[derive(Deserialize)]
struct InsertReq {
    page: usize,
    spec: ImageSpec,
    caption: String,
    split_columns: bool,
    silhouette: bool,
    image_src: String,
    alpha_threshold: u8,
    silhouette_infiltrate: bool,
    silhouette_block: BlockMode,
    silhouette_mode: SilMode,
    silhouette_epsilon: f32,
}

#[derive(Deserialize)]
struct PageOverrideReq {
    page: usize,
    no_folio: bool,
}

/// Folio decorado por arco (contrato JSON): viñeta + tamaño en página. Se asocia al arco
/// por `group_label` (vacío = fallback para arcos sin etiqueta).
#[derive(Deserialize)]
struct FolioOrnamentReq {
    #[serde(default)]
    group_label: String,
    image_src: String,
    width: f32,
    height: f32,
}

/// Config de silueta normalizada (independiente de legacy vs inserts). La silueta es
/// SOLO un modo de exclusión (wrap por contorno) sobre la imagen del inserto; el `src`
/// vive en `InsItem`, no aquí, para que la imagen se muestre con o sin silueta.
struct SilCfg {
    threshold: u8,
    mode: SilMode,
    epsilon: f32,
    infiltrate: bool,
    block: BlockMode,
}

/// Inserto normalizado (de legacy o de la lista). `src` = imagen a dibujar (vacío =
/// caja placeholder). `sil` = exclusión por contorno opcional ENCIMA de esa imagen.
struct InsItem {
    page: usize,
    spec: ImageSpec,
    caption: String,
    columns: bool,
    src: String,
    sil: Option<SilCfg>,
}

#[derive(Serialize)]
struct PageDto {
    /// data-URL PNG listo para `<img src>`.
    png: String,
    placed: usize,
    chapter: usize,
    chapter_start: bool,
    blank: bool,
    has_insert: bool,
}

#[derive(Serialize)]
struct DocResponse {
    pages: Vec<PageDto>,
    image_page: usize,
    width: f32,
    height: f32,
    /// Rects resueltos (panel de info): imagen, marco (offset) y exclusión.
    visual: Rectf,
    frame_rect: Rectf,
    exclusion: Rectf,
    has_caption: bool,
}

/// Normaliza la petición a una lista de insertos.
///
/// `allow_legacy`: si true y `req.inserts` está vacío, sintetiza UN inserto con los
/// campos legacy (contrato viejo de `render_document`/PNG). Los comandos PDF mandan
/// SIEMPRE `inserts` explícito (incluso `[]` para capítulos sin insertos), así que usan
/// `false` — si no, un capítulo sin insertos recibiría el inserto legacy fantasma en
/// TODOS los capítulos (bug del cubo repetido en pág 2 de cada capítulo).
fn normalize_items(req: &RenderReq, allow_legacy: bool) -> Vec<InsItem> {
    // La silueta requiere imagen (lee su alfa): sin `src` no hay silueta posible.
    let to_sil = |silhouette: bool, src: &str, thr: u8, infil: bool, block: BlockMode, mode: SilMode, eps: f32| {
        if silhouette && !src.trim().is_empty() {
            Some(SilCfg { threshold: thr, mode, epsilon: eps, infiltrate: infil, block })
        } else {
            None
        }
    };
    if req.inserts.is_empty() {
        if !allow_legacy {
            return Vec::new();
        }
        vec![InsItem {
            page: req.image_page.max(1),
            spec: req.spec,
            caption: req.caption.clone(),
            columns: req.split_columns,
            src: req.image_src.clone(),
            sil: to_sil(req.silhouette, &req.image_src, req.alpha_threshold, req.silhouette_infiltrate, req.silhouette_block, req.silhouette_mode, req.silhouette_epsilon),
        }]
    } else {
        req.inserts
            .iter()
            .map(|r| InsItem {
                page: r.page.max(1),
                spec: r.spec,
                caption: r.caption.clone(),
                columns: r.split_columns,
                src: r.image_src.clone(),
                sil: to_sil(r.silhouette, &r.image_src, r.alpha_threshold, r.silhouette_infiltrate, r.silhouette_block, r.silhouette_mode, r.silhouette_epsilon),
            })
            .collect()
    }
}

/// Decodifica y cachea (lazy) las imágenes que falten, en la calidad pedida. Solo toca
/// imágenes de insertos presentes en `items` (= páginas incluidas).
fn ensure_cache(cache: &mut HashMap<String, (u32, u32, Vec<u8>)>, items: &[InsItem], preview: bool) -> Result<(), String> {
    for it in items {
        if it.src.trim().is_empty() {
            continue; // sin imagen → caja placeholder, nada que decodificar
        }
        let key = cache_key(&it.src, preview);
        if !cache.contains_key(&key) {
            let decoded = decode_image(&it.src, preview)?;
            cache.insert(key, decoded);
        }
    }
    Ok(())
}

/// Construye los `InsertInput` leyendo los píxeles del caché (en la calidad dada).
/// Comparte el armado entre todos los comandos (PNG/PDF/capítulo).
fn build_inputs<'a>(items: &'a [InsItem], cache: &'a HashMap<String, (u32, u32, Vec<u8>)>, preview: bool) -> Vec<InsertInput<'a>> {
    items
        .iter()
        .map(|it| {
            // Imagen SIEMPRE que haya src (con o sin silueta). Sin src → None (placeholder).
            let image = cache.get(&cache_key(&it.src, preview)).map(|(w, h, rgba)| ImageData { rgba, w: *w, h: *h });
            // Silueta = exclusión por contorno opcional ENCIMA de esa imagen (lee su alfa).
            let sil = it.sil.as_ref().map(|s| SilParams {
                threshold: s.threshold, swap: it.spec.gutter.left, mode: s.mode, epsilon: s.epsilon, infiltrate: s.infiltrate, block: s.block,
            });
            InsertInput { page: it.page, spec: it.spec, caption: it.caption.clone(), columns: it.columns, image, sil }
        })
        .collect()
}

/// Decodifica (lazy) al caché las imágenes full-page de las páginas especiales.
fn ensure_special_cache(cache: &mut HashMap<String, (u32, u32, Vec<u8>)>, specials: &[SpecialPage], preview: bool) -> Result<(), String> {
    for sp in specials {
        if sp.image_src.trim().is_empty() {
            continue;
        }
        let key = cache_key(&sp.image_src, preview);
        if !cache.contains_key(&key) {
            let decoded = decode_image(&sp.image_src, preview)?;
            cache.insert(key, decoded);
        }
    }
    Ok(())
}

/// Empareja cada página especial (config) con los píxeles de su imagen (del caché).
fn build_special_inputs<'a>(specials: &[SpecialPage], cache: &'a HashMap<String, (u32, u32, Vec<u8>)>, preview: bool) -> Vec<render::SpecialInput<'a>> {
    specials
        .iter()
        .map(|sp| {
            let image = if sp.image_src.trim().is_empty() {
                None
            } else {
                cache.get(&cache_key(&sp.image_src, preview)).map(|(w, h, rgba)| ImageData { rgba, w: *w, h: *h })
            };
            render::SpecialInput { page: sp.clone(), image }
        })
        .collect()
}

/// Decodifica (lazy) al caché las imágenes de los motivos repetidos.
fn ensure_running_cache(cache: &mut HashMap<String, (u32, u32, Vec<u8>)>, running: &[RunningInsert], preview: bool) -> Result<(), String> {
    for ru in running {
        if ru.image_src.trim().is_empty() {
            continue;
        }
        let key = cache_key(&ru.image_src, preview);
        if !cache.contains_key(&key) {
            let decoded = decode_image(&ru.image_src, preview)?;
            cache.insert(key, decoded);
        }
    }
    Ok(())
}

/// Empareja cada motivo repetido (config) con los píxeles de su imagen (del caché).
fn build_running_inputs<'a>(running: &[RunningInsert], cache: &'a HashMap<String, (u32, u32, Vec<u8>)>, preview: bool) -> Vec<render::RunningInput<'a>> {
    running
        .iter()
        .map(|ru| {
            let image = if ru.image_src.trim().is_empty() {
                None
            } else {
                cache.get(&cache_key(&ru.image_src, preview)).map(|(w, h, rgba)| ImageData { rgba, w: *w, h: *h })
            };
            render::RunningInput { cfg: ru.clone(), image }
        })
        .collect()
}

/// Viñeta del separador de escena (`SceneStyle::Image`): decodifica `scene_break.image_src`
/// a una `SceneImage` OWNED (RGBA premultiplicado). `None` si no hay imagen. No usa el
/// caché (es una sola imagen pequeña por documento).
fn scene_image_of(req: &RenderReq) -> Result<Option<render::SceneImage>, String> {
    let src = req.scene_break.image_src.trim();
    if src.is_empty() {
        return Ok(None);
    }
    let (w, h, rgba) = decode_png(src)?;
    Ok(Some(render::SceneImage { rgba, w, h }))
}

/// Decodifica los folios decorados (uno por arco) a `FolioOrnament` OWNED. Vacío = folio normal.
fn folio_ornaments_of(req: &RenderReq) -> Result<Vec<render::FolioOrnament>, String> {
    req.folio_ornaments
        .iter()
        .map(|o| {
            let (w, h, rgba) = decode_png(&o.image_src)?;
            Ok(render::FolioOrnament {
                group_label: o.group_label.clone(),
                image: render::SceneImage { rgba, w, h },
                width: o.width,
                height: o.height,
            })
        })
        .collect()
}

/// Resuelve la geometría, fluye el texto en N hojas y devuelve un PNG por hoja.
#[tauri::command]
fn render_document(state: State<AppState>, req: RenderReq) -> Result<DocResponse, String> {
    let mut ts = state.ts.lock().map_err(|_| "lock envenenado".to_string())?;
    ts.ensure_catalog(catalog_of(&req))?;
    ts.set_fallback(fallback_path(&req.fallback_src).as_deref());
    let mut cache = state.png_cache.lock().map_err(|_| "lock png".to_string())?;

    let items = normalize_items(&req, true); // PNG: compat legacy (contrato viejo)
    // El raster (PNG) usa SIEMPRE resolución completa (fidelidad/tests de píxeles).
    ensure_cache(&mut cache, &items, false)?;
    ensure_special_cache(&mut cache, &req.specials, false)?;
    ensure_running_cache(&mut cache, &req.running, false)?;
    let insert_inputs = build_inputs(&items, &cache, false);
    let special_inputs = build_special_inputs(&req.specials, &cache, false);
    let running_inputs = build_running_inputs(&req.running, &cache, false);

    let overrides: Vec<PageOverride> =
        req.page_overrides.iter().map(|o| PageOverride { page: o.page, no_folio: o.no_folio }).collect();

    let opts = RenderOpts {
        justify: req.justify,
        hyphenate: req.hyphenate,
        widows: req.widows,
        debug: req.debug,
        paragraph_indent: req.paragraph_indent,
        para_spacing_em: req.para_spacing_em,
        smart_quotes: req.smart_quotes,
        scene_break: req.scene_break.clone(),
        print: req.print.clone(),
        scene_image: scene_image_of(&req)?, folio_ornaments: folio_ornaments_of(&req)?,
        hanging_punct: req.hanging_punct, baseline_grid: req.baseline_grid,
        auto_gutter: req.auto_gutter,
    };

    let pages = render::render_document(
        &mut ts, &req.page, &opts, &req.chapters, &req.folio, &req.opening, &special_inputs, &insert_inputs, &overrides, &running_inputs,
    )?;
    drop(cache);

    // Rects del PRIMER inserto (panel de info; compat con el contrato). Paridad según
    // su página física (number_is_recto) para que coincida con el render espejado.
    let first = items.first().map(|it| {
        let recto = paged_rs::folio::number_is_recto(req.folio.number_start + it.page.max(1) as i32 - 1);
        place_image(&req.page, &it.spec, recto)
    });
    let (visual, frame_rect, exclusion, has_caption) = match first {
        Some(p) => (p.visual, p.frame_rect, p.exclusion, p.caption.is_some()),
        None => (Rectf { x: 0.0, y: 0.0, w: 0.0, h: 0.0 }, Rectf { x: 0.0, y: 0.0, w: 0.0, h: 0.0 }, Rectf { x: 0.0, y: 0.0, w: 0.0, h: 0.0 }, false),
    };
    let image_page = items.first().map(|it| it.page).unwrap_or(0);

    let b64 = base64::engine::general_purpose::STANDARD;
    let pages = pages
        .into_iter()
        .map(|p| PageDto {
            png: format!("data:image/png;base64,{}", b64.encode(&p.png)),
            placed: p.placed,
            chapter: p.chapter_index,
            chapter_start: p.is_chapter_start,
            blank: p.is_blank,
            has_insert: p.has_image,
        })
        .collect();

    Ok(DocResponse { pages, image_page, width: req.page.width, height: req.page.height, visual, frame_rect, exclusion, has_caption })
}

#[derive(Serialize)]
struct PdfResponse {
    /// data-URL `application/pdf` listo para pdf.js.
    pdf: String,
    pages: usize,
    width: f32,
    height: f32,
}

/// Igual que `render_document` pero emite UN PDF vectorial (krilla) en vez de N PNG.
/// Es el camino para libros grandes (>600 hojas): un archivo, no N imágenes en el DOM.
#[tauri::command]
fn render_pdf(state: State<AppState>, req: RenderReq) -> Result<PdfResponse, String> {
    let mut ts = state.ts.lock().map_err(|_| "lock envenenado".to_string())?;
    ts.ensure_catalog(catalog_of(&req))?;
    ts.set_fallback(fallback_path(&req.fallback_src).as_deref());
    let mut cache = state.png_cache.lock().map_err(|_| "lock png".to_string())?;

    let preview = req.quality != "final"; // default y cualquier valor != final → preview
    let items = normalize_items(&req, false); // PDF: inserts explícitos, sin fantasma legacy
    ensure_cache(&mut cache, &items, preview)?;
    ensure_special_cache(&mut cache, &req.specials, preview)?;
    ensure_running_cache(&mut cache, &req.running, preview)?;
    let insert_inputs = build_inputs(&items, &cache, preview);
    let special_inputs = build_special_inputs(&req.specials, &cache, preview);
    let running_inputs = build_running_inputs(&req.running, &cache, preview);

    let overrides: Vec<PageOverride> =
        req.page_overrides.iter().map(|o| PageOverride { page: o.page, no_folio: o.no_folio }).collect();

    let opts = RenderOpts { justify: req.justify, hyphenate: req.hyphenate, widows: req.widows, debug: req.debug, paragraph_indent: req.paragraph_indent, para_spacing_em: req.para_spacing_em, smart_quotes: req.smart_quotes, scene_break: req.scene_break.clone(), print: req.print.clone(), scene_image: scene_image_of(&req)?, folio_ornaments: folio_ornaments_of(&req)?, hanging_punct: req.hanging_punct, baseline_grid: req.baseline_grid, auto_gutter: req.auto_gutter };

    let bytes = render::render_document_pdf(&mut ts, &req.page, &opts, &req.chapters, &req.folio, &req.opening, &special_inputs, &insert_inputs, &overrides, &running_inputs, &req.meta)?;

    // Cuenta de hojas barata (mismo layout) para que el frontend dimensione el visor.
    let pages = render::paginate(&mut ts, &req.page, &opts, &req.chapters, &req.folio, &req.opening, &special_inputs, &insert_inputs)
        .iter()
        .map(|s| s.page_count)
        .sum();

    let b64 = base64::engine::general_purpose::STANDARD;
    Ok(PdfResponse {
        pdf: format!("data:application/pdf;base64,{}", b64.encode(&bytes)),
        pages,
        width: req.page.width,
        height: req.page.height,
    })
}

#[derive(Serialize)]
struct SpanDto {
    chapter_index: usize,
    start_number: i32,
    page_count: usize,
}

/// Paginación barata del libro (solo layout) → offset y nº de hojas por capítulo.
/// El frontend lo usa para armar placeholders y saber el `start_number` de cada cap,
/// base del render incremental por capítulo.
#[tauri::command]
fn paginate_doc(state: State<AppState>, req: RenderReq) -> Result<Vec<SpanDto>, String> {
    let mut ts = state.ts.lock().map_err(|_| "lock envenenado".to_string())?;
    ts.ensure_catalog(catalog_of(&req))?;
    ts.set_fallback(fallback_path(&req.fallback_src).as_deref());
    let mut cache = state.png_cache.lock().map_err(|_| "lock png".to_string())?;
    let preview = req.quality != "final";
    let items = normalize_items(&req, false);
    ensure_cache(&mut cache, &items, preview)?;
    let insert_inputs = build_inputs(&items, &cache, preview);
    let special_inputs = build_special_inputs(&req.specials, &cache, preview);
    let opts = RenderOpts { justify: req.justify, hyphenate: req.hyphenate, widows: req.widows, debug: req.debug, paragraph_indent: req.paragraph_indent, para_spacing_em: req.para_spacing_em, smart_quotes: req.smart_quotes, scene_break: req.scene_break.clone(), print: req.print.clone(), scene_image: scene_image_of(&req)?, folio_ornaments: folio_ornaments_of(&req)?, hanging_punct: req.hanging_punct, baseline_grid: req.baseline_grid, auto_gutter: req.auto_gutter };
    let spans = render::paginate(&mut ts, &req.page, &opts, &req.chapters, &req.folio, &req.opening, &special_inputs, &insert_inputs)
        .into_iter()
        .map(|s| SpanDto { chapter_index: s.chapter_index, start_number: s.start_number, page_count: s.page_count })
        .collect();
    Ok(spans)
}

/// Renderiza UN capítulo a su PDF, arrancando en `start_number`. `req.chapters` debe
/// traer EXACTAMENTE ese capítulo y `req.inserts` con páginas LOCALES (el frontend las
/// rebasa). Es el camino del re-render incremental: editar un cap → solo esto corre.
#[tauri::command]
fn render_chapter(state: State<AppState>, req: RenderReq, start_number: i32) -> Result<PdfResponse, String> {
    let mut ts = state.ts.lock().map_err(|_| "lock envenenado".to_string())?;
    ts.ensure_catalog(catalog_of(&req))?;
    ts.set_fallback(fallback_path(&req.fallback_src).as_deref());
    let mut cache = state.png_cache.lock().map_err(|_| "lock png".to_string())?;
    let preview = req.quality != "final";
    let items = normalize_items(&req, false);
    ensure_cache(&mut cache, &items, preview)?;
    let insert_inputs = build_inputs(&items, &cache, preview);
    let opts = RenderOpts { justify: req.justify, hyphenate: req.hyphenate, widows: req.widows, debug: req.debug, paragraph_indent: req.paragraph_indent, para_spacing_em: req.para_spacing_em, smart_quotes: req.smart_quotes, scene_break: req.scene_break.clone(), print: req.print.clone(), scene_image: scene_image_of(&req)?, folio_ornaments: folio_ornaments_of(&req)?, hanging_punct: req.hanging_punct, baseline_grid: req.baseline_grid, auto_gutter: req.auto_gutter };

    let chapter = req.chapters.first().ok_or("render_chapter: req.chapters vacío")?;
    // Demo: sin numeración dual, físico == mostrado.
    let bytes = render::render_chapter_pdf(&mut ts, &req.page, &opts, chapter, &req.folio, &req.opening, &insert_inputs, start_number, start_number)?;

    let b64 = base64::engine::general_purpose::STANDARD;
    Ok(PdfResponse {
        pdf: format!("data:application/pdf;base64,{}", b64.encode(&bytes)),
        pages: 0, // el frontend usa pdf.js doc.numPages (autoritativo)
        width: req.page.width,
        height: req.page.height,
    })
}

fn main() {
    let ts = Typesetter::new(18.0, 26.0);

    tauri::Builder::default()
        .manage(AppState { ts: Mutex::new(ts), png_cache: Mutex::new(HashMap::new()) })
        .invoke_handler(tauri::generate_handler![render_document, render_pdf, paginate_doc, render_chapter])
        .run(tauri::generate_context!())
        .expect("error al arrancar la app Tauri");
}
