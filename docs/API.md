# API · paged-rs

Referencia de superficie. Dos partes:

1. **Motor (Rust)** — structs y funciones públicas que expone la librería (`src-tauri/src/`).
2. **Contrato consumidor (JSON)** — lo que CUALQUIER app integradora debe construir y mandar:
   el objeto `RenderReq` campo×campo + los 4 comandos Tauri.

> Convención: `archivo.rs:línea` apunta al código fuente (la línea es **orientativa** — el
> nombre del símbolo es la referencia fiable). Tipos `serde` = se (de)serializan tal cual
> desde/hacia el frontend. `#[serde(default)]` = campo **opcional** (omitir = default, compat
> total). El resto son **obligatorios** en el JSON.

---

# Parte 1 — Superficie pública del motor

## 1.1 Entrada y orquestación (`render.rs`)

Funciones de alto nivel que una app Rust llamaría directo (sin pasar por Tauri):

| Función | Dónde | Devuelve | Rol |
|---|---|---|---|
| `render_document(ts, page, opts, chapters, folio, opening, specials, inserts, overrides, running)` | `render.rs:1002` | `Vec<PageImage>` | Render PNG (raster, una imagen por hoja) |
| `render_document_pdf(...same..., meta)` | `render.rs:1353` | `Vec<u8>` | Render PDF vectorial (krilla), un archivo. `meta:&DocMeta` añade metadatos + outline + enlaces (§1.10) |
| `render_chapter_pdf(ts, page, opts, chapter, folio, opening, inserts, start_number, start_physical)` | `render.rs` | `Vec<u8>` | UN capítulo a PDF (render incremental) |
| `paginate(ts, page, opts, chapters, folio, opening, specials, inserts)` | `render.rs:1561` | `Vec<ChapterSpan>` | Layout barato sin dibujar → offsets por capítulo (incluye el `page_span` real del ToC) |
| `resolve_anchors(ts, page, opts, chapters, folio, opening, specials, inserts)` | `render.rs` | `Vec<(String, usize)>` | Resuelve `(id, hoja física)` de cada marcador `[anchor:ID]` del texto (§2.8). `inserts` debe traer SOLO los huecos fijos: mide la maqueta sin los anclados → la hoja queda congelada (sin loop) |
| `export_epub` / `export_docx` / `export_odt` (+ `*_styled` con `DocStyle`) | `export.rs` | `Vec<u8>` | Exportación REFLOWABLE (no paginada) a EPUB 3 / Word / OpenDocument (§1.9, §1.9b) |

Tipos de E/S de estas funciones:

| Tipo | Dónde | Rol |
|---|---|---|
| `RenderOpts` | `render.rs:77` | Opciones no-geométricas (justify, hyphenate, widows, debug, sangría, espaciado, comillas, scene_break, **print**, **auto_gutter**) |
| `PrintConfig` / `PrintMarks` | `render.rs:101` / `:119` | Color de papel + marcas de imprenta (§1.8). `PAPER_CREAM` = preset crema (`render.rs:97`) |
| `KdpGutter` | `render.rs` | Medianil (interior) automático por recuento: `units_per_inch` (§1.3b). `RenderOpts.auto_gutter:Option<KdpGutter>` |
| `PageImage` | `render.rs:67` | Una hoja PNG + metadata (`png`, `placed`, `chapter_index`, `is_chapter_start`, `is_blank`, `has_image`) |
| `ChapterSpan` | `render.rs:591` | Por unidad de render: `chapter_index`, `start_number` (folio mostrado), `start_physical`, `page_count`, `special:Option<usize>` |
| `TocEntry` | `render.rs:621` | Entrada del índice auto-generado: `level` (0=grupo, 1=capítulo), `text`, `folio:Option<String>` |
| `InsertInput<'a>` | `render.rs:146` | Inserto resuelto: `page`, `spec`, `caption`, `columns`, `image:Option`, `sil:Option` |
| `ImageData<'a>` | `render.rs:32` | Píxeles: `rgba:&[u8]` (RGBA **premultiplicado**, `len==w*h*4`), `w`, `h` (px reales del bitmap) |
| `SilParams` | `render.rs` | Silueta (exclusión por contorno): `threshold`, `swap`, `mode`, `epsilon`, `infiltrate`, `block` |
| `PageOverride` | `render.rs` | Override por hoja: `page`, `no_folio` |
| `SpecialInput<'a>` | `render.rs:167` | `SpecialPage` + sus píxeles full-page |
| `RunningInput<'a>` | `render.rs` | `RunningInsert` + sus píxeles |

## 1.2 Núcleo de composición (`engine.rs`)

