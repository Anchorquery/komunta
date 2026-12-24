// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! Where the captions of a laid out montage go, so that they do not cover
//! a face.
//!
//! The layout puts every caption at a set height. Here the frames are
//! looked at as they will be seen, without the captions, and one that would
//! fall on a face goes to the nearest free place; a photo shown whole over
//! its blur can move instead, since it has room above and below. What
//! covers no face stays where it was. A caption keeps its place all the
//! time it is on screen, lines that pile up move as one, and one caption
//! does not jump away from the last for a small gain.
//!
//! Who can draw a project and find faces in it is the app; this decides.

use std::collections::HashMap;
use std::path::Path;

use concat_project::Project;
use concat_project::model::{Background, Clip, ClipKind, KeyProperty, Timeline};
use serde_json::{Value, json};

/// A box as `[x, y, width, height]`, fractions of the frame.
pub type Caja = [f64; 4];

/// Finds the faces in the frames at these seconds of the timeline without
/// its captions, in order.
pub type Ojos<'a> = dyn FnMut(&[f64]) -> Result<Vec<Vec<Caja>>, String> + 'a;

/// What covering a face costs, against moving a caption the whole frame.
const CARA: f64 = 10.0;
/// A caption that costs less than this over faces is fine where it is.
const TOLERANCIA: f64 = 0.5;
/// How much of a face may be touched before it counts: a chin, some hair.
const ROCE: f64 = 0.12;
/// How high a face is, against the frame's shorter side, to begin to
/// matter, and to matter in full: the ones at the back of a crowd do not.
const CARA_MINIMA: f64 = 0.03;
const CARA_PLENA: f64 = 0.08;
/// Room left around the words.
const AIRE: f64 = 0.008;
/// Nothing is put nearer than this to the top or the bottom.
const MARGEN: f64 = 0.05;
/// The top and the bottom of an upright video that the platforms write
/// over: Meta's margins for Reels ads. Avoided, not forbidden.
const TAPADO_ARRIBA: f64 = 0.14;
const TAPADO_ABAJO: f64 = 0.35;
/// Of the bottom, what the name and the description always cover.
const TAPADO_SIEMPRE: f64 = 0.18;
/// How far apart the heights tried are.
const PASO: f64 = 0.02;
/// The sizes tried, and what each costs.
const TAMANOS: [(f64, f64); 3] = [(1.0, 0.0), (0.85, 0.5), (0.7, 1.1)];
/// What it costs, at most, that a caption is not where the last one was;
/// in full from a few hundredths of the frame on.
const SALTO: f64 = 0.6;
const SALTO_PLENO: f64 = 0.06;
/// What it costs to move one that was fine, to go with its neighbours: it
/// pays between two that move, not for a whole run after one.
const ARRASTRE: f64 = 0.15;
/// Captions nearer than this follow one another.
const SEGUIDOS: f64 = 0.6;
/// What covering a whole photo costs, when it could give way.
const FOTO: f64 = 0.3;
/// The longest that goes by between two looks at a caption.
const MIRAR_CADA: f64 = 1.0;

/// What was done to a timeline.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Colocacion {
    /// The captions moved: when, and their words.
    pub movidos: Vec<(f64, String)>,
    /// The photos moved to make room: when, and the clip.
    pub fotos: Vec<(f64, String)>,
    /// The captions that still cover a face: there was no room.
    pub sin_sitio: Vec<(f64, String)>,
}

/// Captions on screen together, which move as one.
struct Bloque {
    /// Its clips, by their place in the timeline, and their words' box.
    textos: Vec<(usize, Caja)>,
    ini: f64,
    fin: f64,
    /// The height it turns and shrinks about.
    centro: f64,
    arriba: f64,
    abajo: f64,
    /// When it is looked at.
    instantes: Vec<usize>,
}

/// A photo shown whole over its blur.
struct Foto {
    clip: usize,
    /// Its picture, at its largest.
    caja: Caja,
    /// How far it can go up or down and stay whole.
    holgura: f64,
}

/// What is seen at a moment.
struct Instante {
    t: f64,
    /// The photo on top, when it could move.
    foto: Option<usize>,
    /// Each face, and how much it matters.
    caras: Vec<(Caja, f64)>,
}

/// A place for a block: how far from its own, and at what size.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Sitio {
    dy: f64,
    escala: f64,
    coste: f64,
}

