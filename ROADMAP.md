# Roadmap · paged-rs

Pendientes editoriales del motor. **No urgentes.** Lo ya hecho está en el motor
(`src-tauri/src/`) con ejemplos de verificación en `src-tauri/examples/`.

## Hecho

- **Páginas especiales** (front/back matter): portada, legal, dedicatoria, índice,
  colofón, blancas — `special.rs`. Posición libre (`before_chapter`), imagen full-page,
  numeración dual (romano front matter / árabe cuerpo).
- **Folio lateral** (margen exterior, espejado) — `folio::SideBandConfig`.
- **Inserto repetido** (motivo en cada hoja de un ámbito) — `running.rs`.
- **Tipografía de párrafo**: sangría de 1ª línea, espaciado configurable, comillas
  tipográficas — `RenderOpts` + `engine::smartify`.
- **Folio fino**: mayúsculas en header, texto fijo por verso/recto, numeración en
  palabras (`spanish-words`) — `folio.rs` + `opening::spanish_words`.
- **Separadores de escena** (modo texto): detecta `***`/`---`/`* * *` y los reemplaza
  por un ornamento centrado o espacio — `engine::SceneBreakConfig`.

## Pendiente

### A2 — Separadores de escena: modos imagen y filete
Hoy solo modo texto (`Glyph`/`Space`). Falta:
- `line` (filete horizontal centrado),
- `image` / `images-sequential` / `images-random` (viñeta a una altura dada).
Necesitan capa de render (dibujar rect/imagen en medio del flujo), no solo el engine.

### H — Índice (ToC) auto-generado
`paginate()` ya devuelve `ChapterSpan` (nº de página de cada capítulo). Falta armar las
líneas del índice: título + líderes de puntos + folio, como página especial.

### I — paperType crema
Fondo de página tintado (hoy el canvas es siempre blanco). Cambio chico: color en
`Canvas::new` (PNG) + `RectFill` de fondo (PDF).

### J — Marcas de imprenta (print pro)
Bleed de página (área de sangrado), crop marks, registration marks, color bars, slug.
Para impresión profesional (KDP). Medio-grande; vive en la capa de render/PDF.

### P — Rendimiento de paginación
Análisis verificado sobre `src-tauri/src/`. Ordenado por costo/beneficio. Ninguno cambia
la salida, solo la velocidad. Medir con bench antes/después para confirmar reparto real.

**P1 — Lookahead recompone página entera** ✅ HECHO (`engine.rs`).
`decide_keep()` componía `fill_page()` completo de la hoja siguiente solo para contar
líneas de apertura → ~2× composición. Ahora `decide_keep` devuelve esa composición y el
bucle de `flow_document` la reusa como hoja real si el cursor coincide (sin desplazamiento
por viuda/huérfana). `pending_lookahead` cacheado por `(cursor, racha de guiones)`.

**P2 — `measure()` aloca String en cada llamada** ✅ HECHO (`engine.rs`).
`measure_cache` pasó a `HashMap<usize, HashMap<String, f32>>` (anidado por rol de face);
el acierto mira con `&str` sin alocar. Solo aloca String en el miss (que ya re-shapea).

Medido (8 caps lorem, 528 págs, `widows+hyphenate`): paginación 189 ms → 71 ms (**2.65×**),
salida píxel-idéntica.

**P3 — Bucle de guionado no corta temprano** (`engine.rs:1142-1149`).
Offsets ascendentes: si uno no cabe, ninguno mayor cabe, pero igual mide los N. Arreglo:
`break` al primer offset que no cabe. Reduce mediciones ~mitad.

**P4 — `format!` aloca fragmento por guionado** (`engine.rs:1152`).
`format!("{}-", ...)` crea String + `measure()` lo re-aloca para la key. Por cada palabra
guionada.

**P5 — Sin cache de guionado** (`hyphen.rs:34`).
`break_offsets()` llama `hypher` cada vez, sin cache por palabra. Misma palabra se
re-silabea en lookahead (P1) y overflow. Arreglo: `HashMap<String, offsets>`.

**P6 — Búsquedas lineales por banda** (solo importa con siluetas densas).
- `silhouette.rs:253` `poly_at()` scan lineal por banda (polígono ya ordenado → binary search).
- `layout.rs:535` sort de huecos por cada banda (huecos no cambian → presortear 1 vez).
- `silhouette.rs:189` aloca `cols` Vec por banda con `infiltrate`.

**P7 — `measure_styled()` sin cache** (`engine.rs:596`, bajo impacto).
Re-shape on-the-fly para versalitas; solo 1ª línea de capítulo.

### Multilenguaje (a resolver)
El motor tiene piezas atadas al español:
- `opening::spanish_words` (números en palabras) es solo español → generalizar por idioma
  (inglés "One/Two", etc.).
- Comillas tipográficas (`engine::smartify`) asumen estilo `“ ”` — el francés usa `« »`,
  el alemán `„ “`. Falta selección de estilo por idioma.
- Guionado: hoy `Chapter.lang` cubre "es"/"en"; revisar cobertura de más idiomas.
- Etiquetas fijas ("Capítulo", labels) las pasa el frontend; confirmar que nada quede
  hardcodeado en el motor.
Definir un `lang` a nivel documento que enrute números-en-palabras, comillas y guionado.
