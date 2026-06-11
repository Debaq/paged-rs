const { invoke } = window.__TAURI__.core;

const PAGE = { width: 760, height: 940, margin: 56, font_size: 18, line_height: 26 };

// --- contenido del documento (capítulos) ---
const P = [
  `La paginación tipográfica obliga a resolver una cuestión geométrica antes que estética: dado un rectángulo imprimible y un hueco de exclusión, conviene preguntarse qué anchura disponible queda en cada renglón antes de pensar en la fuente o el interlineado.`,
  `El otorrinolaringólogo, el electroencefalografista y hasta el anticonstitucionalmente célebre paralelepípedo caben en estas líneas solo si la medición de avances respeta los acentos —á, é, í, ó, ú— y la diéresis de pingüino, porque una sola palabra mal medida desplaza todo el flujo posterior.`,
  `Constantinopla, esternocleidomastoideo y desoxirribonucleico son palabras larguísimas que fuerzan saltos de línea incómodos y revelan si el motor reparte el espacio sobrante de forma uniforme entre las palabras del segmento.`,
];
const chapterText = (n) => Array.from({ length: n }, () => P.join("\n\n")).join("\n\n");
const EN = `Typographic justification without hyphenation produces unsightly rivers of whitespace, especially in narrow measures where extraordinarily long words such as incomprehensibilities cannot be accommodated. The hyphenation patterns redistribute the remaining space and improve the evenness of the paragraph.`;
// --- LOREM IPSUM a escala (~600 páginas) para probar el motor con un libro grande ---
const LOREM = `Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat. Duis aute irure dolor in reprehenderit in voluptate velit esse cillum dolore eu fugiat nulla pariatur. Excepteur sint occaecat cupidatat non proident, sunt in culpa qui officia deserunt mollit anim id est laborum.`;
// ~330 párrafos/capítulo ≈ ~75 págs; 8 capítulos ≈ ~600 páginas.
const loremChapter = (paras) => Array.from({ length: paras }, () => LOREM).join("\n\n");
const CHAPTERS = Array.from({ length: 8 }, (_, i) => ({
  title: `Capítulo ${i + 1} · Lorem ipsum`,
  text: loremChapter(330),
  lang: "es",
}));

const SIL_ASPECT = {
  "9d46313a-9bca-4ce8-8719-3ce550918f78.png": 1.0, "e785d71c-6a99-4dad-8819-03be096f8ab7.png": 1.0,
  "cfbbfce4-d28c-4823-8fcc-1e6b5a42383d.png": 1.0, "12bdde40-cd1b-44c5-9f40-78704f81ac13.png": 1.0,
  "872c0175-4a51-40eb-a964-da276f37d9a3.png": 1.5,
};
const SIL_LABELS = {
  "9d46313a-9bca-4ce8-8719-3ce550918f78.png": "anciano", "e785d71c-6a99-4dad-8819-03be096f8ab7.png": "demonio",
  "cfbbfce4-d28c-4823-8fcc-1e6b5a42383d.png": "mujer", "12bdde40-cd1b-44c5-9f40-78704f81ac13.png": "soldado",
  "872c0175-4a51-40eb-a964-da276f37d9a3.png": "foto",
};
const ELEM_KINDS = [["none", "—"], ["roman", "romano"], ["arabic", "arábigo"], ["labeled", "etiqueta+nº"], ["name", "nombre"], ["rule", "filete"]];
const ELEM_STYLES = [["normal", "normal"], ["small_caps", "versalita"], ["italic", "cursiva"]];
const ELEM_ALIGNS = [["left", "izq"], ["center", "centro"], ["right", "der"]];

// --- INSERT-DEFAULTS del documento: con esto NACE un inserto nuevo (herencia) ---
const INSERT_DEFAULTS = {
  swap_x: 16, swap_y: 16, swap_lock: true,
  frame: { style: "none", offset: 8, thin: 1.5, thick: 4, sep: 3, thick_outside: true, bracket_len: 42, color: "#23232a" },
  caption_side: "none", caption_text: "Figura — pie de imagen.",
  split_columns: false,
  stack_dir: "vertical", stack_gap: 16,
  silhouette: { enabled: false, src: "e785d71c-6a99-4dad-8819-03be096f8ab7.png", threshold: 128, mode: "a", epsilon: 2, infiltrate: false, block: "auto" },
};
function newInsert(page, mode, pos, w, h) {
  return {
    page, mode, position: pos, img_w: w, img_h: h, pad_x: 0, pad_y: 0,
    swap_x: INSERT_DEFAULTS.swap_x, swap_y: INSERT_DEFAULTS.swap_y, swap_lock: INSERT_DEFAULTS.swap_lock,
    frame: { ...INSERT_DEFAULTS.frame },
    caption_side: INSERT_DEFAULTS.caption_side, caption_text: INSERT_DEFAULTS.caption_text,
    split_columns: INSERT_DEFAULTS.split_columns,
    stack_dir: INSERT_DEFAULTS.stack_dir, stack_gap: INSERT_DEFAULTS.stack_gap,
    silhouette: { ...INSERT_DEFAULTS.silhouette },
  };
}

