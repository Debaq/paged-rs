# Manual del motor **paged-rs**

> Compositor de texto en Rust que rompe texto en páginas con huecos dinámicos
> (imágenes, capitulares, siluetas). Salida PNG (raster) o PDF (vectorial).
> El frontend que viene en el repo es **solo una demo de prueba**, no parte del motor.
>
> **Referencia de API completa** (superficie pública del motor + contrato JSON que arma
> cada app integradora): [`docs/API.md`](docs/API.md). Este manual explica el *porqué*;
> la API lista el *qué* (cada struct, comando y campo).

---

## 1. Qué es el motor

paged-rs es un **typesetter** (motor de composición tipográfica). Recibe capítulos de
texto + configuración de página + imágenes a insertar, y devuelve páginas listas.
No es un editor ni una app: es una librería Rust.

Vive en `src-tauri/src/`, expuesto en `lib.rs`:

| Módulo | Rol |
|---|---|
| `engine.rs` | Núcleo: medición, flujo de líneas, paginación, viudas/huérfanas, guionado |
| `layout.rs` | Geometría: rectángulos, márgenes, segmentos libres, colocación de imágenes |
| `render.rs` | Composición de capas (imagen→marco→texto→folios) y salida PNG/PDF |
| `pdf.rs` | Backend PDF vía **krilla** |
| `folio.rs` | Encabezados/pies y números de página |
| `opening.rs` | Apertura de capítulo (capitular + rótulo) |
| `silhouette.rs` | Wrap de texto alrededor del contorno de una imagen |
| `hyphen.rs` | Guionado con patrones Liang (es/en) |

Librerías: **cosmic-text** (shaping + medir glifos + rasterizar, NO hace layout de
líneas), **tiny-skia** (PNG), **krilla** (PDF), **hypher** (guion), **serde** (JSON).

---

## 2. Cómo paginan: el algoritmo

Entrada principal: `Typesetter::flow_document()` (`engine.rs:576`). Devuelve
`Vec<PageLayout>`, una por página física. Flujo determinístico (no iterativo → converge):

1. **Tokenizar.** Cada capítulo → párrafos de tokens mono-estilo (`plain_to_paras` /
   `runs_to_paras`, `engine.rs:136`). Token = trozo sin espacio; `space_before` marca
   hueco de palabra.

2. **Por página → `fill_page()`** (`engine.rs:721`):
   - Calcula los **huecos** de la banda (imagen + capitular + silueta) vía `HoleSource::band()`.
   - `line_segments()` (`layout.rs:507`) convierte cada renglón en **tramos libres**
     alrededor de los huecos: filtra huecos que cruzan la banda, los intersecta con el
     ancho útil, fusiona y devuelve segmentos ≥ ancho mínimo.

3. **Por renglón → `fill_band()`** (`engine.rs:877`):
   - **Greedy palabra-por-palabra** en cada segmento.
   - Si no cabe → parte con guion (`break_offsets()`, `hyphen.rs:32`), busca el mayor corte que entra.
   - Justificación (`justify_seglines`, `engine.rs:1088`): reparte sobrante entre
     espacios; no justifica última línea de párrafo.

4. **Viudas/huérfanas** (`decide_keep()`, `engine.rs:1024`): nunca 1 línea sola al pie
   ni 1 sola al inicio de la siguiente página; nunca corta página en guion.

El motor trabaja **solo** en la banda `[body_top, body_bottom]`. Folios van aparte.

**Coordenadas:** origen arriba-izquierda, y hacia abajo. Píxeles del motor = puntos PDF
(1:1). Baseline PDF = `top + 0.80 * font_size` (`ASCENT_RATIO`, `render.rs`).

Salida:
- PNG → `render_document()` (raster vía tiny-skia)
- PDF → `render_document_pdf()` → `build_pdf()` (`pdf.rs:127`, vía krilla)

Límite anti-bucle: `MAX_PAGES = 2000` (`engine.rs:590`).

---

## 3. Cómo recibe las fuentes

