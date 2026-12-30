//! A [`Linea`] laid out as an editable project. Lanes, bottom first: the
//! voice line (and the closing card), the warm flare, B-roll, hand-drawn
//! marks, captions (as many lanes as piled lines need), the emphasis
//! flashes and the music. Every piece stays a plain clip, so the editor
//! can move, trim and restyle all of it.
//!
//! Each frame the recipe asks for (portrait, 16:9, 1:1) is a timeline of
//! its own in the same project, sharing the bin.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use concat_project::Project;
use concat_project::model::{
    AppliedFilter, Background, Clip, ClipKey, ClipKind, ClipMask, CustomFont, Framing, KeyEase,
    KeyProperty, MaskShape, MediaItem, MediaKind, TextAlign, TextStyle, Timeline, Track,
    VideoSettings, framing_scale,
};

use crate::Error;
use crate::entrada::{Analisis, Nivel, Trabajo};
use crate::garabatos;
use crate::kit::{EstiloTexto, Kit};
use crate::linea::{Linea, Sub, Trozo};
use crate::receta::Encuadre;
use crate::sondeo::Sondeo;

/// A frame the montage is made in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Formato {
    /// "vertical", "16x9" or "1x1".
    pub nombre: String,
    /// Pixels.
    pub ancho: u32,
    /// Pixels.
    pub alto: u32,
}

impl Formato {
    /// One of the three frames by name, at full HD.
    pub fn de(nombre: &str) -> Option<Formato> {
        let (ancho, alto) = match nombre {
            "vertical" => (1080, 1920),
            "16x9" => (1920, 1080),
            "1x1" => (1080, 1080),
            _ => return None,
        };
        Some(Formato {
            nombre: nombre.to_owned(),
            ancho,
            alto,
        })
    }

    /// Wider than tall, or square.
    pub fn horizontal(&self) -> bool {
        self.ancho >= self.alto
    }

    fn titulo(&self) -> &str {
        match self.nombre.as_str() {
            "vertical" => "Vertical",
            "16x9" => "16:9",
            "1x1" => "1:1",
            otro => otro,
        }
    }
}

/// How the project is made.
#[derive(Clone, Debug)]
pub struct Opciones {
    /// The frames, the main one first; each becomes a timeline.
    pub formatos: Vec<Formato>,
    /// Frames per second.
    pub fps: u32,
    /// Brand kit.
    pub kit: Kit,
    /// The project folder; drawn marks go in its `montaje/` folder.
    pub carpeta: PathBuf,
    /// How a kit file (card, flare, music) is probed.
    pub sondear: fn(&Path) -> Option<Sondeo>,
    /// Emphasised captions flash one word huge before they show.
    pub gigante: bool,
    /// How shots of another shape fill the frame.
    pub encuadre: Encuadre,
}

/// The B&W look the engine's "bn" effect was: black and white with
/// contrast.
const EFECTO_BN: &str = "concat.high-contrast-mono";
/// How far the music drops under the voice.
const DUCKING: f64 = 0.35;

/// The loudness the voice is brought to, in LUFS: what the platforms play at.
const OBJETIVO_LUFS: f64 = -14.0;
/// However high the takes' peaks, the voice does not go under this.
const OBJETIVO_MINIMO: f64 = -18.0;
/// What is left free above the highest peak, in dB: nothing limits the
/// export's mix.
const MARGEN_PICO: f64 = -1.5;
/// The most a take is raised, or lowered, in dB.
const GANANCIA_MAX: f64 = 12.0;

/// Seconds the sound of a cut takes to come and go, so it does not click.
const MICROFUNDIDO: f64 = 0.025;

/// How much of a still a second of its slow zoom takes in...
const ZOOM_POR_SEGUNDO: f64 = 0.025;
/// ...never less than this, or it would look still...
const ZOOM_MINIMO: f64 = 0.04;
/// ...nor more, or it would look rushed.
const ZOOM_MAXIMO: f64 = 0.12;

/// Seconds a turn of the music and the next one sound together.
const UNION: f64 = 0.5;
/// How long each of the two takes to go and to come: with both halfway
/// down where they cross, the music is as loud there as anywhere else.
const FUNDIDO_UNION: f64 = UNION * std::f64::consts::FRAC_1_SQRT_2;
/// Music shorter than this is a jingle, not a track to repeat.
const MUSICA_MINIMA: f64 = 4.0;
/// The last turn of the music is not shorter than this: its beginning would
/// run into its end.
const VUELTA_MINIMA: f64 = 3.0;

/// Lanes, bottom first. Captions take as many lanes as overlap needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Capa {
    Voz,
    Destello,
    Recursos,
    Garabatos,
    Texto(usize),
    Gigante,
    /// Two when the music repeats: each turn comes in over the last.
    Musica(usize),
}

/// Ids the way the editor mints them: one counter shared by every prefix.
struct Ids(u64);

impl Ids {
    fn next(&mut self, prefijo: &str) -> String {
        self.0 += 1;
        format!("{prefijo}{}", self.0)
    }
}

/// The bin: every file the timelines use, once, keyed by path, with its
/// picture size.
#[derive(Default)]
struct Bin {
    media: Vec<MediaItem>,
    por_ruta: HashMap<String, (String, (f64, f64))>,
}

impl Bin {
    /// A file from the job's inventory, by its inventory id.
    fn del_trabajo(
        &mut self,
        ids: &mut Ids,
        trabajo: &Trabajo,
        id: &str,
        ruta: &str,
    ) -> (String, (f64, f64)) {
        let inv = &trabajo.inventario;
        self.agregar(ids, ruta, |item| {
            if let Some(v) = inv.videos.iter().find(|v| v.id == id) {
                item.kind = MediaKind::Video;
                item.duration = Some(v.duracion);
                item.width = Some(v.ancho);
                item.height = Some(v.alto);
                item.frame_rate = Some(v.fps);
                item.frame_rate_fraction = Some(fraccion(v.fps));
                item.has_audio = v.audio.unwrap_or(true);
            } else if let Some(i) = inv.imagenes.iter().find(|i| i.id == id) {
                item.kind = MediaKind::Image;
                item.width = Some(i.ancho);
                item.height = Some(i.alto);
            } else {
                item.kind = MediaKind::Audio;
                item.has_audio = true;
                item.duration = inv
                    .audios
                    .iter()
                    .find(|a| a.id == id)
                    .and_then(|a| a.duracion)
                    .or_else(|| {
                        let audio = trabajo.analisis.audios.iter().find(|a| a.id == id)?;
                        audio.duracion
                    });
            }
        })
    }

    /// A file from outside the inventory (kit card, flare, music, drawn
    /// mark), described by its probe.
    fn de_archivo(
        &mut self,
        ids: &mut Ids,
        ruta: &Path,
        kind: MediaKind,
        sondeo: Sondeo,
    ) -> (String, (f64, f64)) {
        self.agregar(ids, &ruta.to_string_lossy(), |item| {
            item.kind = kind;
            if kind != MediaKind::Image {
                item.duration = Some(sondeo.duracion);
            }
            if kind != MediaKind::Audio {
                item.width = Some(sondeo.ancho);
                item.height = Some(sondeo.alto);
            }
            if kind == MediaKind::Video {
                item.frame_rate = Some(sondeo.fps);
                item.frame_rate_fraction = Some(fraccion(sondeo.fps));
            }
            item.has_audio = sondeo.audio || kind == MediaKind::Audio;
        })
    }

    fn agregar(
        &mut self,
        ids: &mut Ids,
        ruta: &str,
        describir: impl FnOnce(&mut MediaItem),
    ) -> (String, (f64, f64)) {
        if let Some(hecho) = self.por_ruta.get(ruta) {
            return hecho.clone();
        }
        let nombre = Path::new(ruta)
            .file_name()
            .map_or_else(|| ruta.to_owned(), |n| n.to_string_lossy().into_owned());
        let mut item = MediaItem {
            id: ids.next("m"),
            path: ruta.to_owned(),
            name: nombre,
            ..MediaItem::default()
        };
        describir(&mut item);
        let tam = (
            f64::from(item.width.unwrap_or(0)),
            f64::from(item.height.unwrap_or(0)),
        );
        let hecho = (item.id.clone(), tam);
        self.media.push(item);
        self.por_ruta.insert(ruta.to_owned(), hecho.clone());
        hecho
    }