const state = {
  // render: PDF vectorial (krilla backend + pdf.js viewer) o PNG raster.
  pdfMode: true,
  // calidad de imágenes del PDF: "preview" (livianas) o "final" (resolución completa).
  quality: "preview",
  // documento
  justify: true, hyphenate: true, widows: true, debug: true,
  folio: {
    enabled: true, header_h: 38, footer_h: 34, number_start: 1,
    book_title: "Tipografía del Hueco", author: "N. Maquetador", fixed_text: "",
    chapter_start_recto: false, hide_header_on_chapter_start: true, hide_footer_on_chapter_start: false,
    header: { left: "book_title", center: "chapter_title", right: "none", mirror: false },
    footer: { left: "none", center: "none", right: "page_number", mirror: true },
  },
  opening: {
    enabled: false, sink: 10, label_gap: 22, show_folio: true, label: "Capítulo",
    capital: { enabled: false, lines: 3, align: "drop", gutter: 10, font_size: 64, small_caps: "word" },
    elements: [
      { kind: "roman", font_size: 48, style: "normal", align: "center" },
      { kind: "rule", font_size: 14, style: "normal", align: "center" },
      { kind: "name", font_size: 19, style: "small_caps", align: "center" },
    ],
  },
  // insertos
  inserts: [newInsert(2, "box", 5, 240, 180)],
  sel: 0,
};
const cur = () => state.inserts[state.sel];

const info = document.getElementById("info");
const stage = document.getElementById("stage");
const $ = (id) => document.getElementById(id);

function hexToRgb(hex) {
  const m = /^#?([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(hex);
  return m ? [parseInt(m[1], 16), parseInt(m[2], 16), parseInt(m[3], 16)] : [35, 35, 42];
}

// ---- selects de folio (documento) ----
function buildFieldSelects(containerId, band, prefix) {
  const cont = $(containerId);
  ["left", "center", "right"].forEach((slot) => {
    const sel = document.createElement("select");
    sel.className = "sm";
    sel.id = `${prefix}_${slot}`;
    [["none", "—"], ["page_number", "nº página"], ["book_title", "libro"], ["author", "autor"], ["chapter_title", "capítulo"], ["fixed_text", "fijo"]].forEach(([v, label]) => {
      const o = document.createElement("option");
      o.value = v; o.textContent = label;
      if (v === band[slot]) o.selected = true;
      sel.appendChild(o);
    });
    sel.addEventListener("change", (e) => { band[slot] = e.target.value; scheduleRender(); });
    cont.appendChild(sel);
  });
}
buildFieldSelects("hdr_fields", state.folio.header, "hdr");
buildFieldSelects("ftr_fields", state.folio.footer, "ftr");

function mkSelect(opts, val, onch) {
  const s = document.createElement("select");
  s.style.flex = "1"; s.style.minWidth = "0";
  opts.forEach(([v, l]) => { const o = document.createElement("option"); o.value = v; o.textContent = l; if (v === val) o.selected = true; s.appendChild(o); });
  s.addEventListener("change", (e) => { onch(e.target.value); scheduleRender(); });
  return s;
}
function buildRotuloRows() {
  const cont = $("rotulo_rows");
  state.opening.elements.forEach((el) => {
    const row = document.createElement("div");
    row.className = "row"; row.style.marginBottom = "5px";
    row.appendChild(mkSelect(ELEM_KINDS, el.kind, (v) => (el.kind = v)));
    const fs = document.createElement("input");
    fs.type = "number"; fs.value = el.font_size; fs.min = "6"; fs.step = "2"; fs.style.width = "48px";
    fs.addEventListener("input", (e) => { el.font_size = parseFloat(e.target.value) || el.font_size; scheduleRender(); });
    row.appendChild(fs);
    row.appendChild(mkSelect(ELEM_STYLES, el.style, (v) => (el.style = v)));
    row.appendChild(mkSelect(ELEM_ALIGNS, el.align, (v) => (el.align = v)));
    cont.appendChild(row);
  });
}
buildRotuloRows();

// ---- lista de insertos ----
function buildInsertList() {
  const box = $("ins_list");
  box.innerHTML = "";
  state.inserts.forEach((ins, i) => {
    const b = document.createElement("button");
    b.style.flex = "0 0 100%"; b.style.textAlign = "left";
    b.className = i === state.sel ? "active" : "";
    const kind = ins.silhouette.enabled ? `silueta(${SIL_LABELS[ins.silhouette.src] || "?"})` : ins.mode;
    b.textContent = `#${i + 1} · pág ${ins.page} · ${kind}·pos${ins.position}`;
    b.addEventListener("click", () => { state.sel = i; syncControls(); markActive(); });
    box.appendChild(b);
  });
}

// Vuelca el inserto seleccionado a los controles del panel.
function syncControls() {
  const c = cur();
  $("ins_page").value = c.page;
  $("img_w").value = c.img_w; $("img_h").value = c.img_h; $("pad_x").value = c.pad_x; $("pad_y").value = c.pad_y;
  $("swap_x").value = c.swap_x; $("swap_y").value = c.swap_y;
  $("frame_style").value = c.frame.style;
  $("f_offset").value = c.frame.offset; $("f_thin").value = c.frame.thin; $("f_thick").value = c.frame.thick;
  $("f_sep").value = c.frame.sep; $("f_bracket").value = c.frame.bracket_len; $("f_color").value = c.frame.color;
  $("caption_text").value = c.caption_text;
  $("sil_src").value = c.silhouette.src; $("sil_threshold").value = c.silhouette.threshold;
  $("sil_eps").value = c.silhouette.epsilon; $("sil_block").value = c.silhouette.block;
  $("stack_gap").value = c.stack_gap;
  buildInsertList();
}

