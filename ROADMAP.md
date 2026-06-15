# Roadmap · paged-rs

Estado del motor editorial. Lo hecho vive en `src-tauri/src/` con ejemplos en
`src-tauri/examples/` y la superficie pública en `docs/API.md`. Este archivo lista solo lo
que FALTA (más una lista corta de lo hecho como índice). **No urgente.**

## Pendiente

### A2 (resto) — Separador de escena: secuencia de imágenes
Hechos: `glyph`, `space`, `line` (filete) e `image` (una viñeta, `SceneStyle::Image` +
`RenderOpts.scene_image` / `scene_break.image_src`+`image_h`). Falta solo la variante
`images-sequential` / `images-random` (rotar entre VARIAS viñetas por arco). Menor.

### J (caveats) — Marcas de imprenta
La feature está (sangrado, crop, registro, barras, slug — `RenderOpts.print.marks`). Quedan
dos limitaciones menores:
- el motor es RGB, no CMYK real → las barras de color son muestras aproximadas;
- el sangrado de IMÁGENES a sangre no se autoextiende al bleed (usar imagen ya dimensionada).

### Exportación a formatos REFLOWABLES (Word / EPUB) — HECHO
`export.rs`: `export_epub(meta, chapters)` y `export_docx(meta, chapters)` → `Vec<u8>`.
Generan del MODELO DE ENTRADA (`Chapter` + `runs` + `group_label`), no del paginador (no hay
shaping ni paginación; el lector/Word recompone). Mapeo: párrafos por `\n\n`, runs →
`<strong>/<em>/<u>/<s>` (EPUB) y `<w:b/>/<w:i/>/<w:u/>/<w:strike/>` (DOCX); cortes de escena
→ `<hr class="scene"/>` / párrafo `Scene`; `group_label` → encabezado de grupo + agrupación
en `nav.xhtml`/headings. ZIP vía dep `zip`. EPUB 3 válido (mimetype stored primero, OPF+nav);
DOCX OOXML mínimo (document/styles/core). **Portada EPUB** soportada (`BookMeta.cover`:
imagen + página `cover.xhtml` + `properties="cover-image"`). Ejemplo `examples/export_book.rs`;
tests `export.rs` (xmllint-clean, estilos, escena, agrupación, portada). PENDIENTE menor:
imágenes EN EL CUERPO (el modelo `Chapter` no marca imágenes inline) y EPUB fixed-layout
(envolvería el PDF/PNG — nicho).

**Ampliado (2026-06):** ODT añadido (`export_odt`/`export_odt_styled`); DOCX/ODT ganan
`DocStyle` (hoja, fuente+embebido, flujo justificado/sangría/interlineado, salto por capítulo,
folio al pie). Validado en LibreOffice. **Plan para acercar reflujo al PDF (DOCX/ODT/EPUB):
ver [`docs/roadmap-export.md`](docs/roadmap-export.md)** — matriz de paridad + tiers (Tier 1
barato: fuente embebida en EPUB, ToC navegable, guionado, comillas, viudas, metadatos; Tier 2
front-matter/running heads; Tier 3 imágenes inline; Tier 4 lo no-replicable).

### P — Rendimiento de paginación
P1/P2/P3/P5/P7 hechos (salida píxel-idéntica, verificado por el test que compara PNG byte a
byte). Quedan dos, ambos marginales:

- **P3** ✅ HECHO — bucle de guionado corta temprano (`engine.rs`): offsets ascendentes ⇒
  ancho del prefijo monótono ⇒ `break` al primero que no cabe. Mismo `best`, ~mitad de medidas.
- **P5** ✅ HECHO — cache de guionado: `Typesetter::break_offsets` cachea por `(idioma, mins) →
  palabra → offsets`; el lookahead de viudas + overflow ya no re-silabean. Bench (8 caps,
  207 hojas, columna estrecha con mucho guion): paginación 10.7 → 8.2 ms/iter (~1.3×).
- **P7** ✅ HECHO — `measure_styled()` cacheado por `(tamaño, italic, texto)`; rótulos/ToC/
  versalitas dejan de re-shapear.
- **P4** — descartado: re-medir el trozo con guion como `frag+hyphen_w` en vez de medir
  `"frag-"` cambiaría el ancho (kerning) → afectaría la justificación. No vale el riesgo.
- **P6** — pendiente, solo importa con SILUETAS densas: `poly_at` scan lineal → binary search;
  presortear huecos por banda (ojo: las bandas de silueta varían, revisar correctitud); alloc
  de `cols` con `infiltrate`. Bajo impacto en documentos sin siluetas.