**No vienen del frontend ni del usuario.** Son 4 archivos en disco; la app que integra
el motor le pasa **RUTAS** (no bytes), y el motor abre los archivos él mismo.

- Fuente: **Amazon Endure**, 4 `.otf` en `paged-rs/fonts/` (`engine.rs:281-284`):
  - `AmazonEndure-Book.otf` (regular)
  - `AmazonEndure-SemiBold.otf` (bold)
  - `AmazonEndure-BookItalic.otf` (italic)
  - `AmazonEndure-SemiBoldItalic.otf` (bold-italic)
- `FontCatalog` (`engine.rs:270`) = struct con 4 `PathBuf`, una por rol.
- `repo_default()` (`engine.rs:291`) apunta a `../fonts` vía `CARGO_MANIFEST_DIR`.

### Cómo se la transfiere la app que usa el motor

La "transferencia" es por **rutas, no por datos**. La app integradora construye un
`FontCatalog` y lo inyecta en el `Typesetter`:

```rust
// la app da el directorio; el motor abre los .otf él mismo:
let cat = FontCatalog::amazon_endure(Path::new("/ruta/a/mis/fonts"));
let ts  = Typesetter::with_catalog(font_size, line_height, cat);
```

Tres formas de dar el catálogo:

| Forma | Quién decide la ruta |
|---|---|
| `Typesetter::new()` `engine.rs:329` | usa `repo_default()` → fija a `CARGO_MANIFEST_DIR/../fonts` |
| `Typesetter::with_catalog(cat)` `engine.rs:336` | la app pasa el catálogo que quiera |
| `FontCatalog::amazon_endure(dir)` `engine.rs:279` | la app da el directorio |

**Estado de la demo/app actual:** nadie personaliza. Todo usa `Typesetter::new()`
(`main.rs:426`) → ruta fija de compilación. No se pasan fuentes desde el frontend (JS),
ni por IPC, ni por config: la fuente está soldada a la build.

### Dos caminos de carga (cada backend abre los archivos)

| Backend | Dónde | Cómo |
|---|---|---|
| Medición/raster (cosmic-text) | `with_catalog()` `engine.rs:336` | crea `fontdb` propio, `load_font_file` de las 4, `FontSystem` exclusivo → **ignora fuentes del sistema** |
| PDF (krilla) | `load_faces(cat)` `pdf.rs:84` | `std::fs::read` bytes → `Font::new` |

El motor guarda el `FontCatalog` con el que se construyó y lo expone vía
`Typesetter::catalog()` (`engine.rs`); `render_document_pdf` lo pasa a `build_pdf`, que
así carga **las mismas faces** que se midieron. Antes el PDF llamaba
`FontCatalog::repo_default()` hardcodeado e ignoraba cualquier catálogo custom — ya
**corregido**: `build_pdf(w, h, pages, cat)` recibe el catálogo del `ts`.

Detalle: el motor no adivina rol por nombre — lee weight/style que `fontdb` parseó de
cada archivo (`engine.rs:347`). "bold" = SemiBold (Amazon Endure no tiene 700 real).

⚠️ Nota del código (`engine.rs:289`): `paged-rs/fonts/` es **copia para tests**; la
canónica que se empaqueta vive en `PlumAi/fonts/`. Sincronizar si cambia la fuente.

---

## 4. El frontend es SOLO una demo

`frontend/` = **harness de pruebas Tauri 2** (HTML + CSS + JS vanilla, sin framework).
Sirve para probar el motor a ojo, no es producto.

```
frontend/
├── index.html   interfaz (3 paneles: nav, controles, escenario)
├── main.js      TODA la lógica + el texto del libro embebido
└── assets/pdfjs viewer pdf.js para mostrar el PDF
```

Comunicación con el motor: **Tauri IPC** (`window.__TAURI__.core.invoke`).
3 comandos Rust (`main.rs:425`):