const TOGGLES = [
  ["hdr_mirror", () => state.folio.header.mirror, (v) => (state.folio.header.mirror = v)],
  ["ftr_mirror", () => state.folio.footer.mirror, (v) => (state.folio.footer.mirror = v)],
  ["recto", () => state.folio.chapter_start_recto, (v) => (state.folio.chapter_start_recto = v)],
  ["hide_h", () => state.folio.hide_header_on_chapter_start, (v) => (state.folio.hide_header_on_chapter_start = v)],
  ["hide_f", () => state.folio.hide_footer_on_chapter_start, (v) => (state.folio.hide_footer_on_chapter_start = v)],
  ["f_thick_outside", () => cur().frame.thick_outside, (v) => (cur().frame.thick_outside = v)],
  ["op_folio", () => state.opening.show_folio, (v) => (state.opening.show_folio = v)],
];

function markActive() {
  const sel = [
    ["button[data-mode]", () => cur().mode, (b) => b.dataset.mode],
    ["#grid button", () => cur().position, (b) => parseInt(b.dataset.pos, 10)],
    ["button[data-just]", () => state.justify, (b) => b.dataset.just === "true"],
    ["button[data-hyph]", () => state.hyphenate, (b) => b.dataset.hyph === "true"],
    ["button[data-wid]", () => state.widows, (b) => b.dataset.wid === "true"],
    ["button[data-split]", () => cur().split_columns, (b) => b.dataset.split === "true"],
    ["button[data-debug]", () => state.debug, (b) => b.dataset.debug === "true"],
    ["button[data-cap]", () => cur().caption_side, (b) => b.dataset.cap],
    ["button[data-folio]", () => state.folio.enabled, (b) => b.dataset.folio === "true"],
    ["button[data-open]", () => state.opening.enabled, (b) => b.dataset.open === "true"],
    ["button[data-cap-on]", () => state.opening.capital.enabled, (b) => b.dataset.capOn === "true"],
    ["button[data-capalign]", () => state.opening.capital.align, (b) => b.dataset.capalign],
    ["button[data-sil]", () => cur().silhouette.enabled, (b) => b.dataset.sil === "true"],
    ["button[data-infil]", () => cur().silhouette.infiltrate, (b) => b.dataset.infil === "true"],
    ["button[data-silmode]", () => cur().silhouette.mode, (b) => b.dataset.silmode],
    ["button[data-stackdir]", () => cur().stack_dir, (b) => b.dataset.stackdir],
  ];
  for (const [q, get, val] of sel) {
    const g = get();
    document.querySelectorAll(q).forEach((b) => b.classList.toggle("active", val(b) === g));
  }
  for (const [id, get] of TOGGLES) $(id).classList.toggle("active", get());
  const lock = $("swap_lock");
  lock.textContent = cur().swap_lock ? "🔒" : "🔓";
  lock.classList.toggle("active", cur().swap_lock);
}

let timer = null;
function scheduleRender() { clearTimeout(timer); timer = setTimeout(render, 60); }

// inserto -> spec del contrato
function specOf(c) {
  return {
    mode: c.mode, position: c.position, w: c.img_w, h: c.img_h, pad_x: c.pad_x, pad_y: c.pad_y,
    gutter: { left: c.swap_x, right: c.swap_x, top: c.swap_y, bottom: c.swap_y },
    frame: { style: c.frame.style, offset: c.frame.offset, thin: c.frame.thin, thick: c.frame.thick, sep: c.frame.sep, thick_outside: c.frame.thick_outside, bracket_len: c.frame.bracket_len, color: hexToRgb(c.frame.color) },
    caption_side: c.caption_side,
    stack_dir: c.stack_dir, stack_gap: c.stack_gap,
  };
}
function insertReq(c) {
  return {
    page: c.page, spec: specOf(c), caption: c.caption_text, split_columns: c.split_columns,
    silhouette: c.silhouette.enabled, image_src: c.silhouette.src, alpha_threshold: c.silhouette.threshold,
    silhouette_infiltrate: c.silhouette.infiltrate, silhouette_block: c.silhouette.block,
    silhouette_mode: c.silhouette.mode, silhouette_epsilon: c.silhouette.epsilon,
  };
}