- **P8** ✅ HECHO (2026-06-10) — paquete de rendimiento 2.4×: bench `paginate` 21.8 → 9.0
  ms/iter (8 caps, 207 hojas; paginación IDÉNTICA, misma cuenta de hojas). Cuatro piezas:
  1. `decide_keep` reordenado: regla del guion ANTES del lookahead de viudas → el lookahead
     se compone desde el cursor REAL de la hoja siguiente y se devuelve keyed por ese cursor
     (reuse 60% → 80%; sin cascada de empujes: un empuje por regla, como siempre).
  2. Caché de TOKENIZACIÓN por capítulo (`paras_cache`, Arc, clave = hash fx del contenido +
     estilo completo de los runs + idioma/flags): repaginar no re-tokeniza (tok 2.6 → 0.07
     ms/iter). Tope burdo de 64 entradas.
  3. `FxHasher` propio (algoritmo rustc-hash, sin dep) en `measure_cache` (ahora array por
     face, sin hash del rol), `hyphen_cache` interior y `styled_cache`: >1M lookups/paginación
     dejan SipHash.
  4. Placements MOVIDOS (no clonados) de `LineInfo` a `PageLayout` (~60k Strings menos por
     paginación) y sin clone del texto del capítulo al tokenizar.
  Además: módulo `engine::prof` (contadores atómicos always-on) y el bench los imprime —
  perfilado sin herramientas externas.

## Mejoras de calidad / capacidades faltantes (no en el roadmap previo)

Gaps de un motor editorial "serio" que aún NO tiene paged-rs, agrupados por impacto.
Verificado contra el código actual (line-breaking greedy, small caps fake, sin outline PDF,
sin fallback de fuentes, etc.).

### A. Calidad tipográfica (lo que más se nota en el resultado)
1. **Line-breaking óptimo (Knuth–Plass)** — hoy es *greedy* (palabra a palabra). KP optimiza
   el párrafo entero → menos "ríos" de espacio y mejor justificación. Es EL diferenciador de
   calidad de un motor de composición (lo de TeX/InDesign). Grande pero alto valor.
2. **Versalitas y figuras REALES (OpenType)** — las small caps son *fake* (mayúscula escalada).
   `smcp`/`onum`/`liga` de la fuente darían versalitas y cifras de estilo antiguo de verdad.
   cosmic-text ya hace shaping; falta exponer features.
3. **Puntuación colgante / márgenes ópticos** ✅ HECHO — `FlowConfig.hanging_punct`
   (`engine.rs`): la puntuación de cierre sobresale del margen derecho (justificado) y la de
   apertura del izquierdo. Opt-in (default false). PNG+PDF. LÍMITE: no en modo columnas.
4. **Rejilla de base (baseline grid)** ✅ HECHO — `FlowConfig.baseline_grid` (`engine.rs`):
   baselines enganchadas a grilla `line_height` anclada en `body_top` → coinciden entre
   páginas enfrentadas; `para_gap`/escena se redondean a líneas enteras. Opt-in. LÍMITE: no
   en modo columnas. (El pie sigue "ragged" por viudas/huérfanas; eso es ortogonal.)

### B. PDF "de verdad" (krilla ya lo soporta, NO lo usamos — wins fáciles)
5. **Marcadores/outline del PDF** ✅ HECHO — `pdf.rs` arma el outline desde los capítulos
   (agrupados por `group_label`, grupo abierto por defecto) vía `set_outline`. Solo libro
   entero (`render_document_pdf`).
6. **Metadatos del PDF** ✅ HECHO — `DocMeta` (título/autor(es)/asunto/keywords/idioma) →
   `set_metadata` (info dict + XMP). El productor `paged-rs` se fija siempre. `RenderReq.meta`.
7. **Enlaces internos** ✅ HECHO (parcial) — cada línea de capítulo del ToC es una anotación
   `Link` clicable que salta al capítulo (`XyzDestination`). Pendiente: "ver pág. X" en cuerpo.
   **PDF/X** descartado: krilla 0.8 solo expone validadores PDF/A y PDF/UA, no PDF/X (que
   además exige perfil ICC/output-intent). KDP acepta PDF normal con fuentes embebidas (lo que
   ya producimos).

### C. Estructura de contenido (crítico para NO-ficción; menor para novela)
8. **Notas al pie / al final** — fluir notas al pie de página, partiéndolas entre hojas. Ausente.
9. **Tablas y listas** (viñetas/numeradas con sangría colgante). Ausente.
10. **Subtítulos dentro del capítulo (H2/H3)** ✅ HECHO (2026-06-10) — marcadores `[h2] …` /
    `[h3] …` como PREFIJO de párrafo (`strip_keep_markers`): el marcador se quita, el párrafo
    va en negrita (face real); `[h2]` además escala (`H2_SCALE` 1.18, misma interlínea). Llevan
    **keep-with-next implícito** (grupo keep automático con el párrafo siguiente; si el
    siguiente trae `[keep]` explícito, se une a ese grupo). No se guionan. EPUB `<h3>/<h4>`,
    DOCX `Heading3/Heading4`; los marcadores de flujo (`[keep]`/`[columnbreak]`) se descartan
    en reflowable. Tests `tests/features_inline.rs` + `tests/export.rs`. (El bloque
    **`[keep]`…`[endkeep]`** ✅ y los saltos `[columnbreak]`/`[pagebreak]` ✅ ya estaban.)
11. **Índice analítico (subject index)** alfabético — distinto del TOC.
12. **Figuras flotantes ancladas al texto** — hoy los insertos van por nº de página fijo, no
    "flotan" cerca de su mención.