    fn duracion(&self, media_id: &str) -> Option<f64> {
        self.media.iter().find(|m| m.id == media_id)?.duration
    }
}

/// Lays a timeline out as a project: one timeline per frame, the first
/// active.
pub fn construir_proyecto(
    trabajo: &Trabajo,
    linea: &Linea,
    opciones: &Opciones,
) -> Result<Project, Error> {
    let vertical = Formato::de("vertical").expect("a known frame");
    let formatos = if opciones.formatos.is_empty() {
        vec![vertical]
    } else {
        opciones.formatos.clone()
    };
    let mut project = Project::with_video(video(&formatos[0], opciones.fps));
    let mut ids = Ids(0);
    let mut bin = Bin::default();
    let mut timelines = Vec::new();
    for (n, formato) in formatos.iter().enumerate() {
        let id = if n == 0 {
            "TL1".to_owned()
        } else {
            ids.next("tl")
        };
        let timeline = linea_de_tiempo(trabajo, linea, opciones, formato, id, &mut bin, &mut ids)?;
        timelines.push(Arc::new(timeline));
    }
    project.active_timeline_id = timelines[0].id.clone();
    project.timelines = timelines;
    project.media = bin.media;
    let t = &opciones.kit.texto;
    let mut fuentes: Vec<CustomFont> = Vec::new();
    for estilo in [&t.normal, &t.enfasis, &t.clave, &t.gigante] {
        if let Some(archivo) = &estilo.archivo {
            let path = archivo.to_string_lossy().into_owned();
            if !fuentes.iter().any(|f| f.path == path) {
                fuentes.push(CustomFont {
                    family: estilo.familia.clone(),
                    path,
                });
            }
        }
    }
    project.fonts = fuentes;
    Ok(project)
}

fn video(formato: &Formato, fps: u32) -> VideoSettings {
    VideoSettings {
        width: formato.ancho,
        height: formato.alto,
        rate_num: i64::from(fps),
        rate_den: 1,
        ..VideoSettings::default()
    }
}

/// The lowest a line of a pile is centred in a portrait frame.
const PILA_HASTA: f64 = 0.77;

/// Caption heights as fractions of the frame, for a portrait frame (and
/// for a landscape or square one), from the engine's `POSICIONES`; but for
/// the portrait "auto", which is the lower third: the engine's 0.60 was in
/// the middle of whoever speaks.
fn posicion(nombre: &str, vertical: bool) -> f64 {
    let (arriba, centro, abajo, auto) = if vertical {
        (0.20, 0.50, 0.78, 0.74)
    } else {
        (0.14, 0.50, 0.86, 0.80)
    };
    match nombre {
        "arriba" => arriba,
        "centro" => centro,
        "abajo" => abajo,
        _ => auto,
    }
}

/// Where a pile of `total` lines is centred, to be at `y` if its lowest
/// line stays off where the platforms write the name and the description.
fn centro_de_pila(y: f64, total: usize, alto_linea: f64) -> f64 {
    y.min(PILA_HASTA - (total as f64 - 1.0) / 2.0 * alto_linea)
}

