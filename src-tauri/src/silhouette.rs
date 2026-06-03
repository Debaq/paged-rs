//! Silueta por alfa. Dos caminos seleccionables:
//!   - CAMINO A (default): vectoriza el contorno a polígono (fronteras izq/der por fila,
//!     simplificadas con Douglas-Peucker) y evalúa el cruce por banda en coordenada
//!     CONTINUA → borde suave, sin la escalera del muestreo por píxel.
//!   - CAMINO B: muestreo directo por banda (escalonado). Se mantiene para comparar.
//!
//! El motor no cambia: pide el/los hueco(s) de cada banda; aquí se calculan de un modo u
//! otro. Decisión vigente: CASCO MACIZO (un tramo [min_x,max_x] por banda, sin infiltrar),
//! salvo el toggle "infiltrar" del Camino B. Lado bloqueado (auto/forzado) rellena la bahía.

use serde::Deserialize;

use crate::layout::Rectf;

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SilMode {
    /// Polígono (Douglas-Peucker) — borde suave. Default.
    A,
    /// Muestreo por banda — escalonado. Comparación.
    B,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockMode {
    Auto,
    Left,
    Right,
    None,
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    None,
    Left,
    Right,
}

pub struct Silhouette {
    w: u32,
    h: u32,
    visual: Rectf,
    swap: f32,
    mode: SilMode,
    infiltrate: bool, // solo Camino B
    block: Side,
    pr_left: f32,
    pr_right: f32,
    row_runs: Vec<Vec<(u32, u32)>>, // Camino B
    // Camino A: fronteras simplificadas, en (fila, columna) con coords f32.
    left_poly: Vec<(f32, f32)>,
    right_poly: Vec<(f32, f32)>,
    first_row: f32,
    last_row: f32,
}

impl Silhouette {
    const EDGE_TOL: f32 = 12.0;

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        alpha: &[u8],
        w: u32,
        h: u32,
        visual: Rectf,
        threshold: u8,
        swap: f32,
        mode: SilMode,
        infiltrate: bool,
        block_mode: BlockMode,
        epsilon: f32,
        pr_left: f32,
        pr_right: f32,
    ) -> Self {
        // Runs opacos por fila + casco (min,max) por fila.
        let mut row_runs = Vec::with_capacity(h as usize);
        let mut left_pts: Vec<(f32, f32)> = Vec::new(); // (fila, col)
        let mut right_pts: Vec<(f32, f32)> = Vec::new();
        for row in 0..h {
            let base = (row * w) as usize;
            let mut runs = Vec::new();
            let mut start: Option<u32> = None;
            for col in 0..w {
                let opaque = alpha.get(base + col as usize).copied().unwrap_or(0) > threshold;
                match (opaque, start) {
                    (true, None) => start = Some(col),
                    (false, Some(s)) => {
                        runs.push((s, col - 1));
                        start = None;
                    }
                    _ => {}
                }
            }
            if let Some(s) = start {
                runs.push((s, w - 1));
            }
            if let (Some(&(a, _)), Some(&(_, b))) = (runs.first(), runs.last()) {
                left_pts.push((row as f32, a as f32));
                right_pts.push((row as f32, (b + 1) as f32));
            }
            row_runs.push(runs);
        }

        let (first_row, last_row) = match (left_pts.first(), left_pts.last()) {
            (Some(f), Some(l)) => (f.0, l.0),
            _ => (0.0, 0.0),
        };
        // Camino A: simplifica las fronteras.
        let (left_poly, right_poly) = if mode == SilMode::A {
            (douglas_peucker(&left_pts, epsilon.max(0.0)), douglas_peucker(&right_pts, epsilon.max(0.0)))
        } else {
            (Vec::new(), Vec::new())
        };

        let auto = if visual.x <= pr_left + Self::EDGE_TOL {
            Side::Left
        } else if visual.right() >= pr_right - Self::EDGE_TOL {
            Side::Right
        } else {
            Side::None
        };
        let block = match block_mode {
            BlockMode::Auto => auto,
            BlockMode::Left => Side::Left,
            BlockMode::Right => Side::Right,
            BlockMode::None => Side::None,
        };

        Silhouette {
            w, h, visual, swap, mode, infiltrate, block, pr_left, pr_right,
            row_runs, left_poly, right_poly, first_row, last_row,
        }
    }

    fn col_to_x(&self, col: f32) -> f32 {
        self.visual.x + col * (self.visual.w / self.w as f32)
    }
    fn row_to_y(&self, row: f32) -> f32 {
        self.visual.y + row * (self.visual.h / self.h as f32)
    }
    fn y_to_row(&self, y: f32) -> f32 {
        (y - self.visual.y) / self.visual.h.max(1e-3) * self.h as f32
    }

    /// Aplica lado bloqueado + swap a un tramo de casco [hull_l, hull_r] (coords de hoja).
    fn apply_block_swap(&self, hull_l: f32, hull_r: f32, yt: f32, yb: f32, out: &mut Vec<Rectf>) {
        let x0 = if self.block == Side::Left { self.pr_left } else { hull_l - self.swap };
        let x1 = if self.block == Side::Right { self.pr_right } else { hull_r + self.swap };
        out.push(Rectf { x: x0, y: yt, w: x1 - x0, h: yb - yt });
    }

    pub fn append_band(&self, yt: f32, yb: f32, out: &mut Vec<Rectf>) {
        match self.mode {
            SilMode::A => self.band_poly(yt, yb, out),
            SilMode::B => self.band_scan(yt, yb, out),
        }
    }

    /// CAMINO A: evalúa las fronteras (polígono) en los bordes de la banda → casco suave.
    fn band_poly(&self, yt: f32, yb: f32, out: &mut Vec<Rectf>) {
        if self.left_poly.is_empty() {
            return;
        }
        let rt = self.y_to_row(yt);
        let rb = self.y_to_row(yb);
        if rb < self.first_row || rt > self.last_row {
            return; // banda fuera del rango vertical de la forma
        }
        let rt = rt.clamp(self.first_row, self.last_row);
        let rb = rb.clamp(self.first_row, self.last_row);
        // min de la frontera izquierda y max de la derecha sobre [rt, rb].
        let l = poly_at(&self.left_poly, rt).min(poly_at(&self.left_poly, rb));
        let r = poly_at(&self.right_poly, rt).max(poly_at(&self.right_poly, rb));
        self.apply_block_swap(self.col_to_x(l), self.col_to_x(r), yt, yb, out);
    }

    /// CAMINO B: muestreo por banda (escalonado). Hull o infiltrar.
    fn band_scan(&self, yt: f32, yb: f32, out: &mut Vec<Rectf>) {
        if self.w == 0 || self.h == 0 || yb <= self.visual.y || yt >= self.visual.bottom() {
            return;
        }
        let r0 = self.y_to_row(yt).floor().clamp(0.0, self.h as f32) as u32;
        let mut r1 = self.y_to_row(yb).ceil().clamp(0.0, self.h as f32) as u32;
        if r1 <= r0 {
            r1 = (r0 + 1).min(self.h);
        }
        if self.infiltrate {
            let mut cols: Vec<(u32, u32)> = Vec::new();
            for row in r0..r1 {
                cols.extend_from_slice(&self.row_runs[row as usize]);
            }
            if cols.is_empty() {
                return;
            }
            cols.sort_by_key(|r| r.0);
            let mut merged: Vec<(u32, u32)> = Vec::new();
            for (a, b) in cols {
                match merged.last_mut() {
                    Some(last) if a <= last.1 + 1 => last.1 = last.1.max(b),
                    _ => merged.push((a, b)),
                }
            }
            for (a, b) in merged {
                out.push(Rectf {
                    x: self.col_to_x(a as f32) - self.swap,
                    y: yt,
                    w: self.col_to_x((b + 1) as f32) - self.col_to_x(a as f32) + 2.0 * self.swap,
                    h: yb - yt,
                });
            }
            return;
        }
        // Casco macizo (escalonado).
        let mut min_c = u32::MAX;
        let mut max_c = 0u32;
        for row in r0..r1 {
            for &(a, b) in &self.row_runs[row as usize] {
                min_c = min_c.min(a);
                max_c = max_c.max(b);
            }
        }
        if min_c == u32::MAX {
            return;
        }
        self.apply_block_swap(self.col_to_x(min_c as f32), self.col_to_x((max_c + 1) as f32), yt, yb, out);
    }

    /// Polígono del casco en coords de HOJA (para debug). Solo Camino A.
    pub fn outline(&self) -> Vec<(f32, f32)> {
        let mut pts = Vec::new();
        for &(row, col) in &self.left_poly {
            pts.push((self.col_to_x(col), self.row_to_y(row)));
        }
        for &(row, col) in self.right_poly.iter().rev() {
            pts.push((self.col_to_x(col), self.row_to_y(row)));
        }
        pts
    }
}