// Arma el `req` (compartido por el camino PNG y el PDF).
function buildReq() {
  const first = insertReq(state.inserts[0]); // campos legacy (compat de contrato)
  return {
    page: PAGE,
    spec: first.spec, image_page: first.page, caption: first.caption, split_columns: first.split_columns,
    silhouette: first.silhouette, image_src: first.image_src, alpha_threshold: first.alpha_threshold,
    silhouette_infiltrate: first.silhouette_infiltrate, silhouette_block: first.silhouette_block,
    silhouette_mode: first.silhouette_mode, silhouette_epsilon: first.silhouette_epsilon,
    justify: state.justify, hyphenate: state.hyphenate, widows: state.widows, debug: state.debug,
    chapters: CHAPTERS, folio: state.folio,
    opening: {
      enabled: state.opening.enabled, sink: state.opening.sink, label_gap: state.opening.label_gap, show_folio: state.opening.show_folio,
      capital: { ...state.opening.capital },
      elements: state.opening.elements.map((e) => ({ kind: e.kind, text: e.kind === "labeled" ? state.opening.label : "", font_size: e.font_size, style: e.style, align: e.align, space_before: 2, space_after: 8 })),
    },
    inserts: state.inserts.map(insertReq),
    page_overrides: [],
    quality: state.quality,
  };
}

// Dispatcher: PDF (vivo, vectorial, por capítulo) o PNG (raster, fidelidad pixel).
async function render() {
  if (state.pdfMode) return renderPdf();
  return renderPng();
}

// ====================== Camino PDF: render por capítulo ======================
// A2 caché por cap (hash contenido+config) · B2 viewport-first · B3 prefetch vecinos ·
// B5 cancelar renders viejos · D1 sin parpadeo (canvas viejo hasta nuevo listo) ·
// D2 ancla de scroll. El motor (krilla) emite UN PDF por capítulo; pdf.js lo pinta.
let pdfjsLib = null;
async function ensurePdfjs() {
  if (pdfjsLib) return pdfjsLib;
  pdfjsLib = await import("./assets/pdfjs/pdf.min.mjs");
  pdfjsLib.GlobalWorkerOptions.workerSrc = "./assets/pdfjs/pdf.worker.min.mjs";
  return pdfjsLib;
}
function b64ToBytes(dataUrl) {
  const b64 = dataUrl.slice(dataUrl.indexOf(",") + 1);
  const bin = atob(b64);
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
  return bytes;
}

// caché por capítulo: ci -> { hash, doc, loading: Promise|null }
const chapterCache = new Map();
let pdfRenderToken = 0;
let pageIO = null;
let curChapters = []; // metadatos vigentes: {ci, start, count, physStart}

// Firma de la config global (cambia => invalida TODOS los capítulos).
function cfgSig() {
  return JSON.stringify({ page: PAGE, folio: state.folio, opening: state.opening, justify: state.justify, hyphenate: state.hyphenate, widows: state.widows, debug: state.debug, quality: state.quality });
}
// Insertos de un capítulo, con páginas LOCALes (rebasadas a su rango físico).
function localInserts(c) {
  return state.inserts
    .filter((ins) => ins.page >= c.physStart && ins.page < c.physStart + c.count)
    .map((ins) => { const r = insertReq(ins); r.page = ins.page - c.physStart + 1; return r; });
}
function hashFor(c) {
  return JSON.stringify({ chap: CHAPTERS[c.ci], start: c.start, cfg: cfgSig(), ins: localInserts(c) });
}
// req de UN capítulo (1 chapter + insertos locales) para render_chapter.
function chapterReqFor(c) {
  return { ...buildReq(), chapters: [CHAPTERS[c.ci]], inserts: localInserts(c) };
}

// Página superior visible (ancla para D2).
function currentTopPage() {
  const kids = stage.children;
  for (const div of kids) {
    if (div.offsetTop + div.offsetHeight - stage.scrollTop > 0) return div.id;
  }
  return null;
}

async function renderPdf() {
  const token = ++pdfRenderToken;
  try {
    await ensurePdfjs();
    const t0 = performance.now();
    const anchor = currentTopPage(); // D2
    const req = buildReq();
    const spans = await invoke("paginate_doc", { req });
    if (token !== pdfRenderToken) return;

    // Offsets físicos por capítulo.
    let phys = 1;
    curChapters = spans.map((s) => { const o = { ci: s.chapter_index, start: s.start_number, count: s.page_count, physStart: phys }; phys += s.page_count; return o; });
    const totalPages = phys - 1;

    const scaleCss = Math.min(1, (stage.clientWidth - 40) / req.page.width);
    const W = req.page.width * scaleCss, H = req.page.height * scaleCss;

    // Reconstruir placeholders + nav.
    if (pageIO) pageIO.disconnect();
    pageIO = new IntersectionObserver(onPageIntersect, { root: stage, rootMargin: "1500px 0px" });
    stage.innerHTML = "";
    const navBody = $("nav_index"); navBody.innerHTML = "";

    for (const c of curChapters) {
      const ch = document.createElement("div");
      ch.className = "navchap";
      ch.textContent = (CHAPTERS[c.ci] && CHAPTERS[c.ci].title) || `Capítulo ${c.ci + 1}`;
      navBody.appendChild(ch);
      for (let i = 0; i < c.count; i++) {
        const globalN = c.physStart + i;
        const div = document.createElement("div");
        div.className = "page";
        div.id = `pg-${globalN}`;
        div.dataset.ci = c.ci; div.dataset.local = i + 1;
        // max-width:none anula el cap heredado de `.page` (modo PNG) que deformaba el aspecto.
        div.style.cssText = `width:${W}px;height:${H}px;max-width:none;margin:0 auto 14px;background:#fff;position:relative`;
        stage.appendChild(div);
        pageIO.observe(div);
        if (i === 0) {
          const btn = document.createElement("button");
          btn.className = "navpage";
          btn.textContent = `cap ${c.ci + 1} · hoja ${globalN}`;
          btn.addEventListener("click", () => document.getElementById(`pg-${globalN}`).scrollIntoView({ behavior: "smooth", block: "start" }));
          navBody.appendChild(btn);
        }
      }
    }

    if (anchor) { const el = document.getElementById(anchor); if (el) el.scrollIntoView({ block: "start" }); } // D2

    // B2: el IO ya dispara el render del/los capítulo(s) visibles primero. B3 prefetch:
    // tras un tick, precargamos los vecinos del primer capítulo visible.
    requestAnimationFrame(() => prefetchNeighbors(token));

    const ms = Math.round(performance.now() - t0);
    info.textContent = `MODO PDF · por capítulo\n${spans.length} caps · ${totalPages} hojas\npaginado ${ms} ms · img:${state.quality}`;
  } catch (e) {
    info.textContent = "ERROR PDF: " + e;
    console.error(e);
  }
}