| Símbolo | Dónde | Rol |
|---|---|---|
| `Typesetter::new(font_size, line_height)` | `engine.rs:489` | Construye con fuentes `repo_default()` (panica si faltan) |
| `Typesetter::with_catalog(font_size, line_height, cat)` | `engine.rs:495` | Construye con `FontCatalog` propio (panica si falla) |
| `Typesetter::try_with_catalog(...)` | `engine.rs:507` | Igual pero `Result`: faces bold/italic ausentes caen a la regular (sin pánico); `Err` solo si falta la regular |
| `Typesetter::flow_document(..., anchor_out)` | `engine.rs:767` | **API core**: capítulos+config → `Vec<PageLayout>`. Último param `anchor_out:Option<&mut Vec<(String,usize)>>`: si `Some`, reporta `(id, hoja física global)` de cada `[anchor:ID]` (no cambia la maqueta); `None` = sin anclas (lo usa `resolve_anchors`) |
| `FontCatalog` | `engine.rs` (~400) | 4 `PathBuf` por rol; `amazon_endure(dir)`, `repo_default()` (respeta env `PAGED_RS_FONTS`) |
| `FlowConfig` | `engine.rs:143` | Calidad del flujo (ver tabla abajo) |
| `Chapter` | `folio.rs:149` | `title`, `text`, `lang`, `runs`, `section_title`, `group_label` — un capítulo de entrada |
| `StyledRun` | `engine.rs:369` | Tramo de texto con estilo: `text`, `style:RunStyle` |
| `RunStyle` | `engine.rs:347` | `bold`, `italic`, `underline`, `strike` (todos opcionales) |
| `SceneBreakConfig` / `SceneStyle` | `engine.rs:205` / `:191` | Separador de escena (`***`/`---` → glyph/espacio/filete/**viñeta**) |
| `SceneImage` | `render.rs` | Píxeles RGBA de la viñeta (`RenderOpts.scene_image`, owned) para `SceneStyle::Image` |
| `FolioOrnament` | `render.rs` | Folio decorado: viñeta por arco (`group_label`+`image`+`width`/`height`) detrás del nº de página. `RenderOpts.folio_ornaments` |
| `folio::page_number_line(cfg, page, meta)` | `folio.rs` | La línea del nº de página (banda+align) para centrar el folio decorado |
| `PageLayout` / `Placement` | `engine.rs:63` / `:29` | Salida del flujo: una página / una palabra colocada |

Comillas tipográficas (`smart_quotes`): el motor elige el estilo por idioma del capítulo
(`Chapter.lang` → `DocLang`): es/en `“ ” ‘ ’`, fr/it/pt `« » ‹ ›`, de `„ " ‚ '` (ver §1.7).

`FlowConfig` (`engine.rs:143`):

| Campo | Rol |
|---|---|
| `justify` | Justifica (reparte sobrante en espacios; no la última línea de párrafo) |
| `hyphenate` | Permite partir con guion (patrones Liang es/en/fr/de/it/pt) |
| `left_min` / `right_min` | Mín. de letras antes/después del guion |
| `max_consec_hyphen` | Máx. de líneas seguidas terminadas en guion |
| `widow_orphan_min` | Mín. de líneas juntas a cada lado del corte de página (2 = sin viudas/huérfanas) |
| `indent` | Sangría de 1ª línea (px). No se aplica a la línea de la letra capital (el texto se pega a la capital) |
| `para_gap` | Espacio vertical extra entre párrafos (px) |
| `smart_quotes` | Comillas tipográficas |
| `hanging_punct` | Puntuación colgante / márgenes ópticos (§1.10b) |
| `baseline_grid` | Rejilla de base (§1.10b) |

**Palabra más ancha que la columna (#16):** una palabra que no entra en el segmento actual
pero sí en una LÍNEA COMPLETA se mueve ENTERA a la línea siguiente (no se parte por culpa de
un segmento estrecho de hueco/inserto). Solo si NO cabe ni en una línea llena (URL gigante) se
parte por carácter, SIN guion. Palabras >45 bytes se silabean sin panic (hypher `alloc`).

## 1.3 Geometría (`layout.rs`)

| Símbolo | Dónde | Rol |
|---|---|---|
| `PageConfig` | `layout.rs:48` | Hoja: `width`, `height`, `margin`, `font_size`, `line_height`, `margins` |
| `Margins` | `layout.rs:38` | Overrides por lado: `top`/`bottom`/`inner`/`outer` (inner=lomo, outer=corte; espejan en verso) |
| `ImageSpec` | `layout.rs:390` | Spec de imagen (ver Parte 2.4) |
| `ImageMode` | `layout.rs:235` | `box`/`block`/`full_page`/`bleed`/`page_bleed` |
| `Gutter` | `layout.rs:296` | "Swap": borde de respeto por lado (`top`/`right`/`bottom`/`left`) |
| `FrameSpec` / `FrameStyle` | `layout.rs:342` / `:322` | Marco: estilo (`none`/`single`/`double_rule`/`scotch`/`triple`/`mitre`/`brackets`) + métricas |
| `ObjectFit` | `layout.rs:378` | `fill`/`contain`/`cover` |
| `CaptionSide` | `layout.rs:312` | `none`/`top`/`bottom` |
| `Rectf` / `Segment` | `layout.rs:16` / `:498` | Rectángulo / tramo libre en un renglón |
| `image_rect(...)` / `line_segments(...)` | `layout.rs:250` / `:507` | Rect por modo / tramos de texto alrededor de huecos |

### 1.3b Medianil KDP automático (`render.rs`)

`RenderOpts.auto_gutter: Option<KdpGutter>` calcula el **medianil** (margen interior =
`PageConfig.margins.inner`) según el recuento de páginas, siguiendo la tabla KDP de tapa
blanda: el lomo "se come" más interior a más páginas. **Opt-in**: `None` ⇒ medianil manual.

| Páginas | Medianil |
|---|---|
| 24–150 | 0,375" |
| 151–300 | 0,5" |
| 301–500 | 0,625" |
| 501–700 | 0,75" |
| 701–828 | 0,875" |

El motor es **agnóstico de unidades**, por eso `KdpGutter.units_per_inch` convierte las
pulgadas de la tabla a las unidades de `PageConfig` (p.ej. un trim de 6" con `width=760`
⇒ `units_per_inch ≈ 126.7`). Solo afecta el **interior**; exterior/superior/inferior son
mínimos constantes de KDP (no dependen del recuento).

**Dependencia circular** (medianil → ancho de cuerpo → recuento → tramo de la tabla):
`resolve_kdp_gutter` itera (≤6 pasadas, cada una un flujo barato) hasta punto fijo. Se aplica
en `paginate` y `render_document_pdf`; **no** en `render_chapter_pdf` (el render incremental
por-capítulo no conoce el total del libro — el frontend debe reenviar el medianil resuelto si
quiere preview exacto).

## 1.4 Folios (`folio.rs`)

| Símbolo | Dónde | Rol |
|---|---|---|
| `FolioConfig` | `folio.rs:58` | Config global de folios (ver Parte 2.5) |
| `BandConfig` | `folio.rs:31` | Una banda (header/footer): `left`/`center`/`right`/`mirror` |
| `SideBandConfig` | `folio.rs:42` | Folio en margen exterior: `enabled`/`field`/`vpos` |
| `FieldKind` | `folio.rs:15` | `none`/`page_number`/`book_title`/`author`/`chapter_title`/`section_title`/`fixed_text` |

`section_title` muestra `Chapter.section_title` (subunidad genérica: el motor no sabe qué es
una "sección"/"parte"/"arco"). Uso típico con `mirror`: sección en verso, capítulo en recto.

## 1.5 Apertura de capítulo (`opening.rs`)

| Símbolo | Dónde | Rol |
|---|---|---|
| `OpeningConfig` | `opening.rs:87` | `enabled`, `sink`, `label_gap`, `show_folio`, `elements`, `capital` |
| `CapitalConfig` | `opening.rs:73` | Letra capital: `enabled`, `lines`, `align`, `gutter`, `font_size`, `small_caps` |
| `LabelElement` | `opening.rs:43` | Elemento del rótulo: `kind`, `text`, `font_size`, `style`, `align`, `space_before`, `space_after` |
| `ElemKind` | `opening.rs:13` | `roman`/`arabic`/`words`/`labeled`/`name`/`rule` |
| `ElemStyle` | `opening.rs:28` | `normal`/`small_caps`/`italic` |
| `Align` | `opening.rs:36` | `left`/`center`/`right` |
| `CapAlign` | `opening.rs:57` | `drop`/`hanging` |
| `ScapsScope` | `opening.rs:66` | `none`/`word`/`line` (versalitas tras la capital) |
| `roman(n)` / `spanish_words(n)` / `english_words(n)` / `words(lang,n)` / `element_text(...)` | `opening.rs` | Helpers de numeración/rótulo. `words` despacha por idioma (es/en con tablas; fr/de/it/pt → dígito árabe) |

## 1.6 Páginas especiales y motivos

| Símbolo | Dónde | Rol |
|---|---|---|
| `SpecialPage` | `special.rs:60` | Front/back matter (ver Parte 2.6). Campos nuevos: `page_span`, `lang`, `toc_size` |
| `SpecialKind` | `special.rs:18` | `cover`/`title`/`legal`/`dedication`/`epigraph`/`toc`/`foreword`/`afterword`/`acknowledgments`/`colophon`/`blank`/`custom` |
| `FolioMode` | `special.rs:36` | `none`/`roman`/`arabic` |
| `VBlock` | `special.rs:48` | Anclaje vertical: `top`/`center`/`bottom` |
| `RunningInsert` | `running.rs:35` | Motivo repetido (ver Parte 2.7) |
| `RunScope` | `running.rs:17` | `book` / `chapters {from, to}` |

**Índice (ToC) auto-generado**: una `SpecialPage` de `kind:"toc"` NO trae texto estático; el
motor la RELLENA con las entradas derivadas de los capítulos (folio real de cada uno, vía la
pasada previa de `paginate`). Agrupación genérica por `Chapter.group_label` (capítulos
consecutivos con la misma etiqueta → un encabezado de grupo). Es multipágina: el motor expande
`SpecialPage.page_span` según quepan las entradas. Sus `elements` se dibujan como ENCABEZADO
("ÍNDICE"/"Contents"…, texto del llamador) en la 1ª hoja. Lista solo capítulos de cuerpo y debe
vivir en front matter (el folio árabe del cuerpo reinicia → estable ante el largo del ToC).

## 1.7 Silueta e idioma (`silhouette.rs`, `hyphen.rs`)

| Símbolo | Dónde | Rol |
|---|---|---|
| `Silhouette` | `silhouette.rs:40` | Contorno de imagen para wrap suave |
| `SilMode` / `BlockMode` | `silhouette.rs` | Camino A (polígono) / B (muestreo); lado bloqueado |
| `DocLang` | `hyphen.rs:9` | Idioma del capítulo: `Es`/`En`/`Fr`/`De`/`It`/`Pt`. `from_code(str)` tolera ISO + nombre nativo/es |
| `QuoteStyle` | `hyphen.rs:21` | Glifos de comillas del idioma (`DocLang::quotes()`) |
| `break_offsets(word, lang, …)` | `hyphen.rs:32` | Cortes de guion (patrones Liang, los 6 idiomas) |

`DocLang` gobierna **guionado** (hypher), **comillas** (`smart_quotes`) y **números en
palabras** (`ElemKind::Words`): es/en con tablas propias, el resto cae a dígito árabe. El
idioma entra por `Chapter.lang` (capítulos) y `SpecialPage.lang` (páginas especiales).

## 1.8 Impresión: papel + marcas (`render.rs`, `pdf.rs`)

| Símbolo | Dónde | Rol |
|---|---|---|
| `PrintConfig` | `render.rs:101` | `paper_color:[u8;3]` (default blanco; `PAPER_CREAM`) + `marks:PrintMarks` |
| `PrintMarks` | `render.rs:119` | `enabled`, `bleed`, `crop_len`, `line_w`, `registration`, `color_bars`, `slug` |
| `pdf::Marks` | `pdf.rs` | Equivalente interno que consume `build_pdf` |

**Papel (crema) — preview vs export.** El canvas del editor TAMBIÉN es PDF
(`render_chapter` → pdf.js → canvas), no PNG. `pdfize_pages` distingue con un flag interno
`for_print`:

| Camino | Función | Papel | Guía del área imprimible |
|---|---|---|---|
| **Export** (libro entero) | `render_document_pdf` | **siempre blanco** (ignora `paper_color`) | **no** |
| **Preview** (canvas, por capítulo) | `render_chapter_pdf` | respeta `paper_color` (crema) | sí (borde gris) |
| **PNG** (legacy) | `render_one` | respeta `paper_color` | sí |

Es decir: el PDF que va a **imprenta** es siempre blanco y sin líneas guía; el crema es solo
presentación de preview. `render_special_pdf` (preview de specials) también respeta el papel.

Las **marcas** solo al PDF: al activarlas la página crece a
`media = trim + 2·(bleed + crop_len + 6)`, el contenido se traslada al centro y se dibujan
sangrado/corte/registro/barras/slug en el margen. Vive en `RenderOpts.print` y se expone por
el JSON `RenderReq.print` (§2.11). (Distinto de la **guía gris** del área imprimible, que es
solo del preview.)

## 1.9 Exportación reflowable: EPUB / DOCX / ODT (`export.rs`)

| Símbolo | Dónde | Rol |
|---|---|---|
| `export_epub(meta, chapters)` | `export.rs` | `Vec<u8>` con un `.epub` (EPUB 3 reflowable) |
| `export_docx(meta, chapters)` | `export.rs` | `.docx` (Word, OOXML) con el estilo por defecto (libro 6×9") |
| `export_docx_styled(meta, chapters, &DocStyle)` | `export.rs` | `.docx` cableando hoja/fuente/flujo/folio reales (§1.9b) |
| `export_odt(meta, chapters)` | `export.rs` | `.odt` (OpenDocument, OASIS) con el estilo por defecto |
| `export_odt_styled(meta, chapters, &DocStyle)` | `export.rs` | `.odt` con `DocStyle` (mismo que DOCX; embebido EN PLANO, sin ofuscación) |
| `BookMeta` | `export.rs` | `title`, `author`, `language`, `identifier` (vacío = se deriva), `cover:Option<Cover>` |
| `Cover` | `export.rs` | Portada EPUB: `bytes` (PNG/JPEG) + `mime`. DOCX/ODT la ignoran |

Ruta SEPARADA del paginador: generan desde el MODELO DE ENTRADA (`Chapter` + `runs` +
`group_label`), NO desde `PageLayout` (que son coordenadas fijas). No hay paginación ni saltos
fijos — el lector/Word/LibreOffice recompone. Mapeo: párrafos por `\n\n`; `runs` →
`<strong>/<em>/<u>/<s>` (EPUB), `<w:b/>/<w:i/>/<w:u/>/<w:strike/>` (DOCX) o spans con
`fo:font-weight/style` + `style:text-*` (ODT); super/sub/color/highlight también mapean en los
tres; párrafos de solo separadores (`***`/`---`) → corte de escena; `Chapter.group_label` →
encabezado de grupo + agrupación del índice (`nav.xhtml` en EPUB, `Heading1`/`Heading_20_1` en
DOCX/ODT). Cada capítulo (salvo el primero) ARRANCA EN PÁGINA NUEVA en DOCX/ODT
(`pageBreakBefore` / `fo:break-before` en el título). EPUB admite **portada** (`BookMeta.cover`);
las imágenes EN EL CUERPO aún no (el modelo de capítulo no marca imágenes inline).

## 1.9b `DocStyle`: hoja, fuente, flujo y folio para DOCX/ODT (`export.rs`)

EPUB es puro reflow (sin geometría), pero Word y LibreOffice SÍ tienen tamaño de hoja, márgenes,
fuente por defecto y folio. `DocStyle` los cablea para que el `.docx`/`.odt` se parezca al PDF y
no salga "solo texto". Unidades de ENTRADA en **px@96** (igual que el motor); el módulo convierte
a twips/half-points (DOCX) o cm/pt (ODT).

| Constructor / builder | Rol |
|---|---|
| `DocStyle::default()` | Libro 6×9" @96 (576×864 px), márgenes editoriales, cuerpo 18px, justificado, folio on |
| `DocStyle::from_page(&PageConfig, family)` | Deriva hoja/márgenes/interlineado del `PageConfig` REAL (la misma hoja que el PDF) + nombre de familia (p.ej. `ts.family()`). Espejo on si hay overrides inner/outer |
| `.with_embed(FontCatalog)` | EMBEBE las 4 faces (paridad con el PDF): DOCX ofusca a ODTTF (ECMA-376 §17.8: XOR 32 bytes con GUID invertida); ODT las pone EN PLANO bajo `Fonts/`. El nombre debe casar con `family` |
| `.with_flow(justify, first_line_indent_px, para_after_px)` | Flujo del cuerpo (vive en `RenderOpts`): justificado, sangría de 1ª línea, separación de párrafo |
| `.with_page_numbers(bool)` | Folio: número de página en el pie (DOCX `footer1.xml` con campo `PAGE`; ODT `<text:page-number>` en el master-page). Default on |

- **Fuente:** `from_page` toma el nombre de familia; va en `docDefaults` (DOCX) / `default-style`
  (ODT) Y en cada estilo de título (si no, Word/LO aplican su fuente de tema a los `Heading`).
- **Flujo:** la sangría de 1ª línea se ANULA en el párrafo de apertura (1º del capítulo y 1º tras
  título/escena/salto), como el motor la suprime tras la capital. El interlineado sale de
  `line_height/font_size`.
- **Folio decorado NO:** el reflujo no replica los folios laterales/gráficos del PDF (Word/LO no
  tienen folio por hoja); esto es el número de página nativo, el equivalente editorial.
- **Nada hardcodeado** (uso desde la app): geometría ← `PageConfig`, fuente ← `FontCatalog`
  resuelto (en PlumAi por package/API), flujo ← `RenderOpts` (`justify`/`paragraph_indent`/
  `para_spacing_em`), folio ← `FolioConfig.enabled`. Validado abriendo el `.odt`/`.docx` en
  LibreOffice (hoja 6×9", fuente embebida, saltos y folios correctos).

## 1.10b Calidad tipográfica: puntuación colgante + rejilla de base (`engine.rs`)

Dos opciones de flujo en `FlowConfig` (vía `RenderOpts.{hanging_punct, baseline_grid}`,
JSON `RenderReq.{hanging_punct, baseline_grid}`). Ambas **opt-in**, default false ⇒ salida
idéntica a la previa (lo garantiza el test de regresión PNG byte-a-byte). Afectan a PNG y
PDF por igual (operan sobre las coords de `Placement`, compartidas por ambos backends).

- **Puntuación colgante / márgenes ópticos (#3)** — `hanging_punct`. La puntuación de
  CIERRE (`. , ; : ! ? - – — ) ] » ” ’ " '`) sobresale del margen DERECHO en líneas
  justificadas (se descuenta su ancho antes de justificar → la justificación la empuja
  fuera); la de APERTURA (`« “ ‘ ¿ ¡ ( [ " '`) cuelga del margen IZQUIERDO (se desplaza
  solo ese token hacia afuera). No aplica a versalitas. LÍMITE: el modo COLUMNAS (`fill_span`)
  no lo aplica; el cuelgue izquierdo agranda levemente el 1er hueco de la línea.
- **Rejilla de base (#4)** — `baseline_grid`. Las baselines se enganchan a una grilla de
  paso `line_height` anclada en el `body_top` REGULAR (igual en todas las hojas) ⇒ las
  líneas coinciden entre páginas enfrentadas. El espacio entre párrafos (`para_gap`) y los
  separadores de escena se redondean a líneas enteras; la 1ª línea de una apertura (sink +
  rótulo) también se sube a la grilla. LÍMITE: el modo COLUMNAS no engancha.

## 1.10c Fallback de fuentes (`engine.rs`, `pdf.rs`)

El catálogo es EXCLUSIVO (4 faces de Amazon Endure); un glifo ausente (emoji, CJK, símbolos
raros) saldría como "tofu" □. La app comparte UN archivo de respaldo (`RenderReq.fallback_src`,
basename bajo la raíz) y el motor lo usa para esos glifos — el MISMO archivo en PNG y PDF, así
quedan alineados.

- **Aislamiento:** el respaldo vive en su PROPIO `FontSystem` (`Typesetter.fb`, vía
  `set_fallback(path)`), NO en el db primario. Añadirlo al db primario haría que cosmic-text
  pisara la fuente principal incluso en glifos cubiertos (verificado) — por eso van separados.
- **Cobertura:** por carácter, `glyph_id != 0` al shapear con la regular (`covers`, cacheado).
  El espacio/controles cuentan como cubiertos.
- **PNG / medición:** `coverage_runs` parte cada palabra en tramos cubierto/no-cubierto; los
  no-cubiertos se miden (`fb_measure`) y rasterizan (`draw_run_fb`) con el font-system de
  respaldo, a su x acumulada (kerning en la frontera de tramo: despreciado).
- **PDF:** `pdf_coverage_runs` da `(tramo, dx, es_fallback)`; cada tramo es un `TextRun` con
  `fallback`; `build_pdf` dibuja los de respaldo con el MISMO archivo cargado como `Font` de
  krilla. Si el archivo no carga, esos tramos caen a la primaria (peor, pero sin abortar).
- Carga perezosa (no recarga si el path no cambia). Sin `fallback_src` ⇒ comportamiento previo.

## 1.10d Fuente del cuerpo: usar/compartir otra letra (`engine.rs`, `main.rs`, `pdf.rs`)

El catálogo del cuerpo (las 4 faces: regular/bold/italic/bold-italic) ya NO es fijo: la app
puede sustituirlo por una fuente **subida por el usuario** sin reconstruir el `Typesetter`.
La misma fuente que se mide para el PNG se **empotra** en el PDF ⇒ compartir el PDF basta para
que se vea igual en cualquier máquina (krilla embebe las faces; no hace falta enviar el `.otf`).

- **Contrato JSON** (`RenderReq.font: FontReq`, §2.2): 4 basenames `regular`/`bold`/`italic`/
  `bold_italic` bajo la raíz del proyecto, mismo criterio que `fallback_src`/`image_src` (solo
  basename, sin traversal). `regular` vacío ⇒ catálogo del repo (Amazon Endure). Cada face
  secundaria vacía ⇒ cae a la regular. El frontend copia los archivos a la raíz y manda los
  nombres; subir el archivo y elegirlo es trabajo de la UI Tauri.
- **`catalog_of(req)`** (`main.rs`) arma el `FontCatalog`; los 4 comandos llaman
  `ts.ensure_catalog(catalog_of(&req))?` antes de `set_fallback`.
- **`Typesetter::ensure_catalog(cat)`** (`engine.rs`): recarga las 4 faces en un `FontSystem`
  EXCLUSIVO (db propia, sin las del sistema) y es **no-op si el catálogo coincide** con el activo
  (camino rápido en cada render). Invalida las cachés dependientes de la fuente (`measure`,
  `styled`, `coverage`) y recomputa `space_w`; `hyphen`/`paras` se conservan (son por idioma/
  contenido, no por fuente). El **fallback** (§1.10c) es independiente y se mantiene.
- **Atómico:** si la carga falla (la regular no existe / no parsea) devuelve `Err` y NO toca el
  estado ⇒ el documento sigue componiéndose con la fuente previa. Faces secundarias ausentes
  caen a la regular (sin pánico), igual que en `try_with_catalog`.
- **PDF / empotrado:** `build_pdf` carga las faces vía `ts.catalog()` (las MISMAS que se
  midieron), no un `repo_default()` hardcodeado ⇒ PNG ≡ PDF y la fuente queda embebida en el PDF
  exportado (válido para KDP). Cero cambios en `pdf.rs` para esta función.
- La carga compartida de faces vive en `Typesetter::build_font_system` (usada por el
  constructor y por `ensure_catalog`).

## 1.10 Navegación del PDF: outline + metadatos + enlaces (`pdf.rs`)

Solo en el camino **libro entero** (`render_document_pdf` → `build_pdf`). El render incremental
por-capítulo / por-special NO los emite (no conoce el documento completo). Todo se deriva de
los `Chapter` y del ToC; lo único configurable es `meta`.

| Símbolo | Dónde | Rol |
|---|---|---|
| `DocMeta` | `pdf.rs` | Metadatos del PDF: `title`, `authors:Vec<String>`, `subject`, `keywords:Vec<String>`, `lang`. Todo opcional (vacío = se omite). Re-exportado como `render::DocMeta` |
| `pdf::Bookmark` | `pdf.rs` | Nodo del outline (interno): `level` (0 raíz/grupo, 1 hijo), `title`, `page`, `y` |
| `pdf::Link` | `pdf.rs` | Enlace interno (interno): `from_page` + `rect` → `to_page` + `to_y` |
| `pdf::PdfExtras` | `pdf.rs` | Bundle `{meta, bookmarks, links}` que consume `build_pdf` |

- **Outline / marcadores (#5):** un nodo por capítulo; los `Chapter.group_label` consecutivos
  iguales se agrupan en un nodo padre (abierto por defecto) cuyo destino es su primer capítulo.
  Cada nodo salta a la 1ª hoja de arranque del capítulo (`XyzDestination`).
- **Metadatos (#6):** `DocMeta` → info dict + XMP (`título`/`autor(es)`/`asunto`/`keywords`/
  `idioma`). El productor `paged-rs` se fija SIEMPRE, aunque `meta` venga vacío.
- **Enlaces internos (#7):** cada línea de capítulo del **ToC** se vuelve una anotación `Link`
  clicable que salta a la hoja del capítulo. (No hay "ver pág. X" en el cuerpo todavía.)

**LIMITACIÓN — PDF/X:** krilla 0.8 solo expone validadores **PDF/A** y **PDF/UA**, no PDF/X
(que además exige perfil ICC/output-intent embebido). KDP acepta PDF normal con fuentes
embebidas (lo que ya se produce), así que PDF/X queda fuera de alcance por ahora.

---

# Parte 2 — Contrato consumidor (JSON que la app construye)

La app integradora arma **un** objeto `RenderReq` y lo manda por Tauri IPC. Mismo objeto para
los 4 comandos. Definición: `main.rs:101`.

## 2.1 Los 4 comandos

| Comando | Firma extra | Devuelve | Uso |
|---|---|---|---|
| `paginate_doc` | `(req)` | `Vec<SpanDto>` `{chapter_index, start_number, page_count}` | Layout barato; offsets por capítulo. Base del render incremental |
| `render_pdf` | `(req)` | `{pdf, pages, width, height}` (PDF base64 data-URL) | Documento completo a un PDF |
| `render_chapter` | `(req, start_number)` | igual que `render_pdf` | UN capítulo desde `start_number`. `req.chapters` = solo ese cap; `req.inserts` con páginas LOCALES |
| `render_document` | `(req)` | `{pages:[{png,...}], width, height, ...}` (PNG, **legacy**) | Una imagen por hoja. Solo para debug visual |

Invocación (frontend JS):
```js
const spans = await invoke("paginate_doc",   { req });
const { pdf } = await invoke("render_pdf",    { req });
const { pdf } = await invoke("render_chapter",{ req, startNumber: 1 });
```

## 2.2 `RenderReq` — campos

### Documento (obligatorios)

| Campo | Tipo | Rol |
|---|---|---|
| `page` | `PageConfig` | Geometría de hoja (§2.3) |
| `chapters` | `Chapter[]` | Cuerpo del libro (§2.8) |
| `folio` | `FolioConfig` | Folios/headers (§2.5) |
| `opening` | `OpeningConfig` | Apertura de capítulo (§2.9) |
| `justify` | bool | Justificar |
| `hyphenate` | bool | Guionar |
| `widows` | bool | Evitar viudas/huérfanas |
| `debug` | bool | Overlay de diagnóstico (rects, segmentos) |

### Insertos / imágenes

| Campo | Tipo | Rol |
|---|---|---|
| `inserts` | `InsertReq[]` *(opt)* | **Vía nueva**: N insertos por documento (§2.4). Vacío + comando PNG = se sintetiza uno con los campos legacy |
| `spec`, `caption`, `image_page`, `split_columns`, `silhouette`, `image_src`, `alpha_threshold`, `silhouette_infiltrate`, `silhouette_block`, `silhouette_mode`, `silhouette_epsilon` | varios | **Legacy** (un solo inserto). Solo aplica si `inserts` está vacío y vía `render_document`. Apps nuevas: usar `inserts` y dejar estos en su default |

### Aditivos del motor editorial (todos opcionales, `#[serde(default)]`)

| Campo | Tipo | Default | Rol |
|---|---|---|---|
| `page_overrides` | `PageOverrideReq[]` | `[]` | Override por hoja física: `{page, no_folio}` |
| `specials` | `SpecialPage[]` | `[]` | Front/back matter (§2.6) |
| `running` | `RunningInsert[]` | `[]` | Motivos repetidos (§2.7) |
| `paragraph_indent` | f32 | `0` | Sangría 1ª línea (px) |
| `para_spacing_em` | f32 | `0.4` | Espacio entre párrafos (em del cuerpo) |
| `smart_quotes` | bool | `false` | Comillas tipográficas |
| `hanging_punct` | bool | `false` | Puntuación colgante / márgenes ópticos (§1.10b) |
| `baseline_grid` | bool | `false` | Rejilla de base: baselines enganchadas a grilla `line_height` (§1.10b) |
| `scene_break` | `SceneBreakConfig` | `{style:none}` | Separador de escena (§2.10) |
| `quality` | string | `"preview"` | `"preview"` (imágenes ~1000px, PDF ligero) o `"final"` (resolución completa) |
| `print` | `PrintConfig` | `{paper blanco, sin marcas}` | Papel + marcas de imprenta (§2.11) |
| `auto_gutter` | `{units_per_inch}` \| null | `null` | Medianil interior automático por recuento (tabla KDP, §1.3b). `null` = medianil manual |
| `folio_ornaments` | `FolioOrnamentReq[]` | `[]` | Folio decorado por arco (§2.12) |
| `meta` | `DocMeta` | `{}` | Metadatos del PDF + base del outline/enlaces (§2.13). Solo `render_pdf` |
| `fallback_src` | string | `""` | Fuente de respaldo para glifos ausentes (emoji/CJK). Basename bajo la raíz, como `image_src` (§1.10c) |
| `font` | `FontReq` | `{}` | Fuente del CUERPO subida por el usuario. 4 basenames `regular`/`bold`/`italic`/`bold_italic` bajo la raíz. `regular` vacío ⇒ catálogo del repo; secundarias vacías ⇒ caen a la regular. Se empotra en el PDF (§1.10d) |

## 2.3 `PageConfig` (`layout.rs:48`)

```json
{
  "width": 595.0, "height": 842.0,   // puntos (= px del motor, 1:1). A4 aquí
  "margin": 56.0,                     // margen uniforme (fallback)
  "font_size": 11.0, "line_height": 15.4,
  "margins": {                        // opcional; cada lado opcional, cae a `margin`
    "top": 56.0, "bottom": 64.0,
    "inner": 70.0, "outer": 48.0      // inner=lomo, outer=corte; ESPEJAN en verso
  }
}
```

> Con `auto_gutter` (§1.3b, §2.11b) activo, `margins.inner` se **sobrescribe** con el medianil
> KDP calculado por recuento; el valor que mandes aquí solo sirve de tentativo inicial.

## 2.4 `InsertReq` (`main.rs:169`) + `ImageSpec` (`layout.rs:390`)

```json
{
  "page": 3,                          // física 1-based (cuenta blancas de chapter_start_recto)
  "caption": "",
  "split_columns": false,             // flujo del hueco: false=interrumpido, true=columnas
  "image_src": "lamina.png",          // ruta/nombre del PNG. Vacío = caja placeholder azul
  "silhouette": false,                // true = exclusión por CONTORNO (lee alfa de la imagen)
  "alpha_threshold": 128,
  "silhouette_infiltrate": false,
  "silhouette_block": "auto",         // auto | left | right | none
  "silhouette_mode": "poly",          // poly (Camino A) | sample (Camino B)
  "silhouette_epsilon": 2.0,
  "spec": {
    "mode": "box",                    // box | block | full_page | bleed | page_bleed
    "position": 5,                    // 1..9 (rejilla 3×3, como teclado numérico)
    "w": 200.0, "h": 150.0,           // tamaño EN PÁGINA (puntos), NO px del bitmap
    "pad_x": 0.0, "pad_y": 0.0,
    "gutter": { "top": 8, "right": 8, "bottom": 8, "left": 8 },  // "swap": respeto del texto
    "frame": {
      "style": "none",                // none|single|double_rule|scotch|triple|mitre|brackets
      "offset": 4.0, "thin": 1.0, "thick": 3.0, "sep": 2.0,
      "thick_outside": true, "bracket_len": 12.0, "color": [40, 40, 40]
    },
    "caption_side": "none",           // none | top | bottom
    "object_fit": "cover",            // fill | contain | cover  (opcional)
    "stack_dir": "vertical",          // vertical | horizontal  (opcional, default vertical)
    "stack_gap": 16.0                 // separación px entre apilados  (opcional, default 16)
  }
}
```

**Apilado de varios insertos** (box/bleed): si dos o más insertos comparten **misma página +
misma `position`**, el motor los reparte como un bloque (sin solaparse) en la dirección
`stack_dir`, con `stack_gap` px entre cada uno; el bloque entero se ancla por `position` y el
eje cruzado se alinea por su columna/fila. La dirección y el gap salen del PRIMER inserto del
grupo (orden del array); el orden de apilado = orden del array. Ambos campos son opcionales
(`#[serde(default)]`): omitirlos = apilado vertical con gap 16 → varios insertos en la misma
posición ya NO se pisan, sin cambiar el JSON. `full_page`/`page_bleed` no se apilan.

**Imagen vs silueta** (no confundir): la imagen se dibuja SIEMPRE que `image_src` no esté vacío.
La silueta (`silhouette:true`) es solo un modo de exclusión opcional ENCIMA de esa imagen.
`image_src` vacío + sin silueta → caja placeholder azul.

`ImageData` (cuando se pasa por código Rust, no JSON): `rgba` debe ser **RGBA premultiplicado,
4 canales, `len==w*h*4`**, con `w`/`h` = px REALES del bitmap (no el tamaño en página).

## 2.5 `FolioConfig` (`folio.rs:58`)

```json
{
  "enabled": true,
  "header_h": 24.0, "footer_h": 24.0,
  "number_start": 1,                  // número mostrado en la hoja física 1
  "book_title": "Mi libro", "author": "Autor", "fixed_text": "",
  "chapter_start_recto": true,        // capítulos arrancan en impar (inserta blanca si toca)
  "hide_header_on_chapter_start": true,
  "hide_footer_on_chapter_start": false,
  "header": { "left": "none", "center": "book_title", "right": "page_number", "mirror": true },
  "footer": { "left": "none", "center": "none",       "right": "none",        "mirror": false },
  "side":   { "enabled": false, "field": "page_number", "vpos": 0.5 },  // opcional, margen exterior
  "uppercase": false,                 // opcional: todo el folio a MAYÚSCULAS
  "fixed_recto": "", "fixed_verso": "",// opcional: FixedText distinto por paridad
  "folio_size": 0.0                   // opcional: tamaño px del folio (header/footer/lateral).
                                      //   0 = usa el del cuerpo; el leading escala con él
}
```
`FieldKind`: `none`/`page_number`/`book_title`/`author`/`chapter_title`/`section_title`/`fixed_text`.
`section_title` = `Chapter.section_title` (subunidad genérica). Con `mirror`: típico sección en
verso + capítulo en recto. `mirror:true` → `left`=INTERIOR, `right`=EXTERIOR (espejan por paridad).

## 2.6 `SpecialPage` (`special.rs:60`) — front/back matter

```json
{
  "kind": "title",                    // cover|title|legal|dedication|epigraph|toc|
                                      // foreword|afterword|acknowledgments|colophon|blank|custom
  "before_chapter": 0,                // 0=antes de todo; k=entre cap k-1 y k; >=len=al final
  "block": "center",                  // top | center | bottom (anclaje vertical de la pila)
  "folio": "roman",                   // none | roman (i,ii,iii) | arabic
  "elements": [ /* LabelElement[] (§2.9), opcional */ ],
  "force_recto": false,               // opcional: arranca en impar (inserta blanca si verso)
  "image_src": "",                    // opcional: imagen full-page (portada ilustrada)
  "image_fit": "cover",               // opcional: fill|contain|cover
  "image_bleed": false,               // opcional: true=a sangre; false=dentro del cuerpo
  "page_span": 1,                     // opcional: hojas físicas que ocupa. El motor lo EXPANDE
                                      //   solo para kind:"toc" (índice largo); resto = lo dado
  "lang": "es",                       // opcional: idioma de la página (para ElemKind:"words")
  "toc_size": 0.0                     // opcional: tamaño px de las ENTRADAS del índice (solo
                                      //   kind:"toc"). 0 = usa el del cuerpo; afecta líderes,
                                      //   leading y la PAGINACIÓN del ToC. El folio de la
                                      //   hoja (nº abajo) NO escala: queda en tamaño cuerpo
}
```
`kind:"blank"` = hoja en blanco pura (no dibuja elementos ni folio).

**`kind:"toc"` (índice auto-generado)**: el motor IGNORA que sea estático y RELLENA la página
con una entrada por capítulo (`título · líderes de puntos · folio real`) + un encabezado de
grupo cada vez que cambia `Chapter.group_label`. Los `elements` que pongas se dibujan como
ENCABEZADO del índice (p.ej. un `rule` con texto `"ÍNDICE"`). Es multipágina automáticamente
(`page_span` lo calcula el motor). Restricciones: lista solo capítulos de cuerpo y debe ir en
front matter (`before_chapter: 0`). `toc_size` cambia el tamaño de las entradas (y recalcula
cuántas caben por hoja → el `page_span`); el encabezado (`elements`) y el folio de la hoja
mantienen su propio tamaño.

## 2.7 `RunningInsert` (`running.rs:35`) — motivo repetido

```json
{
  "spec": { /* ImageSpec (§2.4) */ },
  "image_src": "ornamento.png",       // opcional
  "scope": { "kind": "book" },        // { "kind": "book" } | { "kind": "chapters", "from": 0, "to": 2 }
  "skip_chapter_start": false         // opcional: omitir la 1ª hoja de cada cap (rótulo)
}
```
No participa del flujo (no excluye texto): pura decoración (adorno de esquina, filete de
margen, marca de agua a sangre). Se espeja en verso vía `place_image`.

## 2.8 `Chapter` (`folio.rs:145`)

```json
{
  "title": "Capítulo 1",
  "text": "Texto plano del capítulo…\n\nPárrafos separados por línea en blanco.",
  "lang": "es",                       // opcional (default "es"): es|en|fr|de|it|pt
                                      //   → guionado + comillas + números en palabras
  "runs": [ /* StyledRun[], opcional */ ],
  "section_title": "",                // opcional: subunidad genérica → FieldKind:"section_title"
  "group_label": ""                   // opcional: agrupa el ToC (caps consecutivos con igual
                                      //   etiqueta → un encabezado de grupo)
}
```
`section_title`/`group_label` son genéricos: el motor no sabe qué es una "parte"/"arco"/"tomo".
La app los mapea a su dominio (p.ej. `group_label` = nombre del arco). Viajan con el `Chapter`,
así que `render_chapter`/`render_chapter_pdf` (incremental) los respetan.
`StyledRun` (`engine.rs:369`) — estilos en línea (alternativa a `text` plano; su concatenación
debe igualar `text`):
```json
{ "text": "negrita", "style": { "bold": true, "italic": false, "underline": false, "strike": false } }
```
`text` plano y `runs` son excluyentes: si `runs` no está vacío, es la fuente del contenido.

`RunStyle` — campos ADITIVOS nuevos (todos `#[serde(default)]`, opcionales):
```json
{ "color": [200, 0, 0],          // tinta del run (RGB); ausente = color del cuerpo
  "highlight": [255, 255, 0],    // marcador detrás del texto (RGB); ausente = sin resaltado
  "script": "super" }            // "normal" (default) | "super" | "sub"
```
- `color`/`highlight` NO cambian la geometría (solo tinta); el resaltado puentea el espacio
  entre palabras contiguas del mismo color (como marcador real). PNG + PDF (`under_rects`) +
  EPUB (`span` con css inline) + DOCX (`w:color` / `w:shd`).