/// One frame's timeline.
fn linea_de_tiempo(
    trabajo: &Trabajo,
    linea: &Linea,
    opciones: &Opciones,
    formato: &Formato,
    id: String,
    bin: &mut Bin,
    ids: &mut Ids,
) -> Result<Timeline, Error> {
    let frame = (f64::from(formato.ancho), f64::from(formato.alto));
    let (w, h) = frame;
    let vertical = formato.alto > formato.ancho;
    // Kit sizes are for 720x1280; other frames scale them as the engine does.
    let escala = (w / 720.0).min(h / 800.0);
    let kit = &opciones.kit;
    let mut clips: Vec<(Capa, Clip)> = Vec::new();

    let centro = |id: &str| -> Option<(f64, f64)> {
        let analisis = &trabajo.analisis;
        if let Some(e) = analisis
            .clips
            .iter()
            .find(|c| c.id == id)
            .and_then(|c| c.encuadre)
        {
            return Some((e.cx, e.cy));
        }
        analisis
            .imagenes
            .iter()
            .find(|i| i.id == id)
            .and_then(|i| {
                i.caras
                    .iter()
                    .max_by(|a, b| (a[2] * a[3]).total_cmp(&(b[2] * b[3])))
            })
            .map(|[x, y, cw, ch]| (x + cw / 2.0, y + ch / 2.0))
    };
    let efectos = |efecto: &Option<String>| -> Vec<AppliedFilter> {
        match efecto.as_deref() {
            Some("bn") => vec![AppliedFilter {
                id: EFECTO_BN.to_owned(),
                params: BTreeMap::new(),
                enabled: true,
                keys: BTreeMap::new(),
            }],
            _ => Vec::new(),
        }
    };

    // The stills, by their place in `clips`, with what frames them.
    let mut fotos: Vec<(usize, (f64, f64), Option<(f64, f64)>)> = Vec::new();

    // The voice line.
    let volumenes = volumenes(&trabajo.analisis, linea);
    for (n, trozo) in linea.trozos.iter().enumerate() {
        let (media_id, tam) = bin.del_trabajo(ids, trabajo, &trozo.clip, &trozo.ruta);
        let kind = if trozo.imagen {
            ClipKind::Image
        } else {
            ClipKind::Video
        };
        let mut clip = Clip::blank(
            ids.next("c"),
            "",
            kind,
            &trozo.clip,
            trozo.t,
            trozo.fin - trozo.ini,
        );
        clip.media_id = media_id;
        if !trozo.imagen {
            clip.source_start = trozo.ini;
        }
        if trozo.plano {
            match trozo.audio.as_deref() {
                Some("ambiente") => clip.volume = 0.35,
                _ => clip.muted = Some(true),
            }
        } else if !trozo.imagen {
            clip.volume = volumenes.get(trozo.clip.as_str()).copied().unwrap_or(1.0);
            let fundido = MICROFUNDIDO.min(clip.duration / 4.0);
            let sigue = |antes: Option<&Trozo>, despues: Option<&Trozo>| {
                antes.zip(despues).is_some_and(|(a, b)| {
                    a.clip == b.clip && (b.ini - a.fin).abs() < 1e-3 && (b.t - (a.t + a.fin - a.ini)).abs() < 1e-3
                })
            };
            let anterior = n.checked_sub(1).and_then(|n| linea.trozos.get(n));
            if !sigue(anterior, Some(trozo)) {
                clip.fade_in = fundido;
            }
            if !sigue(Some(trozo), linea.trozos.get(n + 1)) {
                clip.fade_out = fundido;
            }
        }
        clip.video_effects = efectos(&trozo.efecto);
        encuadrar(&mut clip, tam, centro(&trozo.clip), frame, opciones.encuadre, trozo.imagen);
        if trozo.imagen {
            fotos.push((clips.len(), tam, centro(&trozo.clip)));
        }
        clips.push((Capa::Voz, clip));
    }

    // The closing card, after the voice.
    if let Some(ruta) = kit.cierre(&formato.nombre)
        && let Some(mut clip) = tarjeta(ruta, "Cierre", opciones, frame, bin, ids)
    {
        clip.start = linea.duracion_voz;
        clips.push((Capa::Voz, clip));
    }

    // The warm flare over the speaker (not over shots), never over a video
    // that is only captioned: it goes as it was filmed.
    if !trabajo.plan.entero()
        && kit.destello > 0.0
        && let Some(ruta) = &kit.destello_video
        && let Some(sondeo) = (opciones.sondear)(ruta)
        && sondeo.duracion > 0.5
    {
        let (media_id, tam) = bin.de_archivo(ids, ruta, MediaKind::Video, sondeo);
        for (a, b) in tramos_de_voz(linea, 0.0) {
            // The flare loops: cut it into pieces that keep its phase.
            let mut t = a;
            while b - t > 0.04 {
                let dentro = t % sondeo.duracion;
                let largo = (sondeo.duracion - dentro).min(b - t);
                let mut clip =
                    Clip::blank(ids.next("c"), "", ClipKind::Video, "Destello", t, largo);
                clip.media_id = media_id.clone();
                clip.source_start = dentro;
                clip.blend = "screen".to_owned();
                clip.opacity = kit.destello.clamp(0.0, 1.0);
                clip.muted = Some(true);
                encuadrar(&mut clip, tam, None, frame, opciones.encuadre, false);
                clips.push((Capa::Destello, clip));
                t += largo;
            }
        }
    }

    // B-roll, and the marks drawn over it.
    let carpeta_garabatos = opciones.carpeta.join("montaje").join("garabatos");
    for recurso in &linea.recursos {
        let (media_id, tam) = bin.del_trabajo(ids, trabajo, &recurso.clip, &recurso.ruta);
        let kind = if recurso.imagen {
            ClipKind::Image
        } else {
            ClipKind::Video
        };
        let mut clip = Clip::blank(
            ids.next("c"),
            "",
            kind,
            &recurso.clip,
            recurso.t,
            recurso.dur,
        );
        clip.media_id = media_id;
        if !recurso.imagen {
            clip.source_start = recurso.desde;
            clip.muted = Some(true);
        }
        clip.video_effects = efectos(&recurso.efecto);
        encuadrar(&mut clip, tam, centro(&recurso.clip), frame, opciones.encuadre, recurso.imagen);
        if recurso.imagen {
            fotos.push((clips.len(), tam, centro(&recurso.clip)));
        }
        clips.push((Capa::Recursos, clip));

        if let Some(forma) = &recurso.garabato
            && let Some(dibujo) = garabatos::dibujar(
                forma,
                escala as f32,
                (14.0 * escala) as f32,
                &carpeta_garabatos,
            )?
        {
            let sondeo = Sondeo {
                ancho: dibujo.ancho,
                alto: dibujo.alto,
                ..Sondeo::default()
            };
            let (media_id, _) = bin.de_archivo(ids, &dibujo.ruta, MediaKind::Image, sondeo);
            let marca = garabato(
                ids.next("c"),
                media_id,
                &dibujo,
                recurso.t,
                recurso.dur,
                recurso.garabato_pos,
                frame,
            );
            clips.push((Capa::Garabatos, marca));
        }
    }

    // A slow zoom over every still: in, then out, then in, as they play.
    fotos.sort_by(|a, b| clips[a.0].1.start.total_cmp(&clips[b.0].1.start));
    for (n, (sitio, tam, centro)) in fotos.into_iter().enumerate() {
        zoom_lento(&mut clips[sitio].1, tam, centro, frame, n % 2 == 0);
    }

    // Captions, piled lines included.
    let estilo_de = |estilo: &EstiloTexto, contenido: &str| {
        TextStyle {
            content: if estilo.mayusculas {
                contenido.to_uppercase()
            } else {
                contenido.to_owned()
            },
            font_family: format!("\"{}\"", estilo.familia),
            // ASS sizes a font by ascent plus descent, about 1.2 em for the
            // kit faces; the editor sizes it by the em.
            font_size: estilo.tam * escala / 1.2 / h,
            font_weight: estilo.peso,
            color: kit.texto.color.clone(),
            align: TextAlign::Center,
            stroke_width: estilo.borde * escala / h,
            stroke_color: kit.texto.borde.clone(),
            shadow: estilo.borde > 0.0,
            max_width: (1.0 - 2.0 * estilo.margen).clamp(0.0, 1.0),
            tracking: estilo.espaciado / h,
            ..TextStyle::default()
        }
        .tidy()
    };
    let pilas = pilas(&linea.subtitulos);
    let mut textos: Vec<Clip> = Vec::new();
    for (n, sub) in linea.subtitulos.iter().enumerate() {
        let texto = sub.texto.trim();
        let mut y = posicion(&sub.posicion, vertical);
        let mut fin = sub.fin;
        if let Some((j, total, ultimo)) = pilas.get(&n).copied() {
            let alto_linea = if sub.estilo == "clave" { 92.0 } else { 62.0 } * escala / h;
            let mut desplazamiento = j as f64 - (total as f64 - 1.0) / 2.0;
            if sub.apilar_arriba {
                desplazamiento = -desplazamiento;
            }
            if vertical && sub.posicion == "auto" {
                y = centro_de_pila(y, total, alto_linea);
            }
            y += desplazamiento * alto_linea;
            fin = linea.subtitulos[ultimo].fin;
        }
        // Word by word, each is already on its own: no flash, no fades.
        let sueltas = sub.apariciones();
        let gigante = opciones.gigante && sub.estilo == "enfasis" && sueltas.is_empty();
        let (estilo, inicio) = match sub.estilo.as_str() {
            "enfasis" if gigante => (&kit.texto.enfasis, sub.ini + sub.retraso()),
            "enfasis" => (&kit.texto.enfasis, sub.ini),
            "clave" => (&kit.texto.clave, sub.ini),
            _ => (&kit.texto.normal, sub.ini),
        };
        if gigante {
            // One word large and pale in the middle, shrinking as it fades:
            // the plan's, or the longest; small enough to fit the frame.
            let palabra = palabra_gigante(sub);
            let mut destello =
                Clip::blank(ids.next("c"), "", ClipKind::Text, &palabra, sub.ini, 0.55);
            let mut grande = estilo_de(&kit.texto.gigante, &palabra);
            grande.font_size = grande.font_size.min(cabe(&palabra, frame));
            grande.opacity = f64::from(0xff - 0x70) / 255.0;
            grande.shadow = false;
            // One line: a word does not wrap.
            grande.max_width = 100.0;
            destello.text = Some(grande);
            destello.fade_out = 0.12;
            destello.keys = vec![
                llave(KeyProperty::Scale, 0.0, 1.35),
                llave(KeyProperty::Scale, 1.0, 1.0),
            ];
            clips.push((Capa::Gigante, destello));
        }
        let enteras = sueltas.is_empty();
        let vistas = if enteras {
            vec![(inicio, fin, texto.to_owned())]
        } else {
            sueltas
        };
        for (inicio, fin, texto) in vistas {
            let mut clip = Clip::blank(
                ids.next("c"),
                "",
                ClipKind::Text,
                texto.as_str(),
                inicio,
                fin - inicio,
            );
            clip.offset_y = y - 0.5;
            clip.text = Some(estilo_de(estilo, &texto));
            if enteras && sub.estilo == "enfasis" {
                clip.fade_in = 0.08;
                clip.fade_out = 0.08;
            }
            textos.push(clip);
        }
    }
    for (carril, clip) in carriles(textos) {
        clips.push((Capa::Texto(carril), clip));
    }

    // Music, dropping under the voice, and again from its start when it is
    // shorter than the montage.
    if let Some(musica) = &linea.musica {
        let del_kit = musica.clip == "musica_kit";
        let ruta = if del_kit {
            kit.musica
                .as_ref()
                .map(|r| r.to_string_lossy().into_owned())
        } else {
            musica.ruta.clone()
        };
        if let Some(ruta) = ruta {
            let (media_id, _) = if del_kit {
                let sondeo = (opciones.sondear)(Path::new(&ruta)).unwrap_or_default();
                bin.de_archivo(ids, Path::new(&ruta), MediaKind::Audio, sondeo)
            } else {
                bin.del_trabajo(ids, trabajo, &musica.clip, &ruta)
            };
            let total = bin
                .duracion(&media_id)
                .filter(|d| *d > 0.0)
                .unwrap_or(f64::INFINITY);
            let pulsos = trabajo
                .analisis
                .audios
                .iter()
                .find(|a| a.id == musica.clip)
                .map(|a| a.pulsos.as_slice())
                .unwrap_or_default();
            let vueltas = vueltas(linea.duracion_voz, total, musica.desde_seg, pulsos);
            let voz = tramos_de_voz(linea, 0.45);
            let mut pistas_musica: Vec<Clip> = Vec::new();
            for (n, vuelta) in vueltas.iter().enumerate() {
                let mut clip = Clip::blank(
                    ids.next("c"),
                    "",
                    ClipKind::Audio,
                    &musica.clip,
                    vuelta.t,
                    vuelta.dur,
                );
                clip.media_id = media_id.clone();
                clip.source_start = vuelta.desde;
                clip.volume = musica.volumen;
                clip.fade_in = if n == 0 { 0.6 } else { FUNDIDO_UNION };
                clip.fade_out = if n + 1 == vueltas.len() { 1.2 } else { FUNDIDO_UNION };
                let aqui: Vec<(f64, f64)> =
                    voz.iter().map(|(a, b)| (a - vuelta.t, b - vuelta.t)).collect();
                clip.keys = ducking(&aqui, musica.volumen, vuelta.dur);
                pistas_musica.push(clip);
            }
            for (carril, clip) in carriles(pistas_musica) {
                clips.push((Capa::Musica(carril), clip));
            }
        }
    }

    // The opening card before the first word: everything after it moves
    // on by its length.
    if let Some(ruta) = kit.apertura(&formato.nombre)
        && let Some(mut clip) = tarjeta(ruta, "Apertura", opciones, frame, bin, ids)
    {
        for (_, otro) in &mut clips {
            otro.start += clip.duration;
        }
        if kit.fundido {
            let salida = (FUNDIDO / clip.duration).min(0.3);
            clip.keys.push(llave(KeyProperty::Opacity, 1.0 - salida, 1.0));
            clip.keys.push(llave(KeyProperty::Opacity, 1.0, 0.0));
        }
        clips.push((Capa::Voz, clip));
    }

    // Lanes: only the ones used, in order, and always the voice.
    let mut capas: Vec<Capa> = clips.iter().map(|(c, _)| *c).collect();
    capas.push(Capa::Voz);
    capas.sort();
    capas.dedup();
    let pistas: HashMap<Capa, String> = capas.iter().map(|c| (*c, ids.next("t"))).collect();
    let tracks = capas
        .iter()
        .map(|c| Track {
            id: pistas[c].clone(),
            ..Track::default()
        })
        .collect();
    let clips = clips
        .into_iter()
        .map(|(capa, mut clip)| {
            clip.track_id = pistas[&capa].clone();
            Arc::new(clip)
        })
        .collect();
    Ok(Timeline {
        id,
        name: format!("Montaje · {}", formato.titulo()),
        video: video(formato, opciones.fps),
        background: Background::None,
        tracks,
        clips,
        extra: Default::default(),
    })
}

