# Demo paged-rs — visor PDF por capítulo

> Cómo el harness de prueba renderiza un libro de ~600 hojas y **se siente
> instantáneo**. No es una app de producto: es una pieza de decisiones de diseño.
> Cada truco está marcado con su código (`A2`, `B2`, `B3`, `B5`, `D1`, `D2`) tal como
> aparece en los comentarios de `main.js:255-258`.
>
> Para integrar el motor en TU app (qué comandos llamar, qué JSON mandar): la referencia
> de API está en [`../docs/API.md`](../docs/API.md). Esta demo es solo un consumidor más.

---

## 1. El problema

Un libro de 600 hojas no se puede renderizar de golpe:

- **600 PNG en el DOM** = cientos de MB de bitmaps + GC + scroll a tirones.
- **1 PDF monolítico** = el motor recompone TODO en cada cambio (editar 1 párrafo →
  re-pagina 600 hojas). Lento e innecesario.

La demo resuelve ambos: **render incremental por capítulo + visor pdf.js + caché +
viewport-first.** El resultado es que abrir, scrollear y editar se sienten inmediatos.

---

## 2. Arquitectura: 3 comandos, no 1

El frontend NO pide "renderízame el libro". Separa el trabajo en tres llamadas Tauri de
costo muy distinto (`main.rs:384-423`):

| Comando | Costo | Qué devuelve | Para qué |
|---|---|---|---|
| `paginate_doc` | **barato** (solo layout, sin rasterizar) | `[{chapter_index, start_number, page_count}]` | saber cuántas hojas y dónde empieza cada cap |
| `render_chapter` | medio (1 capítulo → 1 PDF) | PDF base64 de UN capítulo | dibujar lo que se ve |
| `render_document` / `render_pdf` | caro (todo) | libro completo | legacy / export |

**Decisión clave:** el camino caliente nunca toca el libro entero. `paginate_doc` da el
esqueleto; `render_chapter` rellena bajo demanda. Editar un capítulo solo re-corre **ese**
`render_chapter` (`main.rs:400-402`).

```
buildReq() ─► paginate_doc ─► spans (offsets por cap)
                                 │
                                 ▼
                   placeholders vacíos + IntersectionObserver
                                 │  (scroll)
                                 ▼
              render_chapter(ci) ─► PDF cap ─► pdf.js ─► canvas
```

---

## 3. Las 6 decisiones que lo hacen rápido

### A2 · Caché por capítulo con hash de invalidación
`chapterCache: Map<ci, {hash, doc, loading}>` (`main.js:275`).
El hash (`hashFor`, `main.js:290`) cubre **contenido del cap + config global + insertos
locales**. Si nada cambió → reusa el `doc` de pdf.js sin tocar el backend
(`main.js:376`). Cambia la config global (`cfgSig`, `main.js:281`) → invalida todos.
Cambia un solo cap → invalida solo ese.

### B2 · Viewport-first (lo visible primero)
`IntersectionObserver` con `rootMargin: "1500px 0px"` (`main.js:327`). Solo se renderiza
lo que está en pantalla **o a ≤1500px de entrar**. Las otras ~580 hojas son `div`
vacíos con tamaño fijo (`main.js:336-345`) — el scroll ya es correcto antes de dibujar
nada.

### B3 · Prefetch de vecinos
Tras pintar lo visible, precarga en silencio los capítulos `ci+1` y `ci-1`
(`prefetchNeighbors`, `main.js:424`) — trae el PDF pero **no dibuja**. Cuando el usuario
sigue scrolleando, el doc ya está listo.

### B5 · Cancelar renders viejos (token)
`pdfRenderToken` se incrementa en cada render (`main.js:308`). Toda operación async
chequea `if (token !== pdfRenderToken) return` antes de pintar (`main.js:315,403,406,414`).
Scrollear o re-configurar rápido **descarta el trabajo obsoleto** en vez de encolarlo.

### D1 · Sin parpadeo (doble buffer)
El canvas viejo se mantiene visible hasta que el nuevo está **completamente
renderizado**; recién ahí `div.replaceChildren(canvas)` (`main.js:415`). Nunca hay un
flash en blanco entre frames.

### D2 · Ancla de scroll
Antes de reconstruir, guarda la hoja superior visible (`currentTopPage`, `main.js:299`);
tras reconstruir, hace `scrollIntoView` a esa hoja (`main.js:312,356`). Re-render =
te quedas donde estabas, no saltas al inicio.

### Extra · Dedupe de cargas en vuelo
Si dos eventos piden el mismo capítulo a la vez, el segundo reusa la `Promise` en curso
(`cached.loading`, `main.js:377`) — un capítulo se renderiza una sola vez aunque lo
pidan varias veces.

---

## 4. Por qué pdf.js y no PNG

| | PNG (camino legacy) | PDF por capítulo (camino activo) |
|---|---|---|
| Peso en DOM | N bitmaps grandes | 1 canvas por hoja visible |
| Texto | rasterizado fijo | vectorial, nítido a cualquier zoom/DPR |
| Re-render parcial | no | sí, por capítulo |
| Escala a 600 hojas | mal | bien |

El render respeta el **device pixel ratio** (`dpr`, `main.js:407-409`): nítido en
pantallas retina sin malgastar píxeles en pantallas normales.

---

## 5. De dónde sale el contenido

El libro está **embebido en `main.js:6-21`** (no hay archivo externo): 8 capítulos de
Lorem ipsum repetido (330 párrafos c/u ≈ 75 hojas → ~600 hojas). El cap. 3 va en inglés
a propósito para ejercitar el guionado bilingüe. Detalle: ver `MANUAL.md` §5.

---

## 6. Por qué funciona tan bien — resumen

1. **Trabajo proporcional a lo visible**, no al tamaño del libro (B2).
2. **El esqueleto es barato** y se calcula una vez (`paginate_doc`).
3. **Nada se re-hace si no cambió** (A2 + hash granular).
4. **El trabajo obsoleto se tira, no se encola** (B5).
5. **La UI nunca parpadea ni salta** (D1 + D2).
6. **El siguiente paso ya está listo antes de pedirlo** (B3).

El costo de scrollear 600 hojas es el costo de renderizar las ~3 que ves. Eso es todo el
truco.

---

## 7. Mapa de código

| Concepto | Archivo:línea |
|---|---|
| Dispatch render PDF/PNG | `main.js:250` |
| `renderPdf` (orquesta todo) | `main.js:307` |
| Caché + dedupe de capítulo | `main.js:371` (`ensureChapter`) |
| IntersectionObserver handler | `main.js:388` (`onPageIntersect`) |
| Dibujar 1 hoja con pdf.js | `main.js:396` (`drawPage`) |
| Prefetch vecinos | `main.js:425` |
| Comando `paginate_doc` | `main.rs:384` |
| Comando `render_chapter` | `main.rs:403` |
| Motor de paginación | `src-tauri/src/engine.rs:576` (`flow_document`) |
| **Referencia de API (comandos + JSON)** | [`../docs/API.md`](../docs/API.md) |