- `script`: super/subíndice — tamaño `SCRIPT_SCALE` (0.62 del cuerpo) y baseline desplazada
  (sube 0.36 em / baja 0.14 em). El ancho se mide al tamaño reducido (caché propia); no se
  guiona. EPUB `<sup>/<sub>`; DOCX `vertAlign`.

**Salto de página manual** — un párrafo cuyo ÚNICO contenido sea `[pagebreak]`, `[pb]` o
`<pagebreak>` fuerza el corte de hoja en ese punto (`engine::para_is_page_break`). El marcador
no se imprime: cierra la hoja actual y el texto que sigue arranca en la siguiente. Va en el
flujo del capítulo (`text` o como un `StyledRun` aislado), entre líneas en blanco como
cualquier párrafo:
```
…fin de esta sección.

[pagebreak]

Esta línea abre una hoja nueva…
```
Notas: si cae al inicio de una hoja recién abierta no inserta una hoja en blanco (se ignora,
no encadena saltos); respeta paridad/folio como cualquier corte.

**Salto de columna manual** — `[columnbreak]`, `[colbreak]` o `[cb]` (párrafo aislado). Cierra
la columna actual; el texto sigue en la siguiente. SOLO tiene efecto en **modo columnas** (la
banda de un inserto con `split_columns`, que parte el renglón en 2 segmentos); fuera de columnas
se ignora (no se imprime). Como el salto de página, si cae al inicio de una columna vacía se
omite (no encadena).

