// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! A montage's captions kept off the faces: the project drawn without
//! them, the faces found in it by YuNet on this machine, and the captions
//! put where `montaje::colocacion` says. No AI is asked.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use analisis::caras::{BuscaCaras, Detector};
use concat_api::Api;
use concat_host::AppDirs;
use concat_host::titles::Titles;
use concat_project::DocumentSettings;
use concat_project::model::{ClipKind, Project};
use montaje::Encargo;
use montaje::avance::Parada;
use montaje::colocacion::{self, Caja, Colocacion};

/// The longest side of a frame looked at: YuNet takes 640, and it is
/// enough to read a caption.
const LADO: f64 = 640.0;

/// How see-through a pixel of a title can be and still be its words: the
/// shadow is not.
const OPACO: u8 = 128;

/// Moves the captions of the first `cuantas` timelines of `project` that
/// cover a face, drawing drafts in the folder `borrador`. One that cannot
/// be looked at keeps its captions where they were.
pub(crate) fn colocar(
    dirs: &AppDirs,
    project: &mut Project,
    cuantas: usize,
    borrador: &Path,
    parada: &Parada,
) -> Vec<Colocacion> {
    let mut detector = None;
    let mut hechas = Vec::new();
    for n in 0..project.timelines.len().min(cuantas) {
        let carpeta = borrador.join(format!("textos_{n}"));
        let hecha = una(dirs, project, n, &carpeta, &mut detector, parada);
        let _ = std::fs::remove_dir_all(&carpeta);
        match hecha {
            Ok(hecha) => {
                log::info!("montaje: captions of {}: {hecha:?}", project.timelines[n].name);
                hechas.push(hecha);
            }
            Err(error) => {
                log::warn!("montaje: captions of {} left where they were: {error}", project.timelines[n].name);
                hechas.push(Colocacion::default());
            }
        }
    }
    hechas
}

/// `encargo`'s plan laid out for the project in `proyecto`, its captions
/// off the faces; those of a video only captioned stay all in one place, at
/// the bottom, as captions do.
pub(crate) fn preparar(dirs: &AppDirs, encargo: &Encargo, proyecto: &Path, parada: &Parada) -> Result<Project, String> {
    let mut nuevo = encargo.preparar(proyecto).map_err(|error| error.to_string())?;
    if !encargo.receta.integro {
        acomodar(dirs, &encargo.trabajo, &mut nuevo, parada);
    }
    Ok(nuevo)
}

/// The captions of every frame of `project`, laid out from the job
/// `trabajo`, put off the faces; what found no room is noted in the plan.
pub(crate) fn acomodar(dirs: &AppDirs, trabajo: &Path, project: &mut Project, parada: &Parada) {
    let cuantas = project.timelines.len();
    let hechas = colocar(dirs, project, cuantas, trabajo, parada);
    let sin_sitio = hechas.into_iter().flat_map(|hecha| hecha.sin_sitio);
    if let Err(error) = colocacion::anotar(trabajo, sin_sitio) {
        log::warn!("montaje: captions with no room not noted: {error}");
    }
}

fn una(
    dirs: &AppDirs,
    project: &mut Project,
    n: usize,
    carpeta: &Path,
    detector: &mut Option<Detector>,
    parada: &Parada,
) -> Result<Colocacion, String> {
    let linea = &project.timelines[n];
    if !linea.clips.iter().any(|clip| clip.kind == ClipKind::Text) {
        return Ok(Colocacion::default());
    }
    let video = linea.video.clone();
    let tamano = encajado(video.width, video.height);
    let mut solo = project.clone();
    solo.active_timeline_id = linea.id.clone();
    solo.timelines = vec![Arc::clone(linea)];
    let cajas = cajas(dirs, &solo, tamano)?;

    Arc::make_mut(&mut solo.timelines[0]).clips.retain(|clip| clip.kind != ClipKind::Text);
    let settings = DocumentSettings {
        name: "textos".to_owned(),
        width: video.width,
        height: video.height,
        rate_num: video.rate_num,
        rate_den: video.rate_den,
    };
    montaje::escribir(carpeta, &settings, &solo).map_err(|error| error.to_string())?;
    let mut api = Api::with_dirs(dirs.clone(), Arc::new(|_| {}));
    let ruta = carpeta.to_string_lossy().into_owned();
    api.open_draft(&ruta).map_err(|error| error.message)?;
    if detector.is_none() {
        *detector = Some(Detector::new()?);
    }
    let detector = detector.as_mut().ok_or("no hay detector de caras")?;
    colocacion::colocar(project, n, &cajas, &mut |segundos| {
        let mut vistas = Vec::with_capacity(segundos.len());
        for segundo in segundos {
            if parada.cancelada() {
                return Err("cancelado".to_owned());
            }
            let (ancho, alto, rgba) = api.pixels(&ruta, *segundo, Some(tamano)).map_err(|error| error.message)?;
            let caras = detector.caras(&rgba, ancho as usize, alto as usize)?;
            vistas.push(caras.into_iter().map(Caja::from).collect());
        }
        Ok(vistas)
    })
}

/// The box of the words of each text clip, by clip id, as fractions of the
/// frame: as painted, not as wide as their lines could be.
fn cajas(dirs: &AppDirs, project: &Project, (ancho, alto): (u32, u32)) -> Result<HashMap<String, Caja>, String> {
    let mut cajas = HashMap::new();
    for titulo in Titles::new(dirs).clips(project, ancho, alto) {
        let imagen = image::open(&titulo.clip.path)
            .map_err(|error| format!("{}: {error}", titulo.clip.path))?
            .to_rgba8();
        let (mut x0, mut y0, mut x1, mut y1) = (ancho, alto, 0, 0);
        for (x, y, _) in imagen.enumerate_pixels().filter(|(.., pixel)| pixel.0[3] >= OPACO) {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
        }
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        let (w, h) = (f64::from(ancho), f64::from(alto));
        let caja = [
            f64::from(x0) / w + titulo.clip.offset_x,
            f64::from(y0) / h + titulo.clip.offset_y,
            f64::from(x1 - x0) / w,
            f64::from(y1 - y0) / h,
        ];
        cajas.insert(titulo.clip_id, caja);
    }
    Ok(cajas)
}

/// A frame of this size within [`LADO`], in even numbers.
pub(crate) fn encajado(ancho: u32, alto: u32) -> (u32, u32) {
    let escala = (LADO / f64::from(ancho.max(alto).max(1))).min(1.0);
    let par = |lado: u32| (((f64::from(lado) * escala / 2.0).round() as u32) * 2).max(2);
    (par(ancho), par(alto))
}

#[cfg(test)]
mod tests {
    use super::encajado;

    #[test]
    fn a_frame_is_shrunk_to_be_looked_at_and_never_enlarged() {
        assert_eq!(encajado(1080, 1920), (360, 640));
        assert_eq!(encajado(3840, 2160), (640, 360));
        assert_eq!(encajado(1080, 1080), (640, 640));
        assert_eq!(encajado(320, 180), (320, 180));
    }
}