// Asegura el doc del capítulo `ci` (render_chapter + getDocument), con caché y dedupe.
async function ensureChapter(ci, token) {
  const c = curChapters.find((x) => x.ci === ci);
  if (!c) return null;
  const hash = hashFor(c);
  const cached = chapterCache.get(ci);
  if (cached && cached.hash === hash && cached.doc) return cached.doc;       // A2 reuse
  if (cached && cached.hash === hash && cached.loading) return cached.loading; // dedupe en vuelo
  const loading = (async () => {
    const res = await invoke("render_chapter", { req: chapterReqFor(c), startNumber: c.start });
    const doc = await pdfjsLib.getDocument({ data: b64ToBytes(res.pdf) }).promise;
    chapterCache.set(ci, { hash, doc, loading: null });
    return doc;
  })();
  chapterCache.set(ci, { hash, doc: null, loading });
  return loading;
}

function onPageIntersect(entries) {
  for (const e of entries) {
    const div = e.target;
    if (e.isIntersecting) drawPage(div, pdfRenderToken);
    else if (div.dataset.rendered === "1" && div.dataset.keep !== "1") { div.dataset.rendered = "0"; } // libera al salir (mantiene canvas viejo como fallback visual)
  }
}

async function drawPage(div, token) {
  if (div.dataset.rendered === "1" || div.dataset.rendering === "1") return;
  div.dataset.rendering = "1";
  try {
    const ci = parseInt(div.dataset.ci, 10);
    const local = parseInt(div.dataset.local, 10);
    const doc = await ensureChapter(ci, token);
    if (!doc || token !== pdfRenderToken) return;
    if (local > doc.numPages) return; // recuento cambió; el próximo render reconcilia
    const page = await doc.getPage(local);
    if (token !== pdfRenderToken) return;
    const dpr = window.devicePixelRatio || 1;
    const scaleCss = div.clientWidth / page.getViewport({ scale: 1 }).width;
    const viewport = page.getViewport({ scale: scaleCss * dpr });
    const canvas = document.createElement("canvas");
    canvas.width = viewport.width; canvas.height = viewport.height;
    canvas.style.cssText = "width:100%;height:100%;display:block";
    await page.render({ canvasContext: canvas.getContext("2d"), viewport }).promise;
    if (token !== pdfRenderToken) return;

    // Capa de texto seleccionable: span transparentes alineados al render.
    const cssViewport = page.getViewport({ scale: scaleCss });
    const tl = document.createElement("div");
    tl.className = "textLayer";
    tl.style.setProperty("--scale-factor", scaleCss);
    const textLayer = new pdfjsLib.TextLayer({ textContentSource: page.streamTextContent(), container: tl, viewport: cssViewport });
    await textLayer.render();
    if (token !== pdfRenderToken) return;

    div.replaceChildren(canvas, tl); // D1: recién acá sacamos lo viejo, ya con el nuevo listo
    div.dataset.rendered = "1";
  } catch (_) {
    /* cancelado o página fuera de rango: ignorar */
  } finally {
    div.dataset.rendering = "0";
  }
}

// B3: precarga los capítulos vecinos al primero visible (no dibuja, solo trae el doc).
function prefetchNeighbors(token) {
  if (token !== pdfRenderToken) return;
  const top = currentTopPage();
  if (!top) return;
  const div = document.getElementById(top);
  if (!div) return;
  const ci = parseInt(div.dataset.ci, 10);
  for (const n of [ci + 1, ci - 1]) {
    if (curChapters.some((c) => c.ci === n)) ensureChapter(n, token);
  }
}