/// Puts the captions of `project`'s timeline `n` where they cover no face.
/// `cajas` has the box of the words of each text clip, by clip id, where it
/// is now; `ojos` looks at the frames.
pub fn colocar(
    project: &mut Project,
    n: usize,
    cajas: &HashMap<String, Caja>,
    ojos: &mut Ojos,
) -> Result<Colocacion, String> {
    let Some(linea) = project.timelines.get(n) else {
        return Ok(Colocacion::default());
    };
    let frame = (f64::from(linea.video.width), f64::from(linea.video.height));
    let mut bloques = bloques(linea, cajas);
    if bloques.is_empty() {
        return Ok(Colocacion::default());
    }
    let fotos = fotos(project, linea, frame);
    let mut tiempos: Vec<f64> = Vec::new();
    for bloque in &mut bloques {
        for t in momentos(linea, bloque.ini, bloque.fin) {
            let cual = tiempos.iter().position(|otro| (otro - t).abs() < 0.02).unwrap_or_else(|| {
                tiempos.push(t);
                tiempos.len() - 1
            });
            if !bloque.instantes.contains(&cual) {
                bloque.instantes.push(cual);
            }
        }
    }
    let vistas = ojos(&tiempos)?;
    if vistas.len() != tiempos.len() {
        return Err(format!("se pidieron {} fotogramas y se miraron {}", tiempos.len(), vistas.len()));
    }
    let corto = frame.0.min(frame.1).max(1.0);
    let instantes: Vec<Instante> = tiempos
        .into_iter()
        .zip(vistas)
        .map(|(t, caras)| Instante {
            t,
            foto: foto_en(linea, &fotos, t),
            caras: caras
                .into_iter()
                .map(|cara| {
                    let alto = cara[3] * frame.1 / corto;
                    (cara, ((alto - CARA_MINIMA) / (CARA_PLENA - CARA_MINIMA)).clamp(0.0, 1.0))
                })
                .filter(|(_, peso)| *peso > 0.0)
                .collect(),
        })
        .collect();

    let escena = Escena { bloques: &bloques, fotos: &fotos, instantes: &instantes, vertical: frame.1 > frame.0, linea };
    let (sitios, subidas) = escena.resolver();
    let mut hecho = Colocacion::default();
    for (k, (bloque, sitio)) in bloques.iter().zip(&sitios).enumerate() {
        let primero = &linea.clips[bloque.textos[0].0];
        let texto = primero.text.as_ref().map_or_else(|| primero.name.clone(), |t| t.content.clone());
        // Over the edge by a hair is not worth telling.
        if escena.caras(k, *sitio, &subidas) > 2.0 * TOLERANCIA {
            hecho.sin_sitio.push((bloque.ini, texto.clone()));
        }
        if sitio.dy != 0.0 || sitio.escala != 1.0 {
            hecho.movidos.push((bloque.ini, texto));
        }
    }
    let mut cambios: Vec<(usize, Clip)> = Vec::new();
    for (bloque, sitio) in bloques.iter().zip(&sitios) {
        if sitio.dy == 0.0 && sitio.escala == 1.0 {
            continue;
        }
        for (cual, _) in &bloque.textos {
            let mut clip = (*linea.clips[*cual]).clone();
            let y = clip.offset_y + 0.5;
            clip.offset_y = redondo(bloque.centro + (y - bloque.centro) * sitio.escala + sitio.dy - 0.5);
            if let Some(texto) = &mut clip.text {
                texto.font_size *= sitio.escala;
                texto.stroke_width *= sitio.escala;
                texto.tracking *= sitio.escala;
            }
            cambios.push((*cual, clip));
        }
    }
    for (foto, subida) in fotos.iter().zip(&subidas) {
        if *subida == 0.0 {
            continue;
        }
        let mut clip = (*linea.clips[foto.clip]).clone();
        hecho.fotos.push((clip.start, clip.name.clone()));
        clip.offset_y = redondo(clip.offset_y + subida);
        for llave in clip.keys.iter_mut().filter(|k| k.property == KeyProperty::OffsetY) {
            llave.value = redondo(llave.value + subida);
        }
        cambios.push((foto.clip, clip));
    }
    let linea = std::sync::Arc::make_mut(&mut project.timelines[n]);
    for (cual, clip) in cambios {
        linea.clips[cual] = std::sync::Arc::new(clip);
    }
    Ok(hecho)
}

/// How a note of a caption with no room begins, to know it again.
const NOTA: &str = "Texto sobre una cara";

