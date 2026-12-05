// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! A photo cut into planes by how near each part of it is, as PNG files a
//! project can hold: the whole photo at the back, then each nearer plane
//! with what is farther made transparent. The depth model is fetched the
//! first time, as the cutout's are; the planes are written once per photo
//! and found again after.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use concat_core::Frame;
use concat_media::{DecodeOptions, Decoder, FrameSource};
use concat_vision::depth::{self, Estimator};
use concat_vision::{ModelId, models};

use crate::cutout::{Progress, fetch};

/// The fewest and most planes a photo is cut into, the back one counted.
pub const PLANOS: (usize, usize) = (2, 4);

/// The longest side a plane is written at: past this a still only grows
/// the files, not what a frame of video shows.
const LADO: u32 = 2560;

/// The planes of the photo at `foto`, back first, written under
/// `carpeta` - or found there from an earlier call. `datos` is the app's
/// data folder, where the model lives. Blocks: run it off the window.
pub fn planos(
    datos: &Path,
    foto: &Path,
    cuantos: usize,
    carpeta: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(Progress),
) -> Result<Vec<PathBuf>, String> {
    if !(PLANOS.0..=PLANOS.1).contains(&cuantos) {
        return Err(format!("de {} a {} planos, no {cuantos}", PLANOS.0, PLANOS.1));
    }
    let destino = carpeta.join(clave(foto, cuantos));
    let archivos: Vec<PathBuf> = (1..=cuantos)
        .map(|n| destino.join(format!("plano-{n}.png")))
        .collect();
    if archivos.iter().all(|archivo| archivo.is_file()) {
        return Ok(archivos);
    }
    let modelo = models::model_file(datos, ModelId::Depth);
    if !models::installed(datos, ModelId::Depth) {
        fetch(ModelId::Depth, &modelo, cancel, progress)?;
    }
    let imagen = leer(foto)?;
    let profundidad = Estimator::load(&modelo)?.depth(&imagen)?;
    std::fs::create_dir_all(&destino).map_err(|error| format!("{}: {error}", destino.display()))?;
    for (plano, archivo) in depth::split(&imagen, &profundidad, cuantos).iter().zip(&archivos) {
        escribir(plano, archivo)?;
    }
    Ok(archivos)
}

/// The folder a photo's planes go in: its path and its last change, so a
/// photo edited since is cut again.
fn clave(foto: &Path, cuantos: usize) -> String {
    let mut hasher = DefaultHasher::new();
    foto.hash(&mut hasher);
    if let Ok(cambio) = std::fs::metadata(foto).and_then(|meta| meta.modified()) {
        cambio.hash(&mut hasher);
    }
    let nombre = foto
        .file_stem()
        .map(|stem| stem.to_string_lossy().chars().filter(|c| c.is_alphanumeric()).take(24).collect())
        .unwrap_or_else(|| String::from("foto"));
    format!("{nombre}-{:012x}-{cuantos}", hasher.finish() & 0xffff_ffff_ffff)
}

/// The photo decoded, no larger than [`LADO`] on its long side.
fn leer(foto: &Path) -> Result<Frame, String> {
    let info = concat_media::probe(foto).map_err(crate::media::describe)?;
    let video = info.require_video().map_err(crate::media::describe)?;
    let (ancho, alto) = (video.width, video.height);
    let mut opciones = DecodeOptions::default().in_software();
    if ancho.max(alto) > LADO {
        let escala = f64::from(LADO) / f64::from(ancho.max(alto));
        let lado = |n: u32| (((f64::from(n) * escala).round() as u32).max(2)) & !1;
        opciones = opciones.scaled_to(lado(ancho), lado(alto));
    }
    let mut decoder = Decoder::open(foto, &opciones).map_err(crate::media::describe)?;
    decoder
        .next_frame()
        .map_err(crate::media::describe)?
        .ok_or_else(|| format!("{} no tiene imagen", foto.display()))
}

/// `plano` as a PNG at `archivo`, written beside and renamed, so a file
/// there is always whole.
fn escribir(plano: &Frame, archivo: &Path) -> Result<(), String> {
    let parcial = archivo.with_extension("part.png");
    let escrito = (|| {
        let file = std::fs::File::create(&parcial).map_err(|error| error.to_string())?;
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), plano.width(), plano.height());
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|error| error.to_string())?;
        writer.write_image_data(plano.pixels()).map_err(|error| error.to_string())
    })();
    match escrito {
        Ok(()) => std::fs::rename(&parcial, archivo).map_err(|error| format!("{}: {error}", archivo.display())),
        Err(error) => {
            let _ = std::fs::remove_file(&parcial);
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_names_the_photo_and_the_count() {
        let a = clave(Path::new("/fotos/Playa de verano.jpg"), 3);
        assert!(a.starts_with("Playadeverano-"), "{a}");
        assert!(a.ends_with("-3"));
        assert_ne!(a, clave(Path::new("/fotos/Playa de verano.jpg"), 2));
        assert_ne!(a, clave(Path::new("/otras/Playa de verano.jpg"), 3));
    }

    #[test]
    fn a_count_out_of_range_is_refused_before_anything_is_fetched() {
        let cancel = AtomicBool::new(false);
        let error = planos(Path::new("/nada"), Path::new("/nada.jpg"), 7, Path::new("/nada"), &cancel, &mut |_| {})
            .unwrap_err();
        assert!(error.contains("planos"), "{error}");
    }
}