**Bloque keep-together** — `[keep]` … `[endkeep]` (o `[/keep]`), cada marcador en su propio
párrafo. Los párrafos ENTRE ellos no se parten entre hojas: si el bloque no entra entero al pie
de la hoja, baja completo a la siguiente. Excepción: si el bloque es más alto que una hoja
(imposible mantenerlo junto) se permite el corte. Útil para que un subtítulo no quede huérfano
al pie (envuelve subtítulo + 1er párrafo). Anidamientos colapsan al bloque exterior; un
`[endkeep]` sin abrir se ignora. Los marcadores no se imprimen. Implementado en `decide_keep`
(`engine.rs`), por lo que convive con la lógica de viudas/huérfanas y de "no cortar en guion".

**Subtítulos `[h2]` / `[h3]`** — un párrafo que ARRANCA con `[h2] ` o `[h3] ` (marcador +
espacio + texto) es un subtítulo dentro del capítulo: el marcador no se imprime, el párrafo
va en **negrita** (face real del catálogo) y `[h2]` además se escala (`H2_SCALE` = 1.18 del
cuerpo, misma interlínea — no rompe la rejilla). Llevan **keep-with-next implícito**: el
subtítulo nunca queda solo al pie de la hoja — baja entero con el párrafo siguiente (grupo
keep automático; si el siguiente ya está en un `[keep]` explícito, el subtítulo se une a ese
grupo). No se guionan. En EPUB exportan como `<h3>/<h4>`; en DOCX como `Heading3/Heading4`.