/// Notes in the plan of `trabajo` the captions that found no room, in
/// place of the ones noted before.
pub fn anotar(trabajo: &Path, sin_sitio: impl Iterator<Item = (f64, String)>) -> std::io::Result<()> {
    let ruta = trabajo.join("ia").join("plan.json");
    let mut plan: Value = serde_json::from_str(&std::fs::read_to_string(&ruta)?)?;
    let antes: Vec<Value> = plan["notas"].as_array().cloned().unwrap_or_default();
    let mut notas: Vec<Value> =
        antes.iter().filter(|nota| !nota.as_str().is_some_and(|nota| nota.starts_with(NOTA))).cloned().collect();
    // One frame may repeat another's.
    for (t, texto) in sin_sitio {
        let segundos = t.max(0.0) as u32;
        let nota = json!(format!("{NOTA}, sin otro sitio libre: «{texto}» ({}:{:02})", segundos / 60, segundos % 60));
        if !notas.contains(&nota) {
            notas.push(nota);
        }
    }
    if notas == antes {
        return Ok(());
    }
    plan["notas"] = Value::Array(notas);
    std::fs::write(&ruta, serde_json::to_string_pretty(&plan)?)
}

fn redondo(valor: f64) -> f64 {
    (valor * 10_000.0).round() / 10_000.0
}

/// The captions, the ones on screen together as one. A word flashed huge
/// behind the others is not one: it is pale, and gone in half a second.
fn bloques(linea: &Timeline, cajas: &HashMap<String, Caja>) -> Vec<Bloque> {
    let mut textos: Vec<(usize, Caja)> = linea
        .clips
        .iter()
        .enumerate()
        .filter(|(_, clip)| clip.kind == ClipKind::Text)
        .filter(|(_, clip)| clip.text.as_ref().is_some_and(|t| t.opacity > 0.9))
        .filter_map(|(n, clip)| Some((n, *cajas.get(&clip.id)?)))
        .collect();
    let extremos = |n: usize| (linea.clips[n].start, linea.clips[n].start + linea.clips[n].duration);
    textos.sort_by(|a, b| extremos(a.0).0.total_cmp(&extremos(b.0).0));
    let mut bloques: Vec<Bloque> = Vec::new();
    for (n, caja) in textos {
        let (ini, fin) = extremos(n);
        match bloques.last_mut() {
            Some(bloque) if ini < bloque.fin - 0.02 => {
                bloque.textos.push((n, caja));
                bloque.fin = bloque.fin.max(fin);
                bloque.arriba = bloque.arriba.min(caja[1]);
                bloque.abajo = bloque.abajo.max(caja[1] + caja[3]);
                bloque.centro = (bloque.arriba + bloque.abajo) / 2.0;
            }
            _ => bloques.push(Bloque {
                textos: vec![(n, caja)],
                ini,
                fin,
                centro: caja[1] + caja[3] / 2.0,
                arriba: caja[1],
                abajo: caja[1] + caja[3],
                instantes: Vec::new(),
            }),
        }
    }
    bloques
}

/// A picture that fills its part of the timeline: not a drawn mark.
fn es_plano(clip: &Clip) -> bool {
    matches!(clip.kind, ClipKind::Video | ClipKind::Image) && clip.mask.is_none()
}

/// When to look between `ini` and `fin`: in every shot seen, near its ends
/// and often enough between.
fn momentos(linea: &Timeline, ini: f64, fin: f64) -> Vec<f64> {
    let mut cortes = vec![ini, fin];
    for clip in linea.clips.iter().filter(|clip| es_plano(clip)) {
        cortes.extend([clip.start, clip.start + clip.duration].into_iter().filter(|t| *t > ini && *t < fin));
    }
    cortes.sort_by(f64::total_cmp);
    let mut momentos = Vec::new();
    for par in cortes.windows(2) {
        let (a, dur) = (par[0], par[1] - par[0]);
        // A frame or less: the cuts of two lanes that do not quite agree.
        if dur < 0.05 {
            continue;
        }
        if dur < 0.5 {
            momentos.push(a + dur / 2.0);
            continue;
        }
        let cuantos = (dur / MIRAR_CADA).ceil() as usize + 1;
        momentos.extend((0..cuantos).map(|k| a + dur * (0.08 + 0.84 * k as f64 / (cuantos - 1) as f64)));
    }
    momentos
}

