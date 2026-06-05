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