**Ancla de imagen `[anchor:ID]`** — párrafo aislado, emitido por la app JUSTO antes del
párrafo al que se quiere anclar un inserto (`ID` = id estable del inserto, sin espacios ni
`]`). NO imprime ni rompe la hoja: viaja con el texto y aterriza en la hoja donde caiga ese
párrafo. `engine::para_is_anchor` lo detecta; `strip_keep_markers` lo quita y registra el
índice del párrafo que le sigue; `flow_document` (con `anchor_out:Some`) reporta `(ID, hoja
física)`. Resuelve la página de un inserto que debe **seguir al texto** sin que la app
replique el cálculo de paginación. Flujo de uso recomendado (frozen, sin loop):
1. `resolve_anchors(...)` con `inserts` = SOLO los huecos fijos (no los anclados) → mide la
   maqueta sin realimentación hueco↔texto y devuelve `Vec<(ID, hoja)>`.
2. La app asigna esa `page` a cada inserto anclado y rinde/pagina normal (el marcador se
   stripea, el hueco queda en la hoja resuelta).
```
…el héroe abrió la puerta.

[anchor:6f2a-…-b1]

Al otro lado lo esperaba el dragón…   ← el inserto se ancla a ESTE párrafo
```
Limitación: la decisión es congelada (se mide sin el hueco anclado); si al meter el hueco
éste empuja su propio párrafo más allá del borde, la imagen queda en la hoja donde el párrafo
*arranca* y algo de texto puede derramar a la siguiente — acotado, nunca oscila.