/// Seconds a kit card takes to fade in from black, or out.
const FUNDIDO: f64 = 0.4;

/// A kit card, opening or closing, as a clip at the start of the timeline:
/// a video for as long as it runs, with its sound; a picture for the kit's
/// seconds. Fitted to the frame; fading in from black when the kit fades.
/// None when the file cannot be read.
fn tarjeta(
    ruta: &Path,
    nombre: &str,
    opciones: &Opciones,
    frame: (f64, f64),
    bin: &mut Bin,
    ids: &mut Ids,
) -> Option<Clip> {
    let kit = &opciones.kit;
    let imagen = crate::kit::es_imagen(ruta);
    let sondeo = (opciones.sondear)(ruta);
    let (kind, media, sondeo, duracion) = if imagen {
        // A picture the probe cannot size fills the frame.
        let sondeo = sondeo.filter(|s| s.ancho > 0 && s.alto > 0).unwrap_or(Sondeo {
            ancho: frame.0 as u32,
            alto: frame.1 as u32,
            ..Sondeo::default()
        });
        (ClipKind::Image, MediaKind::Image, sondeo, kit.duracion_imagen)
    } else {
        let sondeo = sondeo.filter(|s| s.duracion > 0.0)?;
        let duracion = sondeo.duracion;
        (ClipKind::Video, MediaKind::Video, sondeo, duracion)
    };
    let (media_id, tam) = bin.de_archivo(ids, ruta, media, sondeo);
    let mut clip = Clip::blank(ids.next("c"), "", kind, nombre, 0.0, duracion);
    clip.media_id = media_id;
    // A card is shown whole: its picture is the brand's.
    encuadrar(&mut clip, tam, None, frame, Encuadre::FondoBorroso, false);
    if kit.fundido {
        let entrada = (FUNDIDO / duracion).min(0.3);
        clip.keys = vec![
            llave(KeyProperty::Opacity, 0.0, 0.0),
            llave(KeyProperty::Opacity, entrada, 1.0),
        ];
    }
    Some(clip)
}

/// The word an emphasised caption flashes: the one the plan chose when it
/// is there, else the caption's longest.
fn palabra_gigante(sub: &Sub) -> String {
    let limpia = |p: &str| {
        p.trim_matches(|c: char| !c.is_alphanumeric())
            .to_owned()
    };
    if let Some(elegida) = sub.destello.as_deref().map(limpia).filter(|p| !p.is_empty()) {
        return elegida;
    }
    sub.texto
        .split_whitespace()
        .map(limpia)
        .max_by_key(|p| p.chars().count())
        .unwrap_or_default()
}

/// The largest font size (a fraction of the frame's height) at which
/// `palabra` fits across the frame, even at the flash's first, larger
/// scale. Condensed capitals are about half an em wide each.
fn cabe(palabra: &str, (w, h): (f64, f64)) -> f64 {
    const ANCHO_LETRA: f64 = 0.5;
    const ESCALA_INICIAL: f64 = 1.35;
    let letras = palabra.chars().count().max(1) as f64;
    0.94 * w / (letras * ANCHO_LETRA * ESCALA_INICIAL * h)
}

fn llave(property: KeyProperty, at: f64, value: f64) -> ClipKey {
    ClipKey {
        property,
        at,
        value,
        ease: KeyEase::default(),
    }
}

/// For each caption in a pile: its place in it, how many lines it has
/// and the index of the last one.
fn pilas(subs: &[Sub]) -> HashMap<usize, (usize, usize, usize)> {
    let mut grupos: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (n, sub) in subs.iter().enumerate() {
        if let Some(grupo) = &sub.apilar {
            grupos.entry(grupo).or_default().push(n);
        }
    }
    let mut sitio = HashMap::new();
    for miembros in grupos.values() {
        let ultimo = *miembros.last().expect("a group has members");
        for (j, n) in miembros.iter().enumerate() {
            sitio.insert(*n, (j, miembros.len(), ultimo));
        }
    }
    sitio
}

/// Clips spread over as few lanes as keep them from overlapping, first
/// lane first.
fn carriles(mut clips: Vec<Clip>) -> Vec<(usize, Clip)> {
    clips.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut fines: Vec<f64> = Vec::new();
    clips
        .into_iter()
        .map(|clip| {
            let carril = match fines.iter().position(|fin| *fin <= clip.start + 1e-6) {
                Some(libre) => libre,
                None => {
                    fines.push(0.0);
                    fines.len() - 1
                }
            };
            fines[carril] = clip.start + clip.duration;
            (carril, clip)
        })
        .collect()
}

/// When someone is speaking: the voice line's speech pieces, joined when
/// the gap between them is under `junta` seconds.
fn tramos_de_voz(linea: &Linea, junta: f64) -> Vec<(f64, f64)> {
    let mut tramos: Vec<(f64, f64)> = Vec::new();
    for trozo in linea.trozos.iter().filter(|t| !t.plano) {
        let (a, b) = (trozo.t, trozo.t + trozo.fin - trozo.ini);
        match tramos.last_mut() {
            Some(ultimo) if a - ultimo.1 <= junta + 1e-6 => ultimo.1 = ultimo.1.max(b),
            _ => tramos.push((a, b)),
        }
    }
    tramos
}