// ---------------- Camino PNG (original) ----------------
async function renderPng() {
  try {
    const first = insertReq(state.inserts[0]); // campos legacy (compat de contrato)
    const req = {
      page: PAGE,
      // legacy (el backend los ignora si inserts[] no está vacío; aquí están por contrato):
      spec: first.spec, image_page: first.page, caption: first.caption, split_columns: first.split_columns,
      silhouette: first.silhouette, image_src: first.image_src, alpha_threshold: first.alpha_threshold,
      silhouette_infiltrate: first.silhouette_infiltrate, silhouette_block: first.silhouette_block,
      silhouette_mode: first.silhouette_mode, silhouette_epsilon: first.silhouette_epsilon,
      // documento:
      justify: state.justify, hyphenate: state.hyphenate, widows: state.widows, debug: state.debug,
      chapters: CHAPTERS, folio: state.folio,
      opening: {
        enabled: state.opening.enabled, sink: state.opening.sink, label_gap: state.opening.label_gap, show_folio: state.opening.show_folio,
        capital: { ...state.opening.capital },
        elements: state.opening.elements.map((e) => ({ kind: e.kind, text: e.kind === "labeled" ? state.opening.label : "", font_size: e.font_size, style: e.style, align: e.align, space_before: 2, space_after: 8 })),
      },
      // multi-inserto + overrides:
      inserts: state.inserts.map(insertReq),
      page_overrides: [],
    };
    const res = await invoke("render_document", { req });

    stage.innerHTML = "";
    const navBody = $("nav_index");
    navBody.innerHTML = "";
    let curChap = -1;
    res.pages.forEach((p, i) => {
      const n = i + 1;
      const div = document.createElement("div");
      div.id = `pg-${n}`;
      div.className = "page" + (p.has_insert ? " imgpage" : "") + (p.blank ? " blank" : "");
      const cap = document.createElement("div");
      cap.className = "cap";
      cap.textContent = `Hoja ${n}/${res.pages.length}` + (p.has_insert ? "  ◆" : "") + (p.blank ? "  (blanco)" : "") + (p.chapter_start && !p.blank ? "  · inicio cap." : "") + `   ·   ${p.placed} palabras`;
      const img = document.createElement("img");
      img.src = p.png;
      div.append(cap, img);
      stage.append(div);

      if (p.chapter !== curChap) {
        curChap = p.chapter;
        const ch = document.createElement("div");
        ch.className = "navchap";
        ch.textContent = (CHAPTERS[p.chapter] && CHAPTERS[p.chapter].title) || `Capítulo ${p.chapter + 1}`;
        navBody.appendChild(ch);
      }
      const btn = document.createElement("button");
      btn.className = "navpage" + (p.has_insert ? " img" : "") + (p.blank ? " blank" : "");
      btn.textContent = p.blank ? `hoja ${n} · blanco` : `hoja ${n}` + (p.has_insert ? " ◆" : "") + (p.chapter_start ? " · inicio" : "");
      btn.addEventListener("click", () => document.getElementById(`pg-${n}`).scrollIntoView({ behavior: "smooth", block: "start" }));
      navBody.appendChild(btn);
    });

    buildImagesTab(res);

    info.textContent =
      `insertos: ${state.inserts.length}  ·  sel: #${state.sel + 1} (pág ${cur().page})\n` +
      `justif:${state.justify} guion:${state.hyphenate} viudas:${state.widows}\n` +
      `folios:${state.folio.enabled} apertura:${state.opening.enabled}  ·  hojas: ${res.pages.length}`;
  } catch (e) {
    info.textContent = "ERROR: " + e;
    console.error(e);
  }
}

// Pestaña "Imágenes": cada inserto -> su hoja.
function buildImagesTab(res) {
  const box = $("nav_images");
  box.innerHTML = "";
  const head = document.createElement("div");
  head.className = "navchap";
  head.textContent = "Insertos";
  box.appendChild(head);
  state.inserts.forEach((ins, i) => {
    const target = Math.min(ins.page, res.pages.length);
    const entry = document.createElement("button");
    entry.className = "navimg";
    if (ins.silhouette.enabled) {
      const img = document.createElement("img");
      img.src = "assets/" + ins.silhouette.src;
      entry.appendChild(img);
    } else {
      const b = document.createElement("div");
      b.className = "box";
      entry.appendChild(b);
    }
    const meta = document.createElement("div");
    meta.className = "meta";
    meta.textContent = `#${i + 1} · ${ins.silhouette.enabled ? SIL_LABELS[ins.silhouette.src] || "silueta" : ins.mode} → hoja ${target}`;
    entry.appendChild(meta);
    entry.addEventListener("click", () => {
      state.sel = i; syncControls(); markActive();
      const el = document.getElementById(`pg-${target}`);
      if (el) el.scrollIntoView({ behavior: "smooth", block: "start" });
    });
    box.appendChild(entry);
  });
}