Todos los marcadores van como párrafo de un solo token (entre líneas en blanco), en `text` o
como un `StyledRun` aislado — salvo `[h2]`/`[h3]`, que son PREFIJO de su párrafo. No hay "no
cortar aquí" a nivel de párrafo suelto (use `[keep]`). En EPUB/DOCX los marcadores de flujo
(`[keep]`, `[endkeep]`, `[columnbreak]`, `[anchor:…]`…) se descartan (allí no hay hojas/columnas).

## 2.9 `OpeningConfig` (`opening.rs:87`) + `LabelElement`

```json
{
  "enabled": true,
  "sink": 40.0,                       // hundimiento del rótulo desde el tope del cuerpo (px)
  "label_gap": 16.0,                  // espacio rótulo → cuerpo
  "show_folio": false,                // mostrar folio en la página de apertura
  "elements": [
    { "kind": "labeled", "text": "Capítulo", "font_size": 14.0,
      "style": "small_caps", "align": "center", "space_before": 0.0, "space_after": 8.0 },
    { "kind": "name", "text": "", "font_size": 22.0,
      "style": "normal", "align": "center", "space_before": 0.0, "space_after": 0.0 }
  ],
  "capital": {
    "enabled": true,
    "lines": 3,                       // alto del hueco en líneas
    "align": "drop",                  // drop | hanging
    "gutter": 6.0, "font_size": 48.0,
    "small_caps": "word"              // none | word | line  (versalitas tras la capital)
  }
}
```
`ElemKind`: `roman`/`arabic`/`words` (número en palabras, español)/`labeled` ("Capítulo 3")/
`name` (título del cap)/`rule` (filete o carácter). `ElemStyle`: `normal`/`small_caps`/`italic`.
`Align`: `left`/`center`/`right`.