/// The volume that evens out the takes the line speaks with, by clip:
/// all to one loudness, [`OBJETIVO_LUFS`] or as near as their peaks allow.
/// A take nobody measured is not here, and plays as it was recorded.
fn volumenes<'a>(analisis: &'a Analisis, linea: &Linea) -> HashMap<&'a str, f64> {
    let tomas: Vec<(&str, Nivel)> = analisis
        .clips
        .iter()
        .filter(|clip| linea.trozos.iter().any(|t| !t.plano && t.clip == clip.id))
        .filter_map(|clip| Some((clip.id.as_str(), clip.nivel?)))
        .collect();
    let objetivo = tomas
        .iter()
        .map(|(_, nivel)| nivel.lufs + MARGEN_PICO - nivel.pico_db)
        .fold(OBJETIVO_LUFS, f64::min)
        .max(OBJETIVO_MINIMO);
    tomas
        .into_iter()
        .map(|(id, nivel)| {
            let ganancia = (objetivo - nivel.lufs)
                .min(MARGEN_PICO - nivel.pico_db)
                .clamp(-GANANCIA_MAX, GANANCIA_MAX);
            (id, 10f64.powf(ganancia / 20.0))
        })
        .collect()
}

/// One turn of the music.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Vuelta {
    /// Start on the timeline.
    t: f64,
    /// Start in the track.
    desde: f64,
    /// Length.
    dur: f64,
}

/// The music laid under `hasta` seconds of montage: a track of `total`
/// seconds from `desde` on, and again from its start each time it ends.
/// Each turn comes in [`UNION`] seconds before the last goes, on the beat
/// when the analysis heard the track's (`pulsos`). Long enough a track is
/// one turn; so is one of unknown length (`total` infinite), and a jingle.
fn vueltas(hasta: f64, total: f64, desde: f64, pulsos: &[f64]) -> Vec<Vuelta> {
    if total - desde >= hasta || total < MUSICA_MINIMA {
        let dur = hasta.min(total - desde);
        return if dur > 0.0 {
            vec![Vuelta { t: 0.0, desde, dur }]
        } else {
            Vec::new()
        };
    }
    // Started too near its end, or past it: from the top.
    let mut desde = if total - desde < MUSICA_MINIMA { 0.0 } else { desde.max(0.0) };
    let mut t = 0.0;
    let mut vueltas = Vec::new();
    while hasta - t > total - desde + 1e-6 {
        // Where the next turn starts, in this one's seconds: as late as the
        // track goes, but leaving the last turn time to be heard.
        let limite = (total - UNION).min(desde + hasta - t - VUELTA_MINIMA);
        let salida = al_compas(pulsos, limite)
            .filter(|s| *s >= desde + 2.0 * UNION)
            .unwrap_or(limite);
        vueltas.push(Vuelta { t, desde, dur: salida + UNION - desde });
        t += salida - desde;
        desde = 0.0;
    }
    vueltas.push(Vuelta { t, desde, dur: (hasta - t).min(total - desde) });
    vueltas
}

/// The last second of a track, up to `limite`, at which starting it again
/// keeps the beat: its first beat falls where one of its own was due, a
/// whole number of four-beat bars on. None when there is none near.
fn al_compas(pulsos: &[f64], limite: f64) -> Option<f64> {
    const CERCA: f64 = 8.0;
    let primero = *pulsos.first()?;
    pulsos
        .iter()
        .step_by(4)
        .map(|p| p - primero)
        .filter(|s| *s <= limite && *s >= limite - CERCA)
        .max_by(f64::total_cmp)
}

/// Volume keys that drop the music to [`DUCKING`] of its level while
/// someone speaks: down in 20 ms, back up in 400, as the engine's
/// compressor did.
fn ducking(tramos: &[(f64, f64)], volumen: f64, dur: f64) -> Vec<ClipKey> {
    if tramos.is_empty() || dur <= 0.0 {
        return Vec::new();
    }
    let bajo = volumen * DUCKING;
    let mut puntos: Vec<(f64, f64)> = Vec::new();
    for &(a, b) in tramos {
        let (a, b) = (a.max(0.0), b.min(dur));
        if b <= a {
            continue;
        }
        if a > 0.02 {
            puntos.push((a - 0.02, volumen));
        }
        puntos.push((a, bajo));
        puntos.push((b, bajo));
        if b + 0.4 < dur {
            puntos.push((b + 0.4, volumen));
        }
    }
    if puntos.first().is_some_and(|(t, _)| *t > 0.0) {
        puntos.insert(0, (0.0, volumen));
    }
    // A key at a time already passed would fold the curve back.
    let mut llaves: Vec<ClipKey> = Vec::new();
    let mut ultimo = -1.0;
    for (t, v) in puntos {
        let at = (t / dur).clamp(0.0, 1.0);
        if at > ultimo + 1e-4 {
            llaves.push(llave(KeyProperty::Volume, at, v));
            ultimo = at;
        }
    }
    llaves
}

/// A drawn mark placed at `pos` (fractions of the frame) at its own pixel
/// size, revealed left to right by a mask over the first part of its time.
fn garabato(
    id: String,
    media_id: String,
    dibujo: &garabatos::Dibujo,
    t: f64,
    dur: f64,
    pos: [f64; 2],
    frame: (f64, f64),
) -> Clip {
    let (w, h) = frame;
    let (pw, ph) = (f64::from(dibujo.ancho), f64::from(dibujo.alto));
    let mut clip = Clip::blank(id, "", ClipKind::Image, "Garabato", t, dur);
    clip.media_id = media_id;
    // A still is contain-fitted first; undo the fit to show it pixel for
    // pixel.
    clip.scale = 1.0 / (w / pw).min(h / ph);
    clip.offset_x = pos[0] - 0.5;
    clip.offset_y = pos[1] - 0.5;
    clip.fade_out = 0.2;
    // The mask's box is in units of the picture's shorter side; its left
    // edge stays on the picture's while it widens.
    let corto = pw.min(ph);
    let entero = pw / corto * 1.02;
    let centro = |ancho: f64| -0.5 + ancho * corto / pw / 2.0;
    clip.mask = Some(ClipMask {
        shape: MaskShape::Rectangle,
        x: centro(entero),
        y: 0.0,
        width: entero,
        height: ph / corto * 1.1,
        rotation: 0.0,
        roundness: 0.0,
        feather: 0.0,
        invert: false,
    });
    let dibujo_seg = (dur.min(2.0) * 0.45).max(0.3);
    let hasta = (dibujo_seg / dur).min(1.0);
    let inicio = ClipMask::MIN_SIZE;
    clip.keys = vec![
        llave(KeyProperty::MaskWidth, 0.0, inicio),
        llave(KeyProperty::MaskWidth, hasta, entero),
        llave(KeyProperty::MaskX, 0.0, centro(inicio)),
        llave(KeyProperty::MaskX, hasta, centro(entero)),
    ];
    clip
}

/// Covers the frame and keeps the face in it: centred across, and at 40 %
/// from the top when the picture is cut above and below - the engine's
/// `vf_encuadre`. A picture far taller than the frame is fitted whole
/// over a blurred copy of itself, unless `encuadre` asks to fill.
fn encuadrar(
    clip: &mut Clip,
    tam: (f64, f64),
    centro: Option<(f64, f64)>,
    frame: (f64, f64),
    encuadre: Encuadre,
    foto: bool,
) {
    let ((sw, sh), (w, h)) = (tam, frame);
    if sw <= 0.0 || sh <= 0.0 {
        return;
    }
    let forma = (sw / sh) / (w / h);
    // A wide still is a poster, a group, a document: filling a tall frame
    // would leave a third of it. Whole too, over its own blur.
    if encuadre == Encuadre::FondoBorroso && (forma < 0.6 || (foto && forma > 1.0 / 0.6)) {
        clip.background = Some(Background::Blur {
            amount: Background::DEFAULT_BLUR,
        });
        return;
    }
    let Some(escala) = framing_scale(Framing::Fill, tam, frame, 0.0) else {
        return;
    };
    clip.scale = escala;
    (clip.offset_x, clip.offset_y) = mirada(tam, centro, frame, escala);
}

