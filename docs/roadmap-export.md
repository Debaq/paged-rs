# Roadmap de exportación reflowable (DOCX · ODT · EPUB)

Objetivo: acercar los entregables **reflowables** al PDF de imprenta. El PDF es *layout fijo*
(coordenadas exactas); DOCX/ODT/EPUB son *reflujo* (Word/LibreOffice/lector recomponen). Por eso
**hay cosas del PDF que NO se replican** por diseño: se aproximan o se marcan como N/A (ver Tier 4).

Ruta de código: todo vive en `export.rs` (modelo de entrada `Chapter` + `runs`, NO el paginador).
La geometría/fuente/flujo se cablean con `DocStyle` (§1.9b de `docs/API.md`) — **nada hardcodeado**.

---

## Estado actual (matriz de paridad)

`✅` hecho · `◐` parcial · `❌` falta · `—` no aplica al formato

| Capacidad (la tiene el PDF) | EPUB | DOCX | ODT |
|---|:--:|:--:|:--:|
| Tamaño de hoja + márgenes (+espejo lomo) | — | ✅ | ✅ |
| Fuente del cuerpo (nombre) | ✅ | ✅ | ✅ |
| Fuente EMBEBIDA | ✅ | ✅ | ✅ |
| Fuente en los títulos | ✅ | ✅ | ✅ |
| Justificado | ✅ | ✅ | ✅ |
| Sangría 1ª línea + apertura sin sangría | ✅ | ✅ | ✅ |
| Interlineado configurable | ✅ | ✅ | ✅ |
| Separación entre párrafos | ✅ | ✅ | ✅ |
| Salto de página por capítulo | ✅ (1 archivo/cap) | ✅ | ✅ |
| Folio (número de página) | — sin páginas | ✅ | ✅ |
| Runs bold/italic/underline/strike | ✅ | ✅ | ✅ |
| Runs color/highlight/super/sub | ✅ | ✅ | ✅ |
| Subtítulos `[h2]`/`[h3]` | ✅ | ✅ | ✅ |
| Corte de escena `* * *` | ✅ | ✅ | ✅ |
| Índice (ToC) navegable | ✅ (`nav.xhtml`) | ✅ campo TOC | ✅ |
| Guionado automático (por idioma) | ✅ | ✅ | ✅ |
| Comillas tipográficas | ✅ | ✅ | ✅ |
| Idioma por capítulo/run (`lang`) | ✅ | ✅ | ✅ |
| Viudas/huérfanas | ✅ | ✅ | ✅ |
| Metadatos ricos (subject/keywords) | ✅ | ✅ | ✅ |
| Páginas especiales (portada/créditos/dedicatoria) | ◐ solo portada | ❌ | ❌ |
| Encabezado corriente (running head título/autor) | — | ❌ | ❌ |
| Rótulo de apertura (Capítulo N + número-en-palabras + versalitas) | ❌ | ❌ | ❌ |
| Capital (letra capital / drop cap) | ❌ | ❌ | ❌ |
| Corte de escena en modo imagen (viñeta) | ❌ | ❌ | ❌ |
| Imágenes EN EL CUERPO (inline) | ❌ | ❌ | ❌ |
| Versalitas / OpenType real (ligaduras) | ❌ | ❌ | ❌ |
| Enlaces internos / "ver pág X" | ◐ nav | ❌ | ❌ |
| Insertos posicionados 1-9 / silueta / folio decorado / marcas imprenta | — | — | — |

---

## Tier 1 — ✅ HECHO (2026-06)

Implementado en `export.rs` + cableado en PlumAi (`export_book_docx/odt/epub`). Resumen:

- **EPUB con `DocStyle`** (`export_epub_styled`): fuente EMBEBIDA (`@font-face`, faces en plano
  bajo `OEBPS/fonts/`) + CSS derivado (familia, interlineado, sangría 1ª línea en em, separación,
  justificado, guionado, viudas/huérfanas). El EPUB ya no usa el CSS fijo.
- **ToC navegable** DOCX (campo `TOC \o "1-4" \h` + `updateFields`) y ODT (`text:table-of-content`
  con entradas enlazadas a marcadores en los títulos). EPUB ya tenía `nav.xhtml`.
- **Comillas tipográficas**: `book_blocks` aplica el `smartify` del motor por idioma de capítulo.
- **Guionado**: DOCX `autoHyphenation`, ODT `fo:hyphenate`, EPUB `hyphens:auto`.
- **Idioma**: primario en `docDefaults`/`default-style`/`html`; override por capítulo (run/span/
  xhtml) cuando difiere.
- **Viudas/huérfanas**: DOCX `widowControl`, ODT/EPUB `orphans/widows` = 2.
- **Metadatos**: `BookMeta.subject` + `keywords` → DOCX `core.xml`, ODT `meta.xml`, EPUB `opf`.

