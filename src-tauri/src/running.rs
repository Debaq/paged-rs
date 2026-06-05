//! Insertos REPETIDOS (motivos): una imagen decorativa que se repite en cada hoja de un
//! ámbito (libro entero o rango de capítulos). A diferencia de los insertos normales, NO
//! participa del flujo (no excluye texto): es pura decoración. Por eso se sintetiza un
//! inserto por hoja DESPUÉS de maquetar y se dibuja en la misma capa de imágenes.
//!
//! Posición/tamaño salen del `ImageSpec` (mismo modelo que los insertos), así que el
//! motivo puede ser un adorno de esquina, un filete de margen, una marca de agua a
//! sangre, etc. La paridad recto/verso la resuelve `place_image` (se espeja en verso).

use serde::Deserialize;

use crate::layout::ImageSpec;

/// Ámbito del motivo: todo el libro o un rango de capítulos (índices inclusive).
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RunScope {
    Book,
    Chapters { from: usize, to: usize },
}

impl RunScope {
    /// ¿Aplica a una hoja de este capítulo?
    pub fn includes(&self, chapter_index: usize) -> bool {
        match self {
            RunScope::Book => true,
            RunScope::Chapters { from, to } => chapter_index >= *from && chapter_index <= *to,
        }
    }
}

/// Un motivo repetido. `spec` define posición/modo/tamaño (reusa el modelo de insertos);
/// `image_src` es la imagen a dibujar.
#[derive(Clone, Debug, Deserialize)]
pub struct RunningInsert {
    pub spec: ImageSpec,
    #[serde(default)]
    pub image_src: String,
    pub scope: RunScope,
    /// Omitir la primera hoja de cada capítulo (apertura) — útil si choca con el rótulo.
    #[serde(default)]
    pub skip_chapter_start: bool,
}