/// The photos that have room above and below.
fn fotos(project: &Project, linea: &Timeline, frame: (f64, f64)) -> Vec<Foto> {
    let foto = |(n, clip): (usize, &std::sync::Arc<Clip>)| {
        if clip.kind != ClipKind::Image || !matches!(clip.background, Some(Background::Blur { .. })) {
            return None;
        }
        let medio = project.media.iter().find(|m| m.id == clip.media_id)?;
        let (sw, sh) = (f64::from(medio.width?), f64::from(medio.height?));
        if sw <= 0.0 || sh <= 0.0 {
            return None;
        }
        let zoom = clip.keys.iter().filter(|k| k.property == KeyProperty::Scale).map(|k| k.value);
        let escala = zoom.fold(clip.scale, f64::max) * (frame.0 / sw).min(frame.1 / sh);
        let (ancho, alto) = (sw * escala / frame.0, sh * escala / frame.1);
        let holgura = (1.0 - alto) / 2.0 - clip.offset_y.abs();
        let caja = [0.5 + clip.offset_x - ancho / 2.0, 0.5 + clip.offset_y - alto / 2.0, ancho, alto];
        (holgura > PASO).then_some(Foto { clip: n, caja, holgura })
    };
    linea.clips.iter().enumerate().filter_map(foto).collect()
}

/// The photo seen at `t`, if it is one that can move.
fn foto_en(linea: &Timeline, fotos: &[Foto], t: f64) -> Option<usize> {
    let carril = |clip: &Clip| linea.tracks.iter().position(|track| track.id == clip.track_id);
    let encima = linea
        .clips
        .iter()
        .enumerate()
        .filter(|(_, clip)| es_plano(clip) && t >= clip.start && t < clip.start + clip.duration)
        .max_by_key(|(_, clip)| carril(clip))?;
    fotos.iter().position(|foto| foto.clip == encima.0)
}

/// How much of `b` is under `a`.
fn tapado(a: Caja, b: Caja) -> f64 {
    let ancho = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
    let alto = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
    let area = b[2] * b[3];
    if area <= 0.0 { 0.0 } else { ancho.max(0.0) * alto.max(0.0) / area }
}

struct Escena<'a> {
    bloques: &'a [Bloque],
    fotos: &'a [Foto],
    instantes: &'a [Instante],
    vertical: bool,
    linea: &'a Timeline,
}

const QUIETO: Sitio = Sitio { dy: 0.0, escala: 1.0, coste: 0.0 };

