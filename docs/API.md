# API · paged-rs

Referencia de superficie. Dos partes:

1. **Motor (Rust)** — structs y funciones públicas que expone la librería (`src-tauri/src/`).
2. **Contrato consumidor (JSON)** — lo que CUALQUIER app integradora debe construir y mandar:
   el objeto `RenderReq` campo×campo + los 4 comandos Tauri.

> Convención: `archivo.rs:línea` apunta al código fuente. Tipos `serde` = se (de)serializan
> tal cual desde/hacia el frontend. `#[serde(default)]` = campo **opcional** (omitir = default,
> compat total). El resto son **obligatorios** en el JSON.

---

# Parte 1 — Superficie pública del motor

## 1.1 Entrada y orquestación (`render.rs`)

Funciones de alto nivel que una app Rust llamaría directo (sin pasar por Tauri):

| Función | Dónde | Devuelve | Rol |
|---|---|---|---|
| `render_document(ts, page, opts, chapters, folio, opening, specials, inserts, overrides, running)` | `render.rs:790` | `Vec<PageImage>` | Render PNG (raster, una imagen por hoja) |
| `render_document_pdf(...)` (misma firma) | `render.rs:1018` | `Vec<u8>` | Render PDF vectorial (krilla), un archivo |
| `paginate(ts, page, opts, chapters, folio, opening, inserts)` | `render.rs` | `Vec<ChapterSpan>` | Layout barato sin dibujar → offsets por capítulo |

Tipos de E/S de estas funciones:

| Tipo | Dónde | Rol |
|---|---|---|
| `RenderOpts` | `render.rs:75` | Opciones no-geométricas (justify, hyphenate, widows, debug, sangría, espaciado, comillas, scene_break) |
| `PageImage` | `render.rs:65` | Una hoja PNG + metadata (`png`, `placed`, `chapter_index`, `is_chapter_start`, `is_blank`, `has_image`) |
| `ChapterSpan` | `render.rs:534` | Por capítulo: `chapter_index`, `start_number`, `page_count` |
| `InsertInput<'a>` | `render.rs:95` | Inserto resuelto: `page`, `spec`, `caption`, `columns`, `image:Option`, `sil:Option` |
| `ImageData<'a>` | `render.rs:31` | Píxeles: `rgba:&[u8]` (RGBA **premultiplicado**, `len==w*h*4`), `w`, `h` (px reales del bitmap) |
| `SilParams` | `render.rs:39` | Silueta (exclusión por contorno): `threshold`, `swap`, `mode`, `epsilon`, `infiltrate`, `block` |
| `PageOverride` | `render.rs:108` | Override por hoja: `page`, `no_folio` |
| `SpecialInput<'a>` | `render.rs:116` | `SpecialPage` + sus píxeles full-page |
| `RunningInput<'a>` | `render.rs:123` | `RunningInsert` + sus píxeles |

## 1.2 Núcleo de composición (`engine.rs`)

| Símbolo | Dónde | Rol |
|---|---|---|
| `Typesetter::new(font_size, line_height)` | `engine.rs:449` | Construye con fuentes `repo_default()` (ruta fija de build) |
| `Typesetter::with_catalog(font_size, line_height, cat)` | `engine.rs:456` | Construye con `FontCatalog` propio (la app elige las fuentes) |
| `Typesetter::flow_document(...)` | `engine.rs:704` | **API core**: capítulos+config → `Vec<PageLayout>` |
| `FontCatalog` | `engine.rs` (~270) | 4 `PathBuf` por rol; `amazon_endure(dir)`, `repo_default()` |
| `FlowConfig` | `engine.rs:126` | Calidad del flujo (ver tabla abajo) |
| `Chapter` | `folio.rs:145` | `title`, `text`, `lang`, `runs` — un capítulo de entrada |
| `StyledRun` | `engine.rs:369` | Tramo de texto con estilo: `text`, `style:RunStyle` |
| `RunStyle` | `engine.rs:347` | `bold`, `italic`, `underline`, `strike` (todos opcionales) |
| `SceneBreakConfig` / `SceneStyle` | `engine.rs:186` / `:174` | Separador de escena (`***`/`---` → ornamento/espacio) |
| `smartify(text)` | `engine.rs` | Comillas tipográficas (rectas → `“ ” ‘ ’`) |
| `PageLayout` / `Placement` | `engine.rs:63` / `:29` | Salida del flujo: una página / una palabra colocada |

`FlowConfig` (`engine.rs:126`):

| Campo | Rol |
|---|---|
| `justify` | Justifica (reparte sobrante en espacios; no la última línea de párrafo) |
| `hyphenate` | Permite partir con guion (patrones Liang es/en) |
| `left_min` / `right_min` | Mín. de letras antes/después del guion |
| `max_consec_hyphen` | Máx. de líneas seguidas terminadas en guion |
| `widow_orphan_min` | Mín. de líneas juntas a cada lado del corte de página (2 = sin viudas/huérfanas) |
| `indent` | Sangría de 1ª línea (px) |
| `para_gap` | Espacio vertical extra entre párrafos (px) |
| `smart_quotes` | Comillas tipográficas |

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