Controles en `DocStyle`: `with_text_features(hyphenate, smart_quotes)`, `with_toc(bool)` (los
valores vienen de `RenderOpts.hyphenate`/`smart_quotes` y la config, nada hardcodeado). Tests:
`tier1_docx_*`, `tier1_epub_*`. **Pendiente de tu compilación + validación en LibreOffice.**

### (referencia) lo que cubría este tier

Cierra los `❌`/`◐` más baratos. Casi todo es "emitir más XML", sin tocar el modelo.

- **EPUB: traer la fuente embebida + `DocStyle`** (S–M). Hoy el EPUB usa un CSS fijo sin fuente
  ni flujo configurable. Añadir `@font-face` (las 4 faces en `OEBPS/fonts/`, en plano como ODT) +
  `export_epub_styled(meta, chapters, &DocStyle)` que derive `font-family`, interlineado, sangría
  y separación del `DocStyle` en vez del CSS literal. Embebido EPUB = idéntico criterio a ODT.
- **DOCX/ODT: índice (ToC) navegable** (M). El EPUB ya agrupa; falta en Word/LO.
  - DOCX: campo `TOC` (`<w:sdt>`/`fldSimple w:instr="TOC \o ..."`) + marcadores en los títulos.
  - ODT: `<text:table-of-content>` con su `text:index-body`.
- **Guionado automático por idioma** (S). DOCX: `<w:autoHyphenation/>` en `settings.xml` + `w:lang`
  por run/párrafo. ODT: `fo:hyphenate="true"` + `style:country/language`. EPUB: `lang=".."` por
  capítulo + `hyphens: auto` en CSS. El idioma sale de `Chapter.lang` (ya existe).
- **Comillas tipográficas** (S). El motor las aplica en layout, pero el export manda texto crudo.
  Replicar la conversión `" ' → " " ' '` (por idioma) sobre el texto de los spans en `export.rs`.
- **Idioma por capítulo** (S). Etiquetar cada capítulo con su `lang` (alimenta corrector +
  guionado): DOCX `w:lang`, ODT `style:language/country`, EPUB `xml:lang`.
- **Viudas/huérfanas** (S). DOCX `<w:widowControl/>`, ODT `fo:orphans`/`fo:widows`, EPUB
  `orphans/widows` CSS. Default editorial 2/2.
- **Metadatos ricos** (S). Pasar `subject`/`keywords` (ya en `DocMeta` del PDF) a: DOCX
  `docProps/core.xml`+`app.xml`, ODT `meta.xml` (`dc:subject`, `meta:keyword`), EPUB `content.opf`.

## Tier 2 — Estructura editorial — ✅ CERRADO (2026-06)

Running heads, folio exterior par/impar, front/back matter (3 formatos), rótulo de apertura
(3 formatos) y folio fino romano+reinicio (DOCX) hechos. Único resto: folio fino en ODT
(reinicio de numeración ODF — ver nota abajo).

- **Encabezado corriente (running heads)** — ✅ HECHO (2026-06). DOCX: `header1/2.xml` par/impar
  (`evenAndOddHeaders`), verso=autor (izq), recto=título (der). ODT: `style:header`/`header-left`
  en el master-page con estilos `HRight`/`HLeft`. `DocStyle.running_heads` + `with_running_heads`
  (cableado en PlumAi a `folio.enabled`). Verso/recto en ODT requiere `mirror` (encuadernado).
- **Folio exterior par/impar** — ✅ HECHO. Folio al borde de corte (recto derecha / verso
  izquierda) vía `footer1/2.xml` (DOCX) y `footer`/`footer-left` (ODT). `DocStyle.folio_outer`.
- **Páginas especiales / front-matter** — ✅ HECHO texto, los 3 formatos (2026-06).
  `export_docx_book`/`export_odt_book`/`export_epub_book(meta, chapters, &[SpecialPage], style)`
  (wrappers `*_styled` siguen sin specials). Cada `SpecialPage` se ubica por `before_chapter`
  (0=front, k=entre caps, ≥n=back) y sus `LabelElement`s → párrafos estilados (alineación, tamaño,
  versalitas/itálica, separación). DOCX/ODT: cada special en su hoja, front antes del índice.
  EPUB: cada special su propio xhtml (`matterNNN.xhtml`) en el spine, front antes de los capítulos.
  PlumAi pasa `inputs.specials`. **Imágenes de specials (portada ilustrada): NO aún → Tier 3.**
  Portada,
  créditos/copyright, dedicatoria, portadilla, página de "Índice". Requiere mapear los
  `SpecialPage` del modelo a párrafos con estilo (no a una hoja pintada). EPUB: extender más allá
  de la portada actual.
- **Encabezado corriente (running heads)** (M). DOCX/ODT: header con título de capítulo y/o autor.
  - DOCX: `header1.xml` + campo `STYLEREF "Heading 1"` (nombre de capítulo vivo) y/o texto autor.
  - ODT: `<style:header>` en el master-page con `<text:chapter text:display="name"/>`.
  - Par/impar distintos (verso=autor, recto=capítulo) vía `titlePg`/`evenAndOddHeaders` (DOCX) y
    master-pages izquierda/derecha (ODT).
