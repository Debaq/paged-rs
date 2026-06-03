# Modelo de niveles de configuración (paged-rs)

Tres niveles. Regla general: **el nivel más específico hereda del más general y puede
sobreescribir**. Pensado para mapear al `CanvasDocument` de PlumAI.

```
DOCUMENTO  (defaults globales)
   └── PÁGINA      (overrides dispersos por hoja física)
   └── INSERTOS    (objetos por hoja; heredan los "insert-defaults" del documento)
```

---

## 1. DOCUMENTO — define el default de todo

| Grupo | Campos |
|---|---|
| **Hoja** | width, height, margin, font_size, line_height |
| **Tipografía** | justify, hyphenate, idioma default, viudas/huérfanas (min líneas), guionado: left_min/right_min, máx. líneas seguidas con guion |
| **Folios** | bandas header/footer (alto), campos por posición (izq/centro/der + espejo), number_start, ocultar header en apertura, recto |
| **Apertura de capítulo** | sink, gap, mostrar folio, rótulo (pila de elementos), estilo de capital |
| **Capítulos** | contenido: lista de { título, texto, idioma } |
| **Insert-defaults** | valores con los que NACE un inserto nuevo (ver nivel 3): swap x/y, estilo de marco, lado de caption, **modo de flujo del hueco (interrumpido/columnas)**, umbral/modo/epsilon/lado de silueta |

El documento es el único que **define** estos valores; los demás niveles solo overridean.

---

## 2. PÁGINA — overrides por hoja física (dispersos)

Mapa disperso `page_overrides[]` indexado por número de hoja. Solo lo que difiera.
**Lista mínima sensata** (no todo):

| Override | Estado | Para qué |
|---|---|---|
| `no_folio` | ✅ hecho | Hoja sin folios (header+footer). |
| `hide_header` / `hide_footer` | propuesto | Ocultar solo uno de los dos. |
| `background` | propuesto | Color/relleno de fondo de la hoja (visual). |
| `sink` override | propuesto | Si la hoja es apertura, otro hundimiento del rótulo. |
| **geometría**: `width` / `height` / `margin` | **PREVISTO, no implementado** | Hojas con tamaño/márgenes distintos: aperturas, láminas, front-matter. |

**Geometría por página (PREVISTO):** el tipo `Page` del `CanvasDocument` de PlumAI ya lleva
override opcional de width/height/margins, y existen documentos reales con páginas de
geometría distinta. Por tanto el motor DEBE contemplarlo en el modelo aunque aún no se
implemente: hay documentos que, sin esto, no podría maquetar fiel. **Nota:** toca la
geometría del cuerpo (cambia el área imprimible y, por ende, body_top/body_bottom y el
flujo de esa hoja); por eso se difiere la implementación, no el diseño.

Fuera del modelo: tipografía por página (es de documento).

---

## 3. INSERTO — objeto colocado en una hoja

`{ page, spec, caption, silueta }`. **Varios por página**, cada uno independiente.

**PROPIO de cada inserto (siempre se elige al colocarlo):**
- `page` — hoja destino.
- *placement*: `mode` (caja/bloque/página/sangre/página-sangre), `position` (1-9), `w`/`h`, `pad_x`/`pad_y`.
- `caption` (texto) y, si silueta, su `src` (PNG).

**HEREDA del documento (insert-defaults), con override por inserto:**
- `swap` x/y (gutter de exclusión).
- estilo de **marco** (filete + offset + grosores + color).
- **caption_side** (no/arriba/abajo).
- **modo de flujo del hueco**: interrumpido (un renglón cruza) vs columnas (toda la
  izquierda y luego la derecha). Default de documento, override por inserto — como swap/marco.
- parámetros de **silueta**: umbral, modo A/B, epsilon, infiltrar, lado bloqueado.

Es decir: un inserto **nace con defaults razonables heredados** (swap, marco, etc.) y solo
hay que darle `page` + `mode/position/size`. Lo demás se ajusta solo si se quiere.

> El motor ya consume esto: `inserts[]` por página, huecos combinados por banda
> (`line_segments` resta N huecos). Falta solo exponerlo en la UI.

---

## 4. Encaje con PlumAI `CanvasDocument`

| paged-rs | CanvasDocument | Nota |
|---|---|---|
| **DOCUMENTO** (hoja, tipografía, folios, apertura, insert-defaults) | `settings` globales | Defaults del documento. |
| **PÁGINA** (`page_overrides[]`) | `Page` con overrides | Disperso, por hoja. |
| **INSERTO** (`inserts[]`, cada uno `{page, spec, …}`) | `blocks` por página | Cada inserto = un block anclado a una página con sus props. |
| **Capítulos / cuerpo** | bloque/flujo de texto del documento | El running text. |

Diseñado para que un `CanvasDocument` se traduzca 1:1: settings→documento,
Page.overrides→page_overrides, blocks→inserts. La herencia (insert-defaults) evita que
cada block tenga que repetir swap/marco/silueta: nace con los del documento.

---

## Resumen de la regla de herencia

```
valor_efectivo(inserto, campo) =
    override_del_inserto  SI existe
    SINO  insert_default_del_documento

valor_efectivo(página, campo) =
    override_de_página  SI existe
    SINO  default_del_documento
```