## 1.4 Folios (`folio.rs`)

| Símbolo | Dónde | Rol |
|---|---|---|
| `FolioConfig` | `folio.rs:58` | Config global de folios (ver Parte 2.5) |
| `BandConfig` | `folio.rs:31` | Una banda (header/footer): `left`/`center`/`right`/`mirror` |
| `SideBandConfig` | `folio.rs:42` | Folio en margen exterior: `enabled`/`field`/`vpos` |
| `FieldKind` | `folio.rs:15` | `none`/`page_number`/`book_title`/`author`/`chapter_title`/`fixed_text` |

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
| `roman(n)` / `spanish_words(n)` / `element_text(...)` | `opening.rs:119` / `:139` / `:169` | Helpers de numeración/rótulo |

## 1.6 Páginas especiales y motivos

| Símbolo | Dónde | Rol |
|---|---|---|
| `SpecialPage` | `special.rs:60` | Front/back matter (ver Parte 2.6) |
| `SpecialKind` | `special.rs:18` | `cover`/`title`/`legal`/`dedication`/`epigraph`/`toc`/`foreword`/`afterword`/`acknowledgments`/`colophon`/`blank`/`custom` |
| `FolioMode` | `special.rs:36` | `none`/`roman`/`arabic` |
| `VBlock` | `special.rs:48` | Anclaje vertical: `top`/`center`/`bottom` |
| `RunningInsert` | `running.rs:35` | Motivo repetido (ver Parte 2.7) |
| `RunScope` | `running.rs:17` | `book` / `chapters {from, to}` |

## 1.7 Silueta e guionado

| Símbolo | Dónde | Rol |
|---|---|---|
| `Silhouette` | `silhouette.rs:40` | Contorno de imagen para wrap suave |
| `SilMode` / `BlockMode` | `silhouette.rs` | Camino A (polígono) / B (muestreo); lado bloqueado |
| `break_offsets(...)` / `DocLang` | `hyphen.rs:32` | Cortes de guion / idioma de guionado |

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
| `scene_break` | `SceneBreakConfig` | `{style:none}` | Separador de escena (§2.10) |
| `quality` | string | `"preview"` | `"preview"` (imágenes ~1000px, PDF ligero) o `"final"` (resolución completa) |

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
  "fixed_recto": "", "fixed_verso": ""// opcional: FixedText distinto por paridad
}
```
`FieldKind`: `none`/`page_number`/`book_title`/`author`/`chapter_title`/`fixed_text`.
`mirror:true` → `left`=INTERIOR, `right`=EXTERIOR (espejan por paridad recto/verso).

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
  "image_bleed": false                // opcional: true=a sangre; false=dentro del cuerpo
}
```
`kind:"blank"` = hoja en blanco pura (no dibuja elementos ni folio).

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
  "lang": "es",                       // opcional (default "es"): "es" | "en" — guionado
  "runs": [ /* StyledRun[], opcional */ ]
}
```
`StyledRun` (`engine.rs:369`) — estilos en línea (alternativa a `text` plano; su concatenación
debe igualar `text`):
```json
{ "text": "negrita", "style": { "bold": true, "italic": false, "underline": false, "strike": false } }
```
`text` plano y `runs` son excluyentes: si `runs` no está vacío, es la fuente del contenido.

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
  "style": "glyph",                   // none | glyph | space
  "glyph": "⁂",                       // opcional: "⁂", "* * *", "❦", o custom (solo style=glyph)
  "space_before": 12.0, "space_after": 12.0
}
```
Detecta párrafos compuestos solo de separadores (`- * _ · • — – ~` repetidos ≥2) y los
reemplaza por el ornamento centrado (`glyph`) o solo espacio (`space`). `none` = los deja literal.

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

## Notas de integración

- **Fuentes**: NO viajan en el JSON. Son 4 `.otf` en disco; el motor abre las rutas él mismo
  (`FontCatalog`). La build actual usa `Typesetter::new()` → ruta fija `CARGO_MANIFEST_DIR/../fonts`.
  Para fuentes propias: `Typesetter::with_catalog(fs, lh, FontCatalog::amazon_endure(dir))`.
- **Imágenes**: se pasan por `image_src` (ruta), el motor las decodifica y cachea (lazy) por
  `src + quality`. Por código Rust directo: `ImageData` con buffer RGBA premultiplicado.
- **Coordenadas**: origen arriba-izquierda, +y abajo. 1 px del motor = 1 punto PDF.
- **Compat**: todo lo nuevo es `#[serde(default)]`. Un `RenderReq` viejo sigue válido.
- **Pendientes** (no en esta API todavía): ver `ROADMAP.md` — scene-break modos imagen/filete,
  ToC auto, fondo crema, marcas de imprenta, multilenguaje.