// ---- bindings ----
function bindButtons(q, fn) {
  document.querySelectorAll(q).forEach((b) =>
    b.addEventListener("click", () => { fn(b); markActive(); buildInsertList(); scheduleRender(); })
  );
}
// per-inserto
bindButtons("button[data-mode]", (b) => (cur().mode = b.dataset.mode));
bindButtons("#grid button", (b) => (cur().position = parseInt(b.dataset.pos, 10)));
bindButtons("button[data-split]", (b) => (cur().split_columns = b.dataset.split === "true"));
bindButtons("button[data-cap]", (b) => (cur().caption_side = b.dataset.cap));
bindButtons("button[data-sil]", (b) => (cur().silhouette.enabled = b.dataset.sil === "true"));
bindButtons("button[data-infil]", (b) => (cur().silhouette.infiltrate = b.dataset.infil === "true"));
bindButtons("button[data-silmode]", (b) => (cur().silhouette.mode = b.dataset.silmode));
bindButtons("button[data-stackdir]", (b) => (cur().stack_dir = b.dataset.stackdir));
// documento
bindButtons("button[data-just]", (b) => (state.justify = b.dataset.just === "true"));
bindButtons("button[data-hyph]", (b) => (state.hyphenate = b.dataset.hyph === "true"));
bindButtons("button[data-wid]", (b) => (state.widows = b.dataset.wid === "true"));
bindButtons("button[data-debug]", (b) => (state.debug = b.dataset.debug === "true"));
bindButtons("button[data-folio]", (b) => (state.folio.enabled = b.dataset.folio === "true"));
bindButtons("button[data-open]", (b) => (state.opening.enabled = b.dataset.open === "true"));
bindButtons("button[data-cap-on]", (b) => (state.opening.capital.enabled = b.dataset.capOn === "true"));
bindButtons("button[data-capalign]", (b) => (state.opening.capital.align = b.dataset.capalign));

// añadir / quitar inserto
$("ins_add").addEventListener("click", () => {
  state.inserts.push(newInsert(cur().page, "box", 5, 240, 180));
  state.sel = state.inserts.length - 1;
  syncControls(); markActive(); scheduleRender();
});
$("ins_del").addEventListener("click", () => {
  if (state.inserts.length <= 1) return;
  state.inserts.splice(state.sel, 1);
  state.sel = Math.min(state.sel, state.inserts.length - 1);
  syncControls(); markActive(); scheduleRender();
});
$("ins_page").addEventListener("input", (e) => { cur().page = parseInt(e.target.value, 10) || 1; buildInsertList(); scheduleRender(); });

// selects / inputs per-inserto
$("frame_style").addEventListener("change", (e) => { cur().frame.style = e.target.value; scheduleRender(); });
$("f_color").addEventListener("input", (e) => { cur().frame.color = e.target.value; scheduleRender(); });
$("caption_text").addEventListener("input", (e) => { cur().caption_text = e.target.value; scheduleRender(); });
$("sil_src").addEventListener("change", (e) => {
  cur().silhouette.src = e.target.value;
  cur().img_h = Math.round(cur().img_w * (SIL_ASPECT[e.target.value] || 1));
  $("img_h").value = cur().img_h;
  buildInsertList(); scheduleRender();
});
$("sil_threshold").addEventListener("input", (e) => { cur().silhouette.threshold = parseInt(e.target.value, 10) || 128; scheduleRender(); });
$("sil_eps").addEventListener("input", (e) => { cur().silhouette.epsilon = parseFloat(e.target.value) || 0; scheduleRender(); });
$("sil_block").addEventListener("change", (e) => { cur().silhouette.block = e.target.value; scheduleRender(); });
[["f_offset", "offset"], ["f_thin", "thin"], ["f_thick", "thick"], ["f_sep", "sep"], ["f_bracket", "bracket_len"]]
  .forEach(([id, key]) => $(id).addEventListener("input", (e) => { const v = parseFloat(e.target.value); cur().frame[key] = Number.isFinite(v) ? v : 0; scheduleRender(); }));
[["img_w", "img_w"], ["img_h", "img_h"], ["pad_x", "pad_x"], ["pad_y", "pad_y"]]
  .forEach(([id, key]) => $(id).addEventListener("input", (e) => { const v = parseFloat(e.target.value); cur()[key] = Number.isFinite(v) ? v : 0; if (id.startsWith("img")) buildInsertList(); scheduleRender(); }));

// swap con candado (per-inserto)
function setSwap(axis, v) {
  cur()[axis] = v;
  if (cur().swap_lock) { const o = axis === "swap_x" ? "swap_y" : "swap_x"; cur()[o] = v; $(o).value = v; }
  scheduleRender();
}
$("stack_gap").addEventListener("input", (e) => { cur().stack_gap = parseFloat(e.target.value) || 0; scheduleRender(); });
$("swap_x").addEventListener("input", (e) => setSwap("swap_x", parseFloat(e.target.value) || 0));
$("swap_y").addEventListener("input", (e) => setSwap("swap_y", parseFloat(e.target.value) || 0));
$("swap_lock").addEventListener("click", () => {
  cur().swap_lock = !cur().swap_lock;
  if (cur().swap_lock) { cur().swap_y = cur().swap_x; $("swap_y").value = cur().swap_x; }
  markActive(); scheduleRender();
});

// documento: folio/opening
for (const [id, get, set] of TOGGLES) $(id).addEventListener("click", () => { set(!get()); markActive(); scheduleRender(); });
$("book_title").addEventListener("input", (e) => { state.folio.book_title = e.target.value; scheduleRender(); });
$("author").addEventListener("input", (e) => { state.folio.author = e.target.value; scheduleRender(); });
$("fixed_text").addEventListener("input", (e) => { state.folio.fixed_text = e.target.value; scheduleRender(); });
[["header_h", "header_h"], ["footer_h", "footer_h"], ["number_start", "number_start"]]
  .forEach(([id, key]) => $(id).addEventListener("input", (e) => { const v = parseFloat(e.target.value); state.folio[key] = Number.isFinite(v) ? v : 0; scheduleRender(); }));