impl Escena<'_> {
    /// The box of a line of block `k` put in `sitio`.
    fn caja(&self, k: usize, caja: Caja, sitio: Sitio) -> Caja {
        let (centro, s) = (self.bloques[k].centro, sitio.escala);
        let medio = caja[0] + caja[2] / 2.0;
        [
            medio - caja[2] * s / 2.0,
            centro + (caja[1] - centro) * s + sitio.dy,
            caja[2] * s,
            caja[3] * s,
        ]
    }

    /// The lines of block `k` on screen at `t`, put in `sitio`.
    fn a_la_vista(&self, k: usize, sitio: Sitio, t: f64) -> impl Iterator<Item = Caja> + '_ {
        self.bloques[k].textos.iter().filter_map(move |(n, caja)| {
            let clip = &self.linea.clips[*n];
            (t >= clip.start && t < clip.start + clip.duration).then(|| self.caja(k, *caja, sitio))
        })
    }

    /// What block `k` in `sitio` costs over faces, the photos moved by
    /// `subidas`: as much for the worst moment as for the time it lasts.
    fn caras(&self, k: usize, sitio: Sitio, subidas: &[f64]) -> f64 {
        let instantes = &self.bloques[k].instantes;
        let (mut suma, mut peor) = (0.0, 0.0f64);
        for instante in instantes.iter().map(|n| &self.instantes[*n]) {
            let subida = instante.foto.map_or(0.0, |foto| subidas[foto]);
            let mut aqui = 0.0;
            for (cara, peso) in &instante.caras {
                let cara = [cara[0], cara[1] + subida, cara[2], cara[3]];
                let tapa: f64 = self
                    .a_la_vista(k, sitio, instante.t)
                    .map(|[x, y, w, h]| tapado([x - AIRE, y - AIRE, w + 2.0 * AIRE, h + 2.0 * AIRE], cara))
                    .sum();
                // A third of a face is its eyes or its mouth. What only
                // touches one is not worth moving, but a place that does
                // not is better.
                aqui += peso * (((tapa - ROCE).max(0.0) * 3.0).min(1.0) + tapa.min(ROCE) * 0.3);
            }
            suma += aqui;
            peor = peor.max(aqui);
        }
        CARA * (peor + suma / instantes.len().max(1) as f64) / 2.0
    }

    /// What it costs that block `k` covers a photo that could give way.
    fn sobre_foto(&self, k: usize, sitio: Sitio, subidas: &[f64], activas: &[bool]) -> f64 {
        let instantes = &self.bloques[k].instantes;
        let mut suma = 0.0;
        for instante in instantes.iter().map(|n| &self.instantes[*n]) {
            let Some(foto) = instante.foto.filter(|foto| activas[*foto]) else {
                continue;
            };
            let [x, y, w, h] = self.fotos[foto].caja;
            let caja = [x, y + subidas[foto], w, h];
            let (n, tapa) = self
                .a_la_vista(k, sitio, instante.t)
                .fold((0, 0.0), |(n, suma), texto| (n + 1, suma + tapado(caja, texto)));
            suma += tapa / f64::from(n.max(1));
        }
        FOTO * suma / instantes.len().max(1) as f64
    }

    /// How far into what the platforms write over a block goes.
    fn zona(&self, arriba: f64, abajo: f64) -> f64 {
        if !self.vertical {
            return 0.0;
        }
        let entra = |cuanto: f64, hasta: f64| (cuanto - hasta).max(0.0);
        2.0 * (entra(TAPADO_ARRIBA, arriba) + entra(abajo, 1.0 - TAPADO_ABAJO)) + 8.0 * entra(abajo, 1.0 - TAPADO_SIEMPRE)
    }

    /// The places block `k` can go to, its own first; the others cost
    /// `mover` more.
    fn sitios(&self, k: usize, mover: f64) -> Vec<Sitio> {
        let bloque = &self.bloques[k];
        let antes = self.zona(bloque.arriba, bloque.abajo);
        let mut sitios = vec![QUIETO];
        for (escala, coste) in TAMANOS {
            let medio = (bloque.abajo - bloque.arriba) / 2.0 * escala;
            for paso in -45..=45 {
                let dy = f64::from(paso) * PASO;
                let (arriba, abajo) = (bloque.centro + dy - medio, bloque.centro + dy + medio);
                if (paso == 0 && escala == 1.0) || arriba < MARGEN || abajo > 1.0 - MARGEN {
                    continue;
                }
                let zona = (self.zona(arriba, abajo) - antes).max(0.0);
                sitios.push(Sitio { dy, escala, coste: mover + coste + dy.abs() + zona });
            }
        }
        sitios
    }

    /// The best places for the captions of `serie`, one after another, and
    /// what they cost in all.
    fn encadenar(&self, serie: &[usize], sitios: &[Vec<Sitio>], subidas: &[f64], activas: &[bool]) -> (f64, Vec<Sitio>) {
        let mut hasta: Vec<f64> = Vec::new();
        let mut de_donde: Vec<Vec<usize>> = Vec::new();
        for (paso, k) in serie.iter().enumerate() {
            let mut costes = Vec::with_capacity(sitios[*k].len());
            let mut origen = Vec::with_capacity(sitios[*k].len());
            for sitio in &sitios[*k] {
                let suyo = sitio.coste
                    + self.caras(*k, *sitio, subidas)
                    + self.sobre_foto(*k, *sitio, subidas, activas);
                let (mejor, coste) = match paso {
                    0 => (0, 0.0),
                    _ => sitios[serie[paso - 1]]
                        .iter()
                        .zip(&hasta)
                        .map(|(otro, coste)| {
                            let lejos = (otro.dy - sitio.dy).abs() + (otro.escala - sitio.escala).abs();
                            coste + SALTO * (lejos / SALTO_PLENO).min(1.0) + lejos / 2.0
                        })
                        .enumerate()
                        .min_by(|a, b| a.1.total_cmp(&b.1))
                        .unwrap_or((0, 0.0)),
                };
                costes.push(suyo + coste);
                origen.push(mejor);
            }
            hasta = costes;
            de_donde.push(origen);
        }
        let Some((mut cual, total)) = hasta.iter().copied().enumerate().min_by(|a, b| a.1.total_cmp(&b.1)) else {
            return (0.0, Vec::new());
        };
        let mut elegidos = Vec::with_capacity(serie.len());
        for (k, origen) in serie.iter().zip(&de_donde).rev() {
            elegidos.push(sitios[*k][cual]);
            cual = origen[cual];
        }
        elegidos.reverse();
        (total, elegidos)
    }

    /// Where each block goes, and how far each photo moves.
    fn resolver(&self) -> (Vec<Sitio>, Vec<f64>) {
        let mut subidas = vec![0.0; self.fotos.len()];
        let mut elegidos = vec![QUIETO; self.bloques.len()];
        let mut series: Vec<Vec<usize>> = Vec::new();
        for (k, bloque) in self.bloques.iter().enumerate() {
            match series.last_mut() {
                Some(serie) if k > 0 && bloque.ini - self.bloques[k - 1].fin < SEGUIDOS => serie.push(k),
                _ => series.push(vec![k]),
            }
        }
        for serie in series {
            let malos: Vec<usize> =
                serie.iter().copied().filter(|k| self.caras(*k, QUIETO, &subidas) > TOLERANCIA).collect();
            if malos.is_empty() {
                continue;
            }
            // One that is fine moves only to go with one that is not.
            let sitios: Vec<Vec<Sitio>> = (0..self.bloques.len())
                .map(|k| match serie.contains(&k) {
                    true => self.sitios(k, if malos.contains(&k) { 0.0 } else { ARRASTRE }),
                    false => Vec::new(),
                })
                .collect();
            let mut activas = vec![false; self.fotos.len()];
            for n in malos.iter().flat_map(|k| &self.bloques[*k].instantes) {
                if let Some(foto) = self.instantes[*n].foto {
                    activas[foto] = true;
                }
            }
            // What moving the photos costs: how far they go, and what the
            // captions of other series then cover.
            let movidas = |subidas: &[f64], elegidos: &[Sitio]| -> f64 {
                let lejos: f64 = subidas.iter().map(|p| p.abs() * 0.6).sum();
                let ajenos = (0..self.bloques.len()).filter(|k| !serie.contains(k));
                lejos + ajenos.map(|k| self.caras(k, elegidos[k], subidas)).sum::<f64>()
            };
            let (coste, mut mejores) = self.encadenar(&serie, &sitios, &subidas, &activas);
            let mut total = coste + movidas(&subidas, &elegidos);
            for foto in (0..self.fotos.len()).filter(|foto| activas[*foto]) {
                let holgura = self.fotos[foto].holgura;
                let pasos = (holgura / PASO).floor() as i32;
                let mut suya = subidas[foto];
                for paso in -pasos..=pasos {
                    let mut prueba = subidas.clone();
                    prueba[foto] = f64::from(paso) * PASO;
                    let (coste, sitios) = self.encadenar(&serie, &sitios, &prueba, &activas);
                    let coste = coste + movidas(&prueba, &elegidos);
                    if coste < total - 1e-9 {
                        total = coste;
                        mejores = sitios;
                        suya = prueba[foto];
                    }
                }
                subidas[foto] = suya;
            }
            for (k, sitio) in serie.iter().zip(mejores) {
                elegidos[*k] = sitio;
            }
        }
        (elegidos, subidas)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use concat_project::model::{MediaItem, MediaKind, TextStyle, Track, VideoSettings};

    use super::*;

    fn clip(id: &str, kind: ClipKind, carril: usize, start: f64, dur: f64) -> Clip {
        Clip { track_id: format!("t{carril}"), ..Clip::blank(id, "", kind, id, start, dur) }
    }

    /// A caption 40 % of the frame wide and 5 % high, centred on `y`.
    fn texto(id: &str, y: f64, start: f64, dur: f64) -> Clip {
        let estilo = TextStyle { content: id.into(), font_size: 0.05, ..TextStyle::default() };
        Clip { offset_y: y - 0.5, text: Some(estilo), ..clip(id, ClipKind::Text, 9, start, dur) }
    }

    fn proyecto(tam: (u32, u32), clips: Vec<Clip>) -> Project {
        let video = VideoSettings { width: tam.0, height: tam.1, ..VideoSettings::default() };
        let mut project = Project::with_video(video);
        project.media.push(MediaItem {
            id: "foto".into(),
            kind: MediaKind::Image,
            width: Some(1500),
            height: Some(1000),
            ..MediaItem::default()
        });
        let linea = Arc::make_mut(&mut project.timelines[0]);
        linea.tracks = (0..10).map(|n| Track { id: format!("t{n}"), ..Track::default() }).collect();
        linea.clips = clips.into_iter().map(Arc::new).collect();
        project
    }

    fn cajas(project: &Project) -> HashMap<String, Caja> {
        let textos = project.timelines[0].clips.iter().filter(|c| c.kind == ClipKind::Text);
        textos.map(|c| (c.id.clone(), [0.3, c.offset_y + 0.5 - 0.025, 0.4, 0.05])).collect()
    }

    /// Places the captions with `caras` seen at each second.
    fn con(project: &mut Project, caras: impl Fn(f64) -> Vec<Caja>) -> Colocacion {
        let cajas = cajas(project);
        colocar(project, 0, &cajas, &mut |segundos| Ok(segundos.iter().map(|t| caras(*t)).collect())).unwrap()
    }

    fn y(project: &Project, id: &str) -> f64 {
        project.timelines[0].clips.iter().find(|c| c.id == id).unwrap().offset_y + 0.5
    }

    fn tapa(project: &Project, id: &str, cara: Caja) -> f64 {
        tapado(cajas(project)[id], cara)
    }

    const VERTICAL: (u32, u32) = (1080, 1920);
    const CARA_AL_CENTRO: Caja = [0.35, 0.5, 0.3, 0.2];

    #[test]
    fn a_caption_that_covers_no_face_stays_where_it_was() {
        let mut project = proyecto(VERTICAL, vec![clip("v", ClipKind::Video, 0, 0.0, 4.0), texto("a", 0.6, 0.5, 2.0)]);
        let antes = project.clone();
        assert_eq!(con(&mut project, |_| vec![[0.35, 0.1, 0.3, 0.2]]), Colocacion::default());
        assert_eq!(project, antes);
    }

    #[test]
    fn a_caption_over_a_face_goes_to_the_nearest_free_place() {
        let mut project = proyecto(VERTICAL, vec![clip("v", ClipKind::Video, 0, 0.0, 4.0), texto("a", 0.55, 0.5, 2.0)]);
        let hecho = con(&mut project, |_| vec![CARA_AL_CENTRO]);
        assert_eq!(hecho.movidos, [(0.5, "a".to_owned())]);
        assert!(hecho.sin_sitio.is_empty());
        assert_eq!(tapa(&project, "a", CARA_AL_CENTRO), 0.0);
        // Above, 0.08 away; below, the platforms write.
        assert!((0.42..0.5).contains(&y(&project, "a")), "{}", y(&project, "a"));
    }

    #[test]
    fn a_caption_that_only_touches_a_chin_stays() {
        let mut project = proyecto(VERTICAL, vec![clip("v", ClipKind::Video, 0, 0.0, 4.0), texto("a", 0.6, 0.5, 2.0)]);
        assert_eq!(con(&mut project, |_| vec![[0.35, 0.39, 0.3, 0.2]]), Colocacion::default());
    }

    #[test]
    fn a_face_seen_only_after_a_cut_counts_too() {
        let clips = vec![
            clip("v", ClipKind::Video, 0, 0.0, 1.8),
            clip("w", ClipKind::Video, 0, 1.8, 3.0),
            texto("a", 0.6, 0.5, 2.0),
        ];
        let mut project = proyecto(VERTICAL, clips);
        con(&mut project, |t| if t > 1.8 { vec![CARA_AL_CENTRO] } else { vec![] });
        assert_eq!(tapa(&project, "a", CARA_AL_CENTRO), 0.0);
    }

    #[test]
    fn lines_that_pile_up_move_as_one() {
        let clips = vec![
            clip("v", ClipKind::Video, 0, 0.0, 6.0),
            texto("a", 0.67, 0.5, 4.0),
            texto("b", 0.6, 1.5, 3.0),
            texto("c", 0.53, 2.5, 2.0),
        ];
        let mut project = proyecto(VERTICAL, clips);
        let cara = [0.4, 0.5, 0.2, 0.08];
        con(&mut project, |_| vec![cara]);
        for id in ["a", "b", "c"] {
            assert_eq!(tapa(&project, id, cara), 0.0, "{id}");
        }
        assert!((y(&project, "a") - y(&project, "b") - 0.07).abs() < 1e-3);
        assert!((y(&project, "b") - y(&project, "c") - 0.07).abs() < 1e-3);
    }

    #[test]
    fn a_photo_over_its_blur_gives_way_before_the_caption() {
        let mut foto = clip("foto", ClipKind::Image, 2, 0.0, 4.0);
        foto.media_id = "foto".into();
        foto.background = Some(Background::Blur { amount: 0.5 });
        let mut project = proyecto(VERTICAL, vec![foto, texto("a", 0.6, 0.5, 2.0)]);
        // The photo is seen from 0.31 to 0.69.
        let cara = [0.45, 0.56, 0.08, 0.06];
        let hecho = con(&mut project, |_| vec![cara]);
        assert_eq!((hecho.fotos.len(), hecho.movidos.len(), hecho.sin_sitio.len()), (1, 0, 0));
        let subida = project.timelines[0].clips[0].offset_y;
        assert!((-0.32..-0.05).contains(&subida), "{subida}");
        assert_eq!(tapa(&project, "a", [cara[0], cara[1] + subida, cara[2], cara[3]]), 0.0);
    }

    #[test]
    fn captions_in_a_row_do_not_jump_back_and_forth() {
        let mut clips = vec![clip("v", ClipKind::Video, 0, 0.0, 8.0)];
        clips.extend((0..6).map(|n| texto(&format!("s{n}"), 0.6, f64::from(n), 1.0)));
        let mut project = proyecto(VERTICAL, clips);
        // The face goes in and out from one caption to the next.
        con(&mut project, |t| if (t as i32) % 2 == 1 { vec![CARA_AL_CENTRO] } else { vec![] });
        let alturas: Vec<f64> = (1..6).map(|n| y(&project, &format!("s{n}"))).collect();
        assert!(alturas.iter().all(|a| (a - alturas[0]).abs() < 1e-6), "{alturas:?}");
        assert_eq!(tapa(&project, "s1", CARA_AL_CENTRO), 0.0);
    }

    #[test]
    fn the_captions_after_one_that_moves_stay() {
        let mut clips = vec![clip("v", ClipKind::Video, 0, 0.0, 12.0)];
        clips.extend((0..12).map(|n| texto(&format!("s{n}"), 0.6, f64::from(n), 1.0)));
        let mut project = proyecto(VERTICAL, clips);
        let hecho = con(&mut project, |t| if t < 1.0 { vec![CARA_AL_CENTRO] } else { vec![] });
        assert_eq!(hecho.movidos, [(0.0, "s0".to_owned())]);
    }

    #[test]
    fn the_back_of_a_crowd_moves_nothing() {
        let mut project = proyecto((1920, 1080), vec![clip("v", ClipKind::Video, 0, 0.0, 4.0), texto("a", 0.8, 0.5, 2.0)]);
        let hecho = con(&mut project, |_| (0..9).map(|n| [0.3 + 0.04 * f64::from(n), 0.79, 0.014, 0.025]).collect());
        assert_eq!(hecho, Colocacion::default());
    }

    #[test]
    fn with_no_room_it_is_said() {
        let mut project = proyecto(VERTICAL, vec![clip("v", ClipKind::Video, 0, 0.0, 4.0), texto("a", 0.6, 0.5, 2.0)]);
        let hecho = con(&mut project, |_| (0..10).map(|n| [0.3, 0.1 * f64::from(n), 0.4, 0.1]).collect());
        assert_eq!(hecho.sin_sitio, [(0.5, "a".to_owned())]);
    }

    #[test]
    fn a_caption_with_no_room_is_noted_once() {
        let trabajo = std::env::temp_dir().join(format!("komunta-colocacion-{}", std::process::id()));
        std::fs::create_dir_all(trabajo.join("ia")).unwrap();
        let ruta = trabajo.join("ia").join("plan.json");
        std::fs::write(&ruta, r#"{"notas": ["otra"], "tomas": []}"#).unwrap();
        let notas = || -> Vec<String> {
            let plan: Value = serde_json::from_str(&std::fs::read_to_string(&ruta).unwrap()).unwrap();
            serde_json::from_value(plan["notas"].clone()).unwrap()
        };
        for _ in 0..2 {
            anotar(&trabajo, [(65.0, "Kaixo".to_owned()), (65.0, "Kaixo".to_owned())].into_iter()).unwrap();
            assert_eq!(notas(), ["otra", "Texto sobre una cara, sin otro sitio libre: «Kaixo» (1:05)"]);
        }
        anotar(&trabajo, std::iter::empty()).unwrap();
        assert_eq!(notas(), ["otra"]);
        let _ = std::fs::remove_dir_all(&trabajo);
    }

    #[test]
    fn a_failed_look_changes_nothing() {
        let mut project = proyecto(VERTICAL, vec![texto("a", 0.6, 0.5, 2.0)]);
        let (antes, cajas) = (project.clone(), cajas(&project));
        assert!(colocar(&mut project, 0, &cajas, &mut |_| Err("no".into())).is_err());
        assert!(colocar(&mut project, 0, &cajas, &mut |_| Ok(vec![])).is_err());
        assert_eq!(project, antes);
    }
}