### D. i18n profundo (según mercado objetivo)
13. **RTL/bidi** (árabe/hebreo) y **CJK** (sin guionado, corte entre caracteres, reglas kinsoku).
    El layout asume LTR.
14. **Idioma por *run*** (hoy por capítulo) y más idiomas de números-en-palabras.

### E. Robustez
15. **Fallback de fuentes** ✅ HECHO (2026-06-06). La app comparte el ARCHIVO de respaldo
    (`RenderReq.fallback_src`) → el motor lo carga en un font-system AISLADO (`Typesetter.fb`,
    `set_fallback`); la primaria nunca lo ve (evita que cosmic-text la pise). Cobertura por
    carácter vía glyph_id≠0 (`covers`, cacheado); los tramos sin cubrir se miden/dibujan con el
    respaldo en PNG (`draw_run_fb`) y PDF (`pdf_coverage_runs` → `TextRun.fallback` → krilla con
    el MISMO archivo) → alineados. Sin `fallback_src` = comportamiento previo (tofu). Tests
    `tests/font_fallback.rs`.
16. **Palabra más ancha que la columna** ✅ HECHO — `fill_band` (`engine.rs`): si una palabra
    no cabe ni en una LÍNEA COMPLETA (URL gigante), corte FORZADO por carácter (sin guion);
    si cabe en una línea llena, se mueve ENTERA (no se orfanizan trozos por un segmento
    estrecho de hueco/inserto). Además hypher con feature `alloc` (palabras >45 bytes ya no
    panican). Tests `tests/overflow_break.rs`.
17. **Color/resaltado en texto y super/subíndice** ✅ HECHO (2026-06-10) — `RunStyle` gana
    `color: Option<[u8;3]>` (tinta), `highlight: Option<[u8;3]>` (marcador detrás del texto,
    puentea espacios entre palabras contiguas del mismo color) y `script: normal|super|sub`
    (escala `SCRIPT_SCALE` 0.62 + baseline ±, medido al tamaño real vía `measure_run_at` con
    face del catálogo). Aditivo al JSON (`serde(default)`). PNG (`paint_color`/`draw_run_at`)
    + PDF (`runs_from_placements`: `under_rects` para resaltado, TextRun con face/size/color)
    + EPUB (sup/sub/span css) + DOCX (vertAlign/color/shd). Tests `tests/features_inline.rs`.
    OJO: la caché de tokenización hashea el `RunStyle` COMPLETO (color/script incluidos).

### Recomendación de priorización
- **Wins rápidos y alto valor:** #5 + #6 + #7 — outline + metadata + TOC clicable en el PDF.
  ✅ HECHOS (ver sección B). PDF/X queda fuera (krilla 0.8 no lo expone).
- **Alto valor, esfuerzo medio/grande:** #4 baseline grid ✅ + #3 puntuación colgante ✅ hechos.
  Queda #1 Knuth–Plass (justificación óptima, el gran diferenciador) y #2 OpenType
  (versalitas/ligaduras reales; ojo: dos shapers PNG/PDF deben coincidir).
- **Según necesidad:** #8 notas al pie (si habrá no-ficción). Robustez: #15 fallback ✅ + #16
  overflow ✅ hechos.

## Hecho (índice)

- **Páginas especiales** (front/back matter), **folio lateral**, **inserto repetido**.
- **Tipografía de párrafo** (sangría, espaciado, comillas) + **folio fino** (mayúsculas, texto
  por paridad, números en palabras).
- **Separadores de escena**: `glyph` / `space` / `line` (filete) / `image` (viñeta).
- **Folio decorado**: viñeta por arco (`group_label`) detrás del número de página
  (`RenderOpts.folio_ornaments` / `RenderReq.folio_ornaments`). Ej. `examples/folio_ornament.rs`.
- **Índice (ToC) auto-generado** con agrupación (`Chapter.group_label`) y multipágina;
  el motor lo rellena con folios reales. Ejemplo `examples/toc.rs`.
- **Título de sección en el folio** (`FieldKind::SectionTitle` + `Chapter.section_title`).
- **Papel configurable** (crema, `PAPER_CREAM`) + **marcas de imprenta** (sangrado/corte/
  registro/barras/slug). Ejemplo `examples/print_marks.rs`.
- **Multilenguaje**: `DocLang` es/en/fr/de/it/pt → guionado, comillas por idioma
  (`“ ”`/`« »`/`„ "`), números en palabras (es/en). Idioma por `Chapter.lang`/`SpecialPage.lang`.
- **Robustez de fuentes**: `try_with_catalog` (fallback de faces, sin pánico), env `PAGED_RS_FONTS`.
- **Exportación reflowable**: EPUB 3 (con portada) + DOCX desde el modelo de entrada (`export.rs`).
- **`print` en el JSON**: `RenderReq.print` expone papel + marcas al frontend (`PrintConfig` deserializable).
- **Rendimiento** P1 (lookahead reusado) + P2 (medición anidada) + P3 (break de guionado) +
  P5 (cache de guionado) + P7 (cache de `measure_styled`). Bench: `examples/bench_paginate.rs`.