/// Where a picture of size `tam` drawn at `escala` goes so that `centro` is
/// centred across and at 40 % from the top, as far as the picture reaches:
/// the frame never shows past an edge it covers.
fn mirada(
    tam: (f64, f64),
    centro: Option<(f64, f64)>,
    frame: (f64, f64),
    escala: f64,
) -> (f64, f64) {
    let ((sw, sh), (w, h)) = (tam, frame);
    let ajuste = (w / sw).min(h / sh) * escala;
    let (dw, dh) = (sw * ajuste, sh * ajuste);
    let (cx, cy) = centro.unwrap_or((0.5, 0.42));
    // Pixels cut off the left and the top, held inside the picture.
    let x = (cx * dw - w / 2.0).clamp(0.0, (dw - w).max(0.0));
    let y = (cy * dh - h * 0.4).clamp(0.0, (dh - h).max(0.0));
    let dx = if dw > w + 0.5 { (dw / 2.0 - x - w / 2.0) / w } else { 0.0 };
    let dy = if dh > h + 0.5 { (dh / 2.0 - y - h / 2.0) / h } else { 0.0 };
    (dx, dy)
}

/// A still's slow zoom, towards its face or away from it: keys between the
/// size `encuadrar` gave it, the smallest it ever has, and a little more.
/// Size and place both move in a straight line, and so does the room the
/// picture has to spare: inside the frame at both ends, it is all the way.
/// Taking the keys off leaves the still as it was framed.
fn zoom_lento(
    clip: &mut Clip,
    tam: (f64, f64),
    centro: Option<(f64, f64)>,
    frame: (f64, f64),
    hacia_dentro: bool,
) {
    if tam.0 <= 0.0 || tam.1 <= 0.0 {
        return;
    }
    let zoom = (clip.duration * ZOOM_POR_SEGUNDO).clamp(ZOOM_MINIMO, ZOOM_MAXIMO);
    let cerca = clip.scale * (1.0 + zoom);
    let (x, y) = mirada(tam, centro, frame, cerca);
    for (propiedad, lejos, cerca) in [
        (KeyProperty::Scale, clip.scale, cerca),
        (KeyProperty::OffsetX, clip.offset_x, x),
        (KeyProperty::OffsetY, clip.offset_y, y),
    ] {
        if (cerca - lejos).abs() < 1e-9 {
            continue;
        }
        let (de, a) = if hacia_dentro { (lejos, cerca) } else { (cerca, lejos) };
        clip.keys.push(llave(propiedad, 0.0, de));
        clip.keys.push(llave(propiedad, 1.0, a));
    }
}