## 2.10 `SceneBreakConfig` (`engine.rs:186`) — separador de escena

```json
{
  "style": "glyph",                   // none | glyph | space | line | image
  "glyph": "⁂",                       // opcional: "⁂", "* * *", "❦", o custom (solo style=glyph)
  "space_before": 12.0, "space_after": 12.0,
  "rule_width_frac": 0.30,            // opcional (solo style=line): ancho del filete / ancho del cuerpo
  "image_h": 48.0,                    // opcional (solo style=image): alto de la viñeta (pt)
  "image_src": "vineta.png"           // opcional (solo style=image): PNG de la viñeta (el motor lo decodifica)
}
```
Detecta párrafos compuestos solo de separadores (`- * _ · • — – ~` repetidos ≥2) y los
reemplaza por: ornamento centrado (`glyph`), solo espacio (`space`), un filete horizontal
centrado (`line`) o una **viñeta/imagen** centrada (`image`, alto `image_h`, decorado de
`image_src`). `none` = los deja literal.

## 2.11 `print` (`render.rs:PrintConfig`) — papel + marcas de imprenta

```json
{
  "paper_color": [250, 244, 229],     // RGB del papel (default blanco [255,255,255]); crema aquí
  "marks": {                          // marcas de imprenta (solo PDF). Default: enabled=false
    "enabled": true,
    "bleed": 9.0,                     // sangrado por lado (pt)
    "crop_len": 18.0,                 // largo de las marcas de corte
    "line_w": 0.5,                    // grosor de líneas (corte/registro)
    "registration": true,             // dianas de registro centradas en cada lado
    "color_bars": true,               // barra de muestras de color
    "slug": "Libro — v1"              // texto fuera del trim (vacío = sin slug)
  }
}
```
Todo es opcional (`#[serde(default)]` a nivel objeto): `{}` = papel blanco sin marcas; basta
mandar `paper_color` para solo tintar, o `marks.enabled` para activar marcas con el resto por
default. El **papel** (crema) afecta el **preview** (canvas/PNG); el **PDF de export es
siempre blanco** (§1.8). Las **marcas** solo el PDF (agrandan la hoja: `media =
trim + 2·(bleed + crop_len + 6)`, el contenido se centra y las marcas van al margen).