- **Folio fino** — ✅ HECHO DOCX (2026-06). `DocStyle.folio_roman_front` (+`with_roman_front`):
  si hay front matter (índice o specials bc==0), el front va en una SECCIÓN con folio romano
  (`<w:pgNumType w:fmt="lowerRoman"/>` en un `sectPr` de párrafo) y el cuerpo abre otra sección que
  reinicia a 1 arábigo (`w:fmt="decimal" w:start="1"`). Ambas comparten hoja/márgenes/headers
  (`sect_inner`). PlumAi lo ata a `folio.enabled`. **ODT: PENDIENTE** — el reinicio de secuencia de
  página en ODF (master-page switch + restart) usa atributos que no pude validar sin LibreOffice;
  se deja la numeración arábiga continua para no arriesgar romper el `.odt`. EPUB: N/A (sin páginas).
  El folio exterior par/impar ya está hecho (arriba).
- **Rótulo de apertura de capítulo** — ✅ HECHO (2026-06). `export_*_book(..., opening:
  Option<&OpeningConfig>, ...)`. Variante `Block::OpeningLabel(Vec<LabelLine>)` emitida por
  `book_blocks` justo antes del título; cada `LabelElement` del `OpeningConfig` se resuelve con
  `opening::element_text(el, número, título, lang, unnumbered)` (número = `opening_number` o
  posición+1). Omite `Name`/`Inline` (no duplicar el título). Render: DOCX `docx_label_xml`
  (keepNext + smallCaps), ODT estilos `ML{n}` (keep-with-next), EPUB `<p>` inline. El rótulo se
  lleva el salto de página si es el 1er bloque del capítulo. PlumAi pasa `Some(&inputs.opening)`.

## Tier 3 — Riqueza tipográfica y gráfica (mayor esfuerzo)

- **Imágenes EN EL CUERPO (inline)** (L) — **bloqueante: extender el modelo**. `Chapter`/`runs` no
  marcan imágenes hoy. Una vez marcadas: DOCX `w:drawing`/`a:blip` + media en `word/media/`; ODT
  `draw:frame`/`draw:image` + `Pictures/`; EPUB `<img>` + `OEBPS/images/`. Es la mayor brecha
  funcional con el PDF para libros ilustrados.
- **Capital (letra capital / drop cap)** (M). EPUB `p.first::first-letter { float:left; ... }`;
  DOCX `<w:framePr w:dropCap="drop" w:lines="3"/>`; ODT `style:drop-cap style:lines="3"`. La
  "capital elevada" del motor se aproxima con tamaño grande sin float.
- **Corte de escena en modo imagen (viñeta)** (M). Cuando el `SceneBreak` es imagen, embeber la
  viñeta centrada en lugar de `* * *`. Depende de la infraestructura de imágenes (Tier 3 inline).
- **Versalitas / OpenType** (M–L). `font-variant: small-caps` / `<w:smallCaps/>` /
  `fo:font-variant="small-caps"`; ligaduras vía `font-feature-settings`. Aproximado: el motor aún
  no hace OpenType real (ver ROADMAP #2).
- **Enlaces internos / referencias** (M). "Ver pág. X" no tiene sentido en reflujo, pero sí
  referencias cruzadas a capítulos/secciones (DOCX `REF`/hyperlink a marcador, ODT
  `text:bookmark-ref`, EPUB `<a href>`).

## Tier 4 — Lo que el reflujo NO replica (documentar, NO intentar)

Inherentes al layout fijo del PDF; en reflujo son N/A o quedarían "rotos":

- Posicionamiento absoluto de insertos (las 9 posiciones), columnas, y **silueta/text-wrap**.
- **Folios decorados/laterales** (viñeta por arco detrás del número, folio en la banda lateral).
- **Marcas de imprenta** (sangrado/corte/registro/barras/slug) y **papel crema** — son de impresión.
- **Rejilla de base** exacta y **capital con métricas exactas** (alturas medidas en px del motor).
- Saltos fijos de columna / `[columnbreak]` / `[keep]` (el lector decide el corte; ya se descartan).

---

## Dependencia transversal (desbloquea Tier 2/3)

**Extender el modelo de entrada** (`Chapter`/`runs`/`SpecialPage`) para que el export reciba:
imágenes inline marcadas, rótulo de apertura estructurado y front-matter como contenido (no como
hoja pintada). Sin esto, Tier 3-imágenes y Tier 2-front-matter quedan bloqueados. Es el mayor
trabajo de arquitectura del roadmap; el resto de Tier 1 es independiente y se puede hacer ya.

## Orden sugerido

1. **Tier 1 completo** primero (barato, cierra la mayoría de `❌` y mejora EPUB a la par de DOCX/ODT).
2. **Tier 2 front-matter + running heads** (lo que más "se ve" como libro).
3. **Modelo de imágenes inline** → desbloquea Tier 3.
4. Capital / viñeta / versalitas como pulido final.