/// A frame rate as the fraction the engine works in: NTSC rates over
/// 1001, the rest over one.
fn fraccion(fps: f64) -> String {
    let ntsc = fps * 1001.0 / 1000.0;
    if (fps - fps.round()).abs() > 0.005 && (ntsc - ntsc.round()).abs() < 0.01 {
        format!("{}/1001", ntsc.round() * 1000.0)
    } else {
        format!("{}/1", fps.round())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entrada::ClipAnalisis;

    #[test]
    fn takes_recorded_louder_and_quieter_end_up_alike() {
        let clip = |id: &str, nivel| ClipAnalisis {
            id: id.into(),
            nivel,
            ..ClipAnalisis::default()
        };
        let analisis = Analisis {
            clips: vec![
                clip("A", Some(Nivel { lufs: -12.0, pico_db: -1.0 })),
                clip("B", Some(Nivel { lufs: -18.0, pico_db: -6.0 })),
                clip("C", None),
                clip("sin usar", Some(Nivel { lufs: -40.0, pico_db: 0.0 })),
            ],
            ..Analisis::default()
        };
        let trozo = |id: &str| Trozo {
            clip: id.into(),
            ..Trozo::default()
        };
        let linea = Linea {
            trozos: vec![trozo("A"), trozo("B"), trozo("C")],
            ..Linea::default()
        };
        let volumenes = volumenes(&analisis, &linea);
        let db = |id: &str| 20.0 * volumenes[id].log10();
        // B peaks 12 dB over its loudness, so -14 would leave it at -2: it fits.
        assert!((-12.0 + db("A") + 14.0).abs() < 1e-9);
        assert!((-18.0 + db("B") + 14.0).abs() < 1e-9);
        assert!(!volumenes.contains_key("C") && !volumenes.contains_key("sin usar"));
    }

    #[test]
    fn no_take_is_raised_past_its_peak() {
        let analisis = Analisis {
            clips: vec![ClipAnalisis {
                id: "A".into(),
                nivel: Some(Nivel { lufs: -30.0, pico_db: -2.0 }),
                ..ClipAnalisis::default()
            }],
            ..Analisis::default()
        };
        let linea = Linea {
            trozos: vec![Trozo {
                clip: "A".into(),
                ..Trozo::default()
            }],
            ..Linea::default()
        };
        let volumen = volumenes(&analisis, &linea)["A"];
        assert!((20.0 * volumen.log10() - 0.5).abs() < 1e-9);
    }

    #[test]
    fn a_wide_still_is_shown_whole_and_a_wide_video_fills_the_frame() {
        for (foto, tam, entera) in [
            (true, (1500.0, 1000.0), true),
            (false, (1500.0, 1000.0), false),
            (true, (1080.0, 1440.0), false),
        ] {
            let mut clip = Clip::blank("c".to_owned(), "", ClipKind::Image, "foto", 0.0, 2.0);
            encuadrar(&mut clip, tam, None, (1080.0, 1920.0), Encuadre::FondoBorroso, foto);
            assert_eq!(clip.background.is_some(), entera, "{tam:?} foto {foto}");
            assert_eq!((clip.scale - 1.0).abs() < 1e-9, entera, "{tam:?} foto {foto}");
        }
    }

    #[test]
    fn a_wide_shot_in_a_tall_frame_keeps_the_face() {
        let mut clip = Clip::blank("c1", "T1", ClipKind::Video, "x", 0.0, 1.0);
        encuadrar(
            &mut clip,
            (1920.0, 1080.0),
            Some((0.25, 0.5)),
            (1080.0, 1920.0),
            Encuadre::FondoBorroso,
            false,
        );
        // Covering a 9:16 frame with 16:9 takes (16/9)^2 the fitted size.
        assert!((clip.scale - (16.0f64 / 9.0).powi(2)).abs() < 1e-3);
        // A face left of centre moves the picture right.
        assert!(clip.offset_x > 0.0);
        assert_eq!(clip.offset_y, 0.0);
    }

    #[test]
    fn the_same_shape_is_left_alone() {
        let mut clip = Clip::blank("c1", "T1", ClipKind::Video, "x", 0.0, 1.0);
        encuadrar(
            &mut clip,
            (2160.0, 3840.0),
            Some((0.1, 0.1)),
            (1080.0, 1920.0),
            Encuadre::FondoBorroso,
            false,
        );
        assert_eq!(clip.scale, 1.0);
        assert_eq!((clip.offset_x, clip.offset_y), (0.0, 0.0));
    }

    #[test]
    fn a_tall_shot_in_a_wide_frame_is_fitted_over_a_blur() {
        let mut clip = Clip::blank("c1", "T1", ClipKind::Video, "x", 0.0, 1.0);
        encuadrar(
            &mut clip,
            (1080.0, 1920.0),
            None,
            (1920.0, 1080.0),
            Encuadre::FondoBorroso,
            false,
        );
        assert_eq!(clip.scale, 1.0);
        assert!(matches!(clip.background, Some(Background::Blur { .. })));
    }

    #[test]
    fn filling_a_square_with_a_tall_shot_crops_it_around_the_face() {
        let mut clip = Clip::blank("c1", "T1", ClipKind::Video, "x", 0.0, 1.0);
        encuadrar(
            &mut clip,
            (1080.0, 1920.0),
            Some((0.5, 0.3)),
            (1080.0, 1080.0),
            Encuadre::Llenar,
            false,
        );
        assert!(clip.background.is_none());
        // Covering a square with 9:16 takes 16/9 the fitted size.
        assert!((clip.scale - 16.0 / 9.0).abs() < 1e-3);
        assert_eq!(clip.offset_x, 0.0);
        // A face high in the picture moves it down.
        assert!(clip.offset_y > 0.0);
    }

    fn enfasis(texto: &str, destello: Option<&str>) -> Sub {
        Sub {
            indice: 0,
            texto: texto.to_owned(),
            estilo: "enfasis".to_owned(),
            posicion: "auto".to_owned(),
            ini: 0.0,
            fin: 2.0,
            apilar: None,
            apilar_arriba: false,
            destello: destello.map(str::to_owned),
            palabras: Vec::new(),
        }
    }

    #[test]
    fn the_flash_is_one_word_that_fits() {
        let sub = enfasis("NOLA ULERTZEN DUDAN ANDOAIN", None);
        assert_eq!(palabra_gigante(&sub), "ULERTZEN");
        let elegida = enfasis("¿Qué futuro queremos?", Some(" futuro, "));
        assert_eq!(palabra_gigante(&elegida), "futuro");
        // Eight capitals across a portrait frame, at the flash's first scale.
        let tam = cabe("ULERTZEN", (1080.0, 1920.0));
        assert!(8.0 * 0.5 * 1.35 * tam * 1920.0 <= 0.95 * 1080.0);
        assert!(cabe("A", (1080.0, 1920.0)) > cabe("ETORKIZUNA", (1080.0, 1920.0)));
    }

    #[test]
    fn rates_are_written_as_fractions() {
        assert_eq!(fraccion(30.0), "30/1");
        assert_eq!(fraccion(29.97), "30000/1001");
        assert_eq!(fraccion(25.0), "25/1");
    }

    #[test]
    fn portrait_captions_sit_in_the_lower_third_and_a_tall_pile_rises() {
        assert_eq!(posicion("auto", true), 0.74);
        assert!(posicion("auto", true) < posicion("abajo", true));
        assert_eq!(centro_de_pila(0.74, 1, 0.07), 0.74);
        // The lowest of three lines is where it may be at most.
        assert!((centro_de_pila(0.74, 3, 0.07) + 0.07 - PILA_HASTA).abs() < 1e-9);
    }

    #[test]
    fn overlapping_captions_take_another_lane() {
        let clip = |start, duration| Clip::blank("c", "", ClipKind::Text, "x", start, duration);
        let lanes: Vec<usize> = carriles(vec![
            clip(0.0, 2.0),
            clip(1.0, 3.0),
            clip(2.0, 1.0),
            clip(4.5, 1.0),
        ])
        .into_iter()
        .map(|(lane, _)| lane)
        .collect();
        assert_eq!(lanes, [0, 1, 0, 0]);
    }

    #[test]
    fn music_drops_under_the_voice_and_comes_back() {
        let keys = ducking(&[(2.0, 4.0)], 0.2, 10.0);
        let at = |t: f64| {
            keys.iter()
                .find(|k| (k.at - t / 10.0).abs() < 1e-9)
                .map(|k| k.value)
        };
        assert_eq!(at(0.0), Some(0.2));
        assert_eq!(at(2.0), Some(0.2 * DUCKING));
        assert_eq!(at(4.0), Some(0.2 * DUCKING));
        assert_eq!(at(4.4), Some(0.2));
        assert!(keys.windows(2).all(|p| p[0].at < p[1].at));
    }

    #[test]
    fn a_track_long_enough_plays_once_from_where_the_plan_says() {
        assert_eq!(vueltas(20.0, 60.0, 5.0, &[]), [Vuelta { t: 0.0, desde: 5.0, dur: 20.0 }]);
        // Of unknown length, the same.
        assert_eq!(
            vueltas(20.0, f64::INFINITY, 0.0, &[]),
            [Vuelta { t: 0.0, desde: 0.0, dur: 20.0 }]
        );
        // A jingle is not repeated.
        assert_eq!(vueltas(20.0, 2.0, 0.0, &[]), [Vuelta { t: 0.0, desde: 0.0, dur: 2.0 }]);
        assert!(vueltas(0.0, 60.0, 0.0, &[]).is_empty());
    }

    /// Each turn overlaps the next by [`UNION`], stays inside the track and
    /// the last one ends with the montage.
    fn comprobar_vueltas(vueltas: &[Vuelta], hasta: f64, total: f64) {
        for v in vueltas {
            assert!(v.desde >= 0.0 && v.desde + v.dur <= total + 1e-6, "{vueltas:?}");
        }
        for par in vueltas.windows(2) {
            assert!((par[0].t + par[0].dur - par[1].t - UNION).abs() < 1e-9, "{vueltas:?}");
        }
        // Two lanes are enough: the turn before last is over.
        for tres in vueltas.windows(3) {
            assert!(tres[0].t + tres[0].dur <= tres[2].t, "{vueltas:?}");
        }
        let ultima = vueltas.last().unwrap();
        assert!((ultima.t + ultima.dur - hasta).abs() < 1e-6, "{vueltas:?}");
        assert!(vueltas.len() == 1 || ultima.dur >= VUELTA_MINIMA - 1e-9, "{vueltas:?}");
    }

    #[test]
    fn a_short_track_repeats_to_the_end() {
        for (hasta, total, desde) in [
            (60.0, 25.0, 0.0),
            (60.0, 25.0, 10.0),
            // Only just too short, started by its end, and past it.
            (25.2, 25.0, 0.0),
            (60.0, 25.0, 24.0),
            (60.0, 25.0, 90.0),
            (30.0, 4.0, 0.0),
        ] {
            let vueltas = vueltas(hasta, total, desde, &[]);
            assert!(vueltas.len() > 1, "{hasta} {total} {desde}: {vueltas:?}");
            comprobar_vueltas(&vueltas, hasta, total);
        }
        assert_eq!(vueltas(60.0, 25.0, 10.0, &[])[0].desde, 10.0);
        // From the top it is long enough.
        assert_eq!(vueltas(20.0, 25.0, 24.0, &[]).len(), 1);
    }

    #[test]
    fn a_repeated_track_keeps_its_beat() {
        // A beat every half second from 0.3 s: bars of two seconds.
        let pulsos: Vec<f64> = (0..48).map(|n| 0.3 + 0.5 * f64::from(n)).collect();
        let vueltas = vueltas(60.0, 25.0, 0.0, &pulsos);
        comprobar_vueltas(&vueltas, 60.0, 25.0);
        for par in vueltas.windows(2) {
            let compases = (par[1].t - par[0].t) / 2.0;
            assert!((compases - compases.round()).abs() < 1e-9, "{vueltas:?}");
        }
        assert!((vueltas[1].t - 22.0).abs() < 1e-9, "{vueltas:?}");
    }

    /// Where a still's edges are at `at`, as the spare picture past each
    /// side of the frame, in pixels: none may go under zero.
    fn sobra(clip: &Clip, tam: (f64, f64), frame: (f64, f64), at: f64) -> [f64; 4] {
        let ajuste = (frame.0 / tam.0).min(frame.1 / tam.1) * clip.value_at(KeyProperty::Scale, at);
        let (dw, dh) = (tam.0 * ajuste, tam.1 * ajuste);
        let x = clip.value_at(KeyProperty::OffsetX, at) * frame.0;
        let y = clip.value_at(KeyProperty::OffsetY, at) * frame.1;
        let (lado, alto) = ((dw - frame.0) / 2.0, (dh - frame.1) / 2.0);
        [lado - x, lado + x, alto - y, alto + y]
    }

    #[test]
    fn a_stills_zoom_never_shows_an_edge() {
        let vertical = (1080.0, 1920.0);
        for tam in [(4000.0, 3000.0), (3000.0, 4000.0), (1080.0, 1920.0), (500.0, 500.0)] {
            for centro in [None, Some((0.02, 0.02)), Some((0.98, 0.97)), Some((0.5, 0.3))] {
                for (dentro, dur) in [(true, 1.0), (false, 2.5), (true, 30.0)] {
                    let mut clip = Clip::blank("c1", "T1", ClipKind::Image, "x", 0.0, dur);
                    encuadrar(&mut clip, tam, centro, vertical, Encuadre::Llenar, true);
                    let quieta = clip.scale;
                    zoom_lento(&mut clip, tam, centro, vertical, dentro);
                    for paso in 0..=20 {
                        let sobra = sobra(&clip, tam, vertical, f64::from(paso) / 20.0);
                        assert!(sobra.iter().all(|s| *s > -0.51), "{tam:?} {centro:?}: {sobra:?}");
                    }
                    let (ini, fin) = (
                        clip.value_at(KeyProperty::Scale, 0.0),
                        clip.value_at(KeyProperty::Scale, 1.0),
                    );
                    assert_eq!(ini < fin, dentro);
                    assert!((ini.min(fin) - quieta).abs() < 1e-9);
                    assert!(ini.max(fin) <= quieta * (1.0 + ZOOM_MAXIMO) + 1e-9);
                }
            }
        }
    }

    #[test]
    fn a_still_of_unknown_size_does_not_move() {
        let mut clip = Clip::blank("c1", "T1", ClipKind::Image, "x", 0.0, 2.0);
        zoom_lento(&mut clip, (0.0, 0.0), None, (1080.0, 1920.0), true);
        assert!(clip.keys.is_empty());
    }

    /// Twelve seconds of someone talking, two stills over them and a track
    /// of five seconds.
    fn montaje(palabra_a_palabra: bool) -> Timeline {
        use serde_json::json;
        let palabras: Vec<serde_json::Value> = (0..24)
            .map(|i| {
                let ini = 0.5 * f64::from(i);
                json!({"i": i, "ini": ini, "fin": ini + 0.5, "txt": format!("w{i}")})
            })
            .collect();
        let mut trabajo = Trabajo {
            plan: serde_json::from_value(json!({
                "tomas": [{"clip": "a", "desde": 0, "hasta": 23}],
                "subtitulos": [
                    {"texto": "w0 w1 w2 w3", "desde": 0, "hasta": 3, "estilo": "enfasis"},
                    {"texto": "w4 w5", "desde": 4, "hasta": 5},
                    {"texto": "TÍTULO", "desde": 8, "hasta": 10, "estilo": "clave"}
                ],
                "recursos": [
                    {"clip": "foto2", "toma": 0, "palabra": 10, "dur": 2.0},
                    {"clip": "foto1", "toma": 0, "palabra": 2, "dur": 2.0}
                ],
                "musica": {"clip": "tema", "volumen": 0.2}
            }))
            .unwrap(),
            analisis: serde_json::from_value(json!({
                "clips": [{"id": "a", "duracion": 12.0, "transcripcion": {"palabras": palabras}}],
                "audios": [{"id": "tema", "duracion": 5.0}]
            }))
            .unwrap(),
            inventario: serde_json::from_value(json!({
                "videos": [{"id": "a", "ruta": "a.mp4", "duracion": 12.0, "ancho": 1080,
                    "alto": 1920, "fps": 30.0, "audio": true}],
                "imagenes": [
                    {"id": "foto1", "ruta": "1.jpg", "ancho": 4000, "alto": 3000},
                    {"id": "foto2", "ruta": "2.jpg", "ancho": 3000, "alto": 4000}
                ],
                "audios": [{"id": "tema", "ruta": "tema.mp3", "duracion": 5.0}]
            }))
            .unwrap(),
            ritmo: Default::default(),
        };
        for sub in &mut trabajo.plan.subtitulos {
            sub.palabra_a_palabra = palabra_a_palabra;
        }
        let linea = crate::construir_linea(&trabajo).unwrap();
        let opciones = Opciones {
            formatos: Vec::new(),
            fps: 30,
            kit: Kit::neutro(Path::new("no-hay-fuentes")),
            carpeta: std::env::temp_dir(),
            sondear: |_| None,
            gigante: true,
            encuadre: Default::default(),
        };
        let project = construir_proyecto(&trabajo, &linea, &opciones).unwrap();
        (*project.timelines[0]).clone()
    }

    fn textos(timeline: &Timeline) -> Vec<&str> {
        let mut clips: Vec<&Clip> = timeline
            .clips
            .iter()
            .map(|c| &**c)
            .filter(|c| c.kind == ClipKind::Text)
            .collect();
        clips.sort_by(|a, b| a.start.total_cmp(&b.start));
        clips.iter().map(|c| c.name.as_str()).collect()
    }

    #[test]
    fn captions_are_whole_lines_unless_asked_word_by_word() {
        // The first is the emphasis' flash.
        assert_eq!(textos(&montaje(false)), ["w3", "w0 w1 w2 w3", "w4 w5", "TÍTULO"]);
        let sueltas = montaje(true);
        assert_eq!(textos(&sueltas), ["w0", "w1", "w2", "w3", "w4", "w5", "TÍTULO"]);
        // One lane: none over another.
        let mut pistas: Vec<&str> = sueltas
            .clips
            .iter()
            .filter(|c| c.kind == ClipKind::Text)
            .map(|c| c.track_id.as_str())
            .collect();
        pistas.dedup();
        assert_eq!(pistas.len(), 1);
    }

    #[test]
    fn stills_zoom_in_and_out_in_turn_and_the_footage_does_not() {
        let timeline = montaje(false);
        let escala = |nombre: &str| {
            let clip = timeline.clips.iter().find(|c| c.name == nombre).unwrap();
            (clip.value_at(KeyProperty::Scale, 0.0), clip.value_at(KeyProperty::Scale, 1.0))
        };
        // The first to play goes in, whatever its place in the plan.
        assert!(escala("foto1").0 < escala("foto1").1);
        assert!(escala("foto2").0 > escala("foto2").1);
        let video = timeline.clips.iter().find(|c| c.kind == ClipKind::Video).unwrap();
        assert!(video.keys.is_empty());
    }

    #[test]
    fn short_music_covers_the_montage_under_the_voice() {
        let timeline = montaje(false);
        let mut musica: Vec<&Clip> = timeline
            .clips
            .iter()
            .map(|c| &**c)
            .filter(|c| c.kind == ClipKind::Audio)
            .collect();
        musica.sort_by(|a, b| a.start.total_cmp(&b.start));
        assert!(musica.len() > 1);
        let fin = timeline
            .clips
            .iter()
            .filter(|c| c.kind == ClipKind::Video)
            .map(|c| c.start + c.duration)
            .fold(0.0, f64::max);
        let ultima = musica[musica.len() - 1];
        assert!((ultima.start + ultima.duration - fin).abs() < 1e-6);
        assert_eq!((musica[0].fade_in, ultima.fade_out), (0.6, 1.2));
        for par in musica.windows(2) {
            // Together for a moment, so on two lanes.
            assert!(par[1].start < par[0].start + par[0].duration);
            assert_ne!(par[0].track_id, par[1].track_id);
            assert_eq!((par[0].fade_out, par[1].fade_in), (FUNDIDO_UNION, FUNDIDO_UNION));
        }
        // Someone talks all along: every turn stays down.
        for clip in &musica {
            assert!((clip.value_at(KeyProperty::Volume, 0.5) - 0.2 * DUCKING).abs() < 1e-9);
        }
    }
}