| Comando | Qué hace | Devuelve |
|---|---|---|
| `paginate_doc` | Layout barato, sin render | spans `{chapter_index, start_number, page_count}` |
| `render_chapter` | Renderiza 1 capítulo a PDF | PDF base64 |
| `render_document` | PNG de todo (legacy) | array de páginas PNG |

---

## 5. La demo de ~600 páginas: de dónde sale el texto

**El libro NO viene de ningún archivo.** Está hardcoded en `frontend/main.js:6-21`,
generado en memoria al cargar la UI.

```js
const LOREM = `Lorem ipsum dolor sit amet...`;          // ~100 palabras
const loremChapter = (paras) =>
  Array.from({length: paras}, () => LOREM).join("\n\n"); // repite LOREM N veces

const CHAPTERS = Array.from({length: 8}, (_, i) => ({
  title: `Capítulo ${i + 1} · Lorem ipsum`,
  text:  loremChapter(330),   // 330 párrafos ≈ 75 págs por capítulo
  lang:  "es",                // cap. 3 en inglés (prueba guion multiidioma)
}));
```

Cuenta: **8 capítulos × 330 párrafos × ~75 págs ≈ 600 páginas**. El cap. 3 va en inglés
a propósito para probar guionado de dos idiomas. Hay párrafos con palabras largas
("otorrinolaringólogo", "esternocleidomastoideo") para estresar el guion.

### Cómo se le mete el texto al libro — paso a paso

```
CHAPTERS (main.js) → state → buildReq() → invoke() → motor Rust → PDF
```

1. `CHAPTERS` se arma en memoria (`main.js:6-21`).
2. `state` global guarda config doc + insertos (`main.js:56-82`).
3. `buildReq()` ensambla el JSON `req` con `chapters`, `folio`, `opening`, `inserts`,
   flags (`main.js:228`).
4. `render()` decide modo (`main.js:250`): PDF → `renderPdf()`, PNG → `renderPng()` (legacy).
5. El motor pagina y devuelve PDF/PNG; pdf.js lo pinta.

### Por qué se siente instantáneo (commit `86ba773`)

`renderPdf()` (`main.js:307`) **no renderiza las 600 páginas de golpe**:

1. **Paginar barato:** `paginate_doc` da el offset de cada capítulo (sin dibujar).
2. **Caché por capítulo:** `chapterCache` con hash de (contenido + config).
3. **Viewport-first:** `IntersectionObserver` `rootMargin: 1500px` → solo cerca de la vista.
4. **Prefetch** de capítulos vecinos en segundo plano.
5. **Cancel token** (`pdfRenderToken`) descarta renders viejos al scrollear rápido.
6. **Sin parpadeo:** intercambia canvas solo cuando el nuevo está listo + ancla de scroll.

---

## 6. El modelo de imágenes (no confundir imagen con silueta)

Es la fuente #1 de confusión al integrar el motor. **Imagen y silueta son cosas
SEPARADAS:**

- **Imagen** = los píxeles que se dibujan. Se pasa por inserto y se muestra SIEMPRE que
  haya `src`, con o sin silueta.
- **Silueta** = un modo de exclusión OPCIONAL (el texto rodea el contorno de la imagen
  en vez de su caja rectangular). Lee el alfa de la imagen; **encima** de la misma imagen.

> Regla: la silueta NO es lo que hace aparecer la imagen. Si atas el `src` de la imagen
> a la silueta, sin silueta no hay imagen → cuadro vacío. (Era el bug del spike: el
> `src` vivía dentro de la config de silueta. Corregido: `src` es campo propio del
> inserto, `main.rs`.)

### Contrato de la imagen — `ImageData` (`render.rs:23`)

`rgba` DEBE ser **RGBA premultiplicado, 4 canales, `len == w*h*4`**:

| Campo | Qué es | Cuidado |
|---|---|---|
| `rgba: &[u8]` | píxeles premultiplicados | referencia: el buffer debe vivir durante el render |
| `w`, `h` | **píxeles REALES del bitmap** | NO el tamaño en página (eso es `ImageSpec.w/h`, en puntos) |