## 2.11b `auto_gutter` (`render.rs:KdpGutter`) — medianil KDP automático

```json
{
  "units_per_inch": 126.7   // unidades de PageConfig por pulgada (trim 6" con width 760)
}
```
Opcional (`null` = medianil manual). Cuando está, `paginate`/`render_pdf` calculan el recuento
y fijan `margins.inner` según la tabla KDP de tapa blanda (§1.3b). Solo el interior; iteran la
dependencia circular hasta estabilizar. `render_chapter` (incremental) **no** lo aplica.

## 2.12 `folio_ornaments` — folio decorado por arco

```json
[
  { "group_label": "Primer arco", "image_src": "folio-a.png", "width": 54, "height": 30 },
  { "group_label": "Segundo arco", "image_src": "folio-b.png", "width": 54, "height": 30 }
]
```
Una viñeta (imagen chiquita, idealmente con hueco central) que se dibuja **centrada detrás del
número de página**, con el número encima. Se elige por `Chapter.group_label` (arco);
`group_label` vacío = fallback para capítulos sin arco. `width`/`height` = caja en pt (la imagen
encaja dentro, centrada). La viñeta sigue la posición del folio (footer/header/lateral) que
definas en `folio`. No aparece en páginas sin número (blancas, o `no_folio`).

## 2.13 `meta` (`pdf::DocMeta`) — metadatos + navegación del PDF

```json
{
  "title": "Mi libro",                  // título del PDF (vacío = se omite)
  "authors": ["Autora Una"],            // autor(es); lista vacía = se omite
  "subject": "Novela",                  // asunto/descripción (dc:description)
  "keywords": ["ficción", "viaje"],     // palabras clave
  "lang": "es"                          // idioma BCP-47 del documento
}
```
Solo lo usa `render_pdf` (libro entero). Todo opcional (`{}` = sin metadatos explícitos; el
productor `paged-rs` se fija igual). Además de los metadatos, el camino libro-entero genera
SIEMPRE (sin config) el **outline/marcadores** (capítulos, agrupados por `group_label`) y los
**enlaces internos** clicables de cada línea del ToC → su capítulo (§1.10). PDF/X no está
soportado por krilla 0.8 (ver §1.10).

---

## Ejemplo mínimo de `RenderReq`

Libro de un capítulo, sin imágenes, folio con número a la derecha:

```json
{
  "page": { "width": 420, "height": 595, "margin": 48, "font_size": 11, "line_height": 15.4 },
  "justify": true, "hyphenate": true, "widows": true, "debug": false,
  "chapters": [
    { "title": "Capítulo 1", "text": "Había una vez…\n\nSegundo párrafo.", "lang": "es" }
  ],
  "folio": {
    "enabled": true, "header_h": 22, "footer_h": 22, "number_start": 1,
    "book_title": "Demo", "author": "", "fixed_text": "",
    "chapter_start_recto": true,
    "hide_header_on_chapter_start": true, "hide_footer_on_chapter_start": false,
    "header": { "left": "none", "center": "book_title", "right": "page_number", "mirror": true },
    "footer": { "left": "none", "center": "none", "right": "none", "mirror": false }
  },
  "opening": {
    "enabled": true, "sink": 36, "label_gap": 14, "show_folio": false,
    "elements": [
      { "kind": "labeled", "text": "Capítulo", "font_size": 13, "style": "small_caps",
        "align": "center", "space_before": 0, "space_after": 8 }
    ],
    "capital": { "enabled": true, "lines": 3, "align": "drop", "gutter": 6,
                 "font_size": 44, "small_caps": "word" }
  }
}
```
Todos los aditivos (`inserts`, `specials`, `running`, `scene_break`, etc.) se omiten →
comportamiento clásico de capítulos. El motor los rellena con sus defaults.

---

# Parte 3 — Eventos del visor (frontend → anfitrión)

El visor PDF (capa de texto pdf.js sobre el canvas) emite eventos Tauri que la app anfitriona
escucha. Permite seleccionar texto, copiarlo y navegar al lugar de origen.

## 3.1 `text-selected`

Se emite al soltar una selección de texto (mouseup / Shift+flechas / Ctrl+C). El texto también
se copia al portapapeles (`navigator.clipboard`, con fallback al `copy` nativo). Idempotente:
no repite la misma selección salvo copia forzada.

Payload:

| Campo | Tipo | Significado |
|---|---|---|
| `text` | `string` | Texto seleccionado (trim) |
| `chapter` | `number` | Índice de capítulo (0-based) — coincide con `chapter_index` de `SpanDto` |
| `chapter_title` | `string` | Título del capítulo, o `Capítulo N` si falta |
| `page` | `number` | Hoja física global (1-based) |
| `local` | `number` | Página dentro del capítulo (1-based) |

Escucha (anfitrión):
```js
window.__TAURI__.event.listen("text-selected", (e) => {
  const { text, chapter, page } = e.payload;
  // copiar / citar / navegar a chapter+page
});
```

Permiso: cubierto por `core:event:default` (incluido en `core:default` de
`capabilities/default.json`). No requiere comando Rust.

---

## Notas de integración

- **Fuentes**: NO viajan en el JSON. Son 4 `.otf` en disco; el motor abre las rutas él mismo
  (`FontCatalog`). La build usa `Typesetter::new()` → `repo_default()`: env `PAGED_RS_FONTS` si
  está definido, si no `CARGO_MANIFEST_DIR/../fonts`. Para fuentes propias:
  `Typesetter::with_catalog(fs, lh, FontCatalog::amazon_endure(dir))`. Robustez: si falta una
  face bold/italic/bold-italic se cae a la regular (sin pánico); solo la regular es obligatoria
  (`try_with_catalog` devuelve `Result`).
- **Imágenes**: se pasan por `image_src` (ruta), el motor las decodifica y cachea (lazy) por
  `src + quality`. Por código Rust directo: `ImageData` con buffer RGBA premultiplicado.
- **Idioma (i18n)**: el motor NO genera ningún texto de dominio — todas las palabras visibles
  ("Índice", "Capítulo", nombres de grupo/sección) las provee el llamador (en `elements`,
  `title`, `group_label`, `section_title`). Lo único dependiente de idioma que el motor genera
  son guionado, comillas y números-en-palabras, y eso lo decide `Chapter.lang`/`SpecialPage.lang`
  (es/en/fr/de/it/pt). El llamador entrega el idioma; el motor no asume ninguno salvo el default `"es"`.
- **Coordenadas**: origen arriba-izquierda, +y abajo. 1 px del motor = 1 punto PDF.
- **Compat**: todo lo nuevo es `#[serde(default)]`. Un `RenderReq` viejo sigue válido.
- **Exportación EPUB/DOCX/ODT**: es **API Rust** (`export.rs`, §1.9 / §1.9b), NO un comando Tauri
  en este repo. DOCX/ODT toman además un `DocStyle` (hoja/fuente/flujo/folio); EPUB no (puro
  reflow). El modelo de entrada (`Chapter`) ya trae todo lo necesario; la geometría/fuente/flujo
  se derivan de `PageConfig`/`FontCatalog`/`RenderOpts` (nada hardcodeado).
- **Pendiente / mejoras de calidad**: ver `ROADMAP.md` (sección "Mejoras de calidad"):
  line-breaking óptimo (Knuth–Plass), versalitas/ligaduras OpenType reales, notas al pie,
  tablas, RTL/CJK, fallback de fuentes (ya están: outline/metadata/enlaces del PDF — §1.10;
  puntuación colgante + baseline grid — §1.10b; PDF/X no, krilla 0.8 no lo expone). El
  roadmap editorial base (páginas especiales, folios, escena, ToC, marcas, export, etc.) está
  implementado.