/// Evalúa una polilínea ordenada por fila en `row` (lerp). `poly` = [(fila, col)].
fn poly_at(poly: &[(f32, f32)], row: f32) -> f32 {
    if poly.is_empty() {
        return 0.0;
    }
    if row <= poly[0].0 {
        return poly[0].1;
    }
    if row >= poly[poly.len() - 1].0 {
        return poly[poly.len() - 1].1;
    }
    for w in poly.windows(2) {
        let (r0, c0) = w[0];
        let (r1, c1) = w[1];
        if row >= r0 && row <= r1 {
            let t = if (r1 - r0).abs() < 1e-6 { 0.0 } else { (row - r0) / (r1 - r0) };
            return c0 + t * (c1 - c0);
        }
    }
    poly[poly.len() - 1].1
}

/// Douglas-Peucker sobre puntos (fila, col). `eps` en píxeles.
fn douglas_peucker(pts: &[(f32, f32)], eps: f32) -> Vec<(f32, f32)> {
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let mut keep = vec![false; pts.len()];
    keep[0] = true;
    keep[pts.len() - 1] = true;
    let mut stack = vec![(0usize, pts.len() - 1)];
    while let Some((s, e)) = stack.pop() {
        let mut dmax = 0.0;
        let mut idx = s;
        for i in (s + 1)..e {
            let d = perp_dist(pts[i], pts[s], pts[e]);
            if d > dmax {
                dmax = d;
                idx = i;
            }
        }
        if dmax > eps && idx > s {
            keep[idx] = true;
            stack.push((s, idx));
            stack.push((idx, e));
        }
    }
    pts.iter().enumerate().filter(|(i, _)| keep[*i]).map(|(_, p)| *p).collect()
}

fn perp_dist(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (px, py) = p;
    let (ax, ay) = a;
    let (bx, by) = b;
    let (dx, dy) = (bx - ax, by - ay);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-6 {
        return (px - ax).hypot(py - ay);
    }
    (dx * (ay - py) - (ax - px) * dy).abs() / len
}