- El motor **no infiere alfa**: PNG sin canal alfa → expandir a RGBA con alfa=255 antes.
- Convención de alfa por backend (el motor la maneja solo): PNG usa premultiplicado
  (`engine.rs:1385`); PDF lo des-premultiplica para krilla (`render.rs:745`).
- Forma robusta de cumplir el contrato: decodificar con
  `tiny_skia::Pixmap::decode_png` y usar `pm.data().to_vec()` (ya viene premultiplicado),
  con `w/h = pm.width()/pm.height()`. Otros decoders (crate `image`) entregan **straight**
  → hay que premultiplicar.

### Cómo se arma un inserto — `InsertInput` (`render.rs:85`)

```rust
InsertInput {
    page,                       // física 1-based (cuenta blanks de chapter_start_recto)
    spec: ImageSpec { mode, position, w, h, /* pad, frame, gutter, object_fit, ... */ },
    caption: String::new(),
    columns: false,
    image: Some(ImageData { rgba: &buf, w, h }),  // None = caja placeholder (azul)
    sil: None,                  // Some(SilParams) → exclusión por contorno (lee alfa de image)
}
```

Combinaciones (`render.rs`):

| `image` | `sil` | Resultado |
|---|---|---|
| `Some` | `None` | imagen + exclusión RECTANGULAR (la caja del `spec`) |
| `Some` | `Some` | imagen + exclusión por CONTORNO (el texto abraza la silueta) |
| `None`  | `None` | caja placeholder azul `[70,130,180]` (fallback de diseño) |
| `None`  | `Some` | la silueta se ignora (no hay alfa que leer) |

Síntoma típico de contrato roto: **cuadro blanco** con el hueco reservado = `image:Some`
pero el buffer es inválido (krilla lo descarta). Casi siempre `w/h` son el tamaño en
página en vez de los píxeles reales → `w*h*4 ≠ rgba.len()`.

---

## 7. Estructuras clave (referencia rápida)

| Struct | Dónde | Rol |
|---|---|---|
| `Typesetter` | `engine.rs:313` | Recursos reusables: fuentes, caché de medidas |
| `flow_document()` | `engine.rs:576` | **API core** de paginación |
| `PageLayout` | `engine.rs:63` | Una página: placements + metadata |
| `Placement` | `engine.rs:29` | Una palabra colocada (x, y, texto, estilo, guion) |
| `FlowConfig` | `engine.rs:95` | justify, hyphenate, viudas, máx guiones seguidos |
| `PageConfig` | `layout.rs:48` | Tamaño, márgenes (lomo/corte), font_size, line_height |
| `Segment` | `layout.rs:490` | Tramo horizontal libre en un renglón |
| `FontCatalog` | `engine.rs:270` | Rutas de las 4 faces |
| `Silhouette` | `silhouette.rs:40` | Contorno de imagen para wrap suave |

Extras: **versalitas falsas** (mayúsculas a 0.78), **capitular** (drop/hanging),
**columnas** (rellena izq y luego der; off si hay silueta), **paridad recto/verso**
con márgenes espejados (`folio.rs:109`).

> La lista exhaustiva de structs, enums y funciones públicas (con `archivo:línea`) está
> en [`docs/API.md`](docs/API.md) §1; el esquema JSON que arma el frontend, en §2.

---

## Resumen

- **Motor** = librería Rust pura: greedy line-breaking + huecos dinámicos + guion +
  viudas/huérfanas → PNG/PDF. Núcleo en `engine.rs:576`.
- **Fuentes** = 4 `.otf` Amazon Endure fijos en `paged-rs/fonts/`, cargados desde disco
  por cada backend; no se eligen en UI.
- **Frontend** = demo Tauri descartable. Texto del libro embebido en `main.js`.
- **Demo 600 págs** = 8 caps × 330 párrafos de Lorem repetido, generado en JS.
- **Texto entra** así: `CHAPTERS → buildReq() → invoke() → motor`.
- **Va rápido** por render incremental por capítulo + caché + viewport-first.