$("cap_scaps").addEventListener("change", (e) => { state.opening.capital.small_caps = e.target.value; scheduleRender(); });
$("op_label").addEventListener("input", (e) => { state.opening.label = e.target.value; scheduleRender(); });
[["op_sink", () => state.opening, "sink"], ["op_gap", () => state.opening, "label_gap"],
 ["cap_lines", () => state.opening.capital, "lines"], ["cap_size", () => state.opening.capital, "font_size"],
 ["cap_gutter", () => state.opening.capital, "gutter"]]
  .forEach(([id, obj, key]) => $(id).addEventListener("input", (e) => { const v = parseFloat(e.target.value); obj()[key] = Number.isFinite(v) ? v : 0; scheduleRender(); }));

// tabs del índice
$("tab_index").addEventListener("click", () => { $("nav_index").style.display = ""; $("nav_images").style.display = "none"; $("tab_index").classList.add("active"); $("tab_images").classList.remove("active"); });
$("tab_images").addEventListener("click", () => { $("nav_index").style.display = "none"; $("nav_images").style.display = ""; $("tab_images").classList.add("active"); $("tab_index").classList.remove("active"); });

// Toggle PDF/PNG (flotante).
const modeBtn = document.createElement("button");
modeBtn.style.cssText = "position:fixed;top:8px;right:10px;z-index:50;padding:6px 12px;font-weight:600;";
const syncModeBtn = () => (modeBtn.textContent = state.pdfMode ? "◆ PDF (vivo)" : "▦ PNG (raster)");
syncModeBtn();
modeBtn.addEventListener("click", () => { state.pdfMode = !state.pdfMode; syncModeBtn(); render(); });
document.body.appendChild(modeBtn);

// Toggle calidad de imágenes (solo PDF).
const qualBtn = document.createElement("button");
qualBtn.style.cssText = "position:fixed;top:8px;right:140px;z-index:50;padding:6px 12px;font-weight:600;";
const syncQualBtn = () => (qualBtn.textContent = state.quality === "final" ? "🖼 img: FINAL" : "🖼 img: preview");
syncQualBtn();
qualBtn.addEventListener("click", () => { state.quality = state.quality === "final" ? "preview" : "final"; syncQualBtn(); if (state.pdfMode) render(); });
document.body.appendChild(qualBtn);

// B3: al scrollear, precargar vecinos del capítulo visible (debounced).
let scrollTimer = null;
stage.addEventListener("scroll", () => {
  if (!state.pdfMode) return;
  clearTimeout(scrollTimer);
  scrollTimer = setTimeout(() => prefetchNeighbors(pdfRenderToken), 120);
});

// ====================== Selección de texto → copiar + emitir ======================
// El usuario selecciona texto sobre la capa transparente; al soltar emitimos el
// texto + capítulo + hoja para que el programa anfitrión navegue a ese lugar.
const emitEvent = window.__TAURI__?.event?.emit;

// .page que contiene un nodo del DOM (sube desde el nodo de selección).
function pageDivOf(node) {
  let el = node && (node.nodeType === 1 ? node : node.parentElement);
  return el ? el.closest(".page") : null;
}

// Devuelve {text, chapter, chapterTitle, page, local} de la selección actual, o null.
function currentSelectionPayload() {
  const sel = window.getSelection();
  if (!sel || sel.isCollapsed) return null;
  const text = sel.toString().trim();
  if (!text) return null;
  const div = pageDivOf(sel.anchorNode) || pageDivOf(sel.focusNode);
  if (!div) return null; // selección fuera del documento
  const ci = parseInt(div.dataset.ci, 10);
  const local = parseInt(div.dataset.local, 10);
  const globalN = parseInt((div.id || "pg-0").slice(3), 10);
  return {
    text,
    chapter: ci,
    chapter_title: (CHAPTERS[ci] && CHAPTERS[ci].title) || `Capítulo ${ci + 1}`,
    page: globalN,    // hoja física global
    local,            // página dentro del capítulo
  };
}

// Copia al portapapeles y emite el evento (idempotente: no repite la misma selección).
let lastEmitted = "";
async function emitSelection(force) {
  const p = currentSelectionPayload();
  if (!p) return;
  const sig = `${p.chapter}#${p.page}#${p.text}`;
  if (!force && sig === lastEmitted) return;
  lastEmitted = sig;
  try { await navigator.clipboard.writeText(p.text); } catch (_) { /* sin permiso de clipboard: el copy nativo cubre Ctrl+C */ }
  if (emitEvent) emitEvent("text-selected", p);
  info.textContent = `SELECCIÓN · cap ${p.chapter + 1} · hoja ${p.page}\n${p.text.length} car. copiados + emitidos\n“${p.text.slice(0, 60)}${p.text.length > 60 ? "…" : ""}”`;
}

// Soltar el mouse o teclado tras seleccionar → emite.
stage.addEventListener("mouseup", () => setTimeout(() => emitSelection(false), 0));
document.addEventListener("keyup", (e) => { if (e.shiftKey || e.key === "Shift") emitSelection(false); });
// Ctrl+C nativo: aseguramos clipboard + evento aunque el span sea transparente.
document.addEventListener("copy", () => emitSelection(true));

syncControls();
markActive();
render();
