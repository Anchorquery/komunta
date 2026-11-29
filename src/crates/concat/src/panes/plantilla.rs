// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! The brand template sheet: a kit made or changed from the montage
//! wizard - its opening and closing cards, how they fade, the caption faces
//! and colours, the warm flare and the music. The kit itself is
//! [`montaje::plantilla::Plantilla`]; this pane holds what is typed until
//! it is saved, and the files picked are copied into the kit's folder as
//! they are picked.

use std::path::PathBuf;

use montaje::kit;
use montaje::plantilla::{Hueco, Plantilla};
use slint::{Color, ModelRc, SharedString, VecModel};

use crate::i18n::{t, tf};
use crate::panes::Msg;
use crate::panes::montaje::MontajeMsg;
use crate::platform;
use crate::studio::Studio;
use crate::ui::PlantillaData;

/// The flare's strengths the sheet offers after "as Settings has it".
const DESTELLOS: [f64; 4] = [0.0, 0.25, 0.45, 0.7];

/// The looks, in the order the kit keeps them, by the sheet's names.
const LOOKS: [&str; 4] = ["normal", "emphasis", "key", "flash"];

/// Everything that can happen to the sheet.
#[derive(Clone, Debug)]
pub enum PlantillaMsg {
    Text(String, String),
    Choice(String, i32),
    Action(String),
    /// A picker answered: where the file goes in the kit, and the file.
    Chosen(Hueco, PathBuf),
}

/// The sheet's state.
#[derive(Default)]
pub struct PlantillaPane {
    pub open: bool,
    /// The kits' folder.
    marcas: PathBuf,
    plantilla: Option<Plantilla>,
    nueva: bool,
    /// The faces the kit can use.
    fuentes: Vec<String>,
    /// The sizes and the picture seconds as typed, read when saved.
    tams: [String; 4],
    segundos: String,
    nota: String,
    error: bool,
    /// The kit just saved, for the wizard to choose it.
    guardada: Option<String>,
}

impl PlantillaPane {
    /// A new kit, with the engine's looks.
    pub fn open_new(&mut self, marcas: PathBuf) {
        let plantilla = Plantilla::nueva(&marcas, &t("plantilla.defaultName"));
        self.show(marcas, plantilla, true);
    }

    /// The kit `id`, to change it.
    pub fn open_kit(&mut self, marcas: PathBuf, id: &str) {
        match Plantilla::leer(&marcas, id) {
            Ok(plantilla) => self.show(marcas, plantilla, false),
            Err(error) => {
                self.open_new(marcas);
                self.say(error.to_string(), true);
            }
        }
    }

    /// The kit saved last, once: the wizard chooses it.
    pub fn take_saved(&mut self) -> Option<String> {
        self.guardada.take()
    }

    fn show(&mut self, marcas: PathBuf, plantilla: Plantilla, nueva: bool) {
        self.tams = std::array::from_fn(|n| numero(plantilla.letras[n].tam));
        self.segundos = numero(plantilla.duracion_imagen);
        self.marcas = marcas;
        self.plantilla = Some(plantilla);
        self.nueva = nueva;
        self.nota.clear();
        self.error = false;
        self.refresh_fonts();
        self.open = true;
    }

    /// The faces on disk, with any the kit names that are not.
    fn refresh_fonts(&mut self) {
        let Some(plantilla) = &self.plantilla else {
            return;
        };
        let mut fuentes = kit::tipografias(&self.marcas, &plantilla.id);
        for letra in &plantilla.letras {
            if !fuentes.iter().any(|f| mismo(f, &letra.fuente)) {
                fuentes.push(letra.fuente.clone());
            }
        }
        self.fuentes = fuentes;
    }

    fn say(&mut self, nota: String, error: bool) {
        self.nota = nota;
        self.error = error;
    }

    pub fn update(&mut self, msg: PlantillaMsg, studio: &mut Studio) {
        let Some(plantilla) = self.plantilla.as_mut() else {
            return;
        };
        match msg {
            PlantillaMsg::Text(field, value) => match field.as_str() {
                "name" => plantilla.nombre = value,
                "color" => plantilla.color = value.trim().to_owned(),
                "outline" => plantilla.borde = value.trim().to_owned(),
                "seconds" => self.segundos = value,
                _ => {
                    if let Some(n) = look(&field, "size-") {
                        self.tams[n] = value;
                    }
                }
            },
            PlantillaMsg::Choice(field, value) => match field.as_str() {
                "fade" => plantilla.fundido = value != 0,
                "flare" => {
                    plantilla.destello = (value.max(0) as usize)
                        .checked_sub(1)
                        .and_then(|i| DESTELLOS.get(i).copied());
                }
                _ => {
                    if let Some(n) = look(&field, "font-")
                        && let Some(fuente) = self.fuentes.get(value.max(0) as usize)
                    {
                        plantilla.letras[n].fuente = fuente.clone();
                    }
                }
            },
            PlantillaMsg::Action(name) => self.action(&name, studio),
            PlantillaMsg::Chosen(hueco, archivo) => {
                match plantilla.importar(&self.marcas, hueco, &archivo) {
                    Ok(()) => {
                        if hueco == Hueco::Fuente {
                            self.refresh_fonts();
                        }
                        let nombre = archivo
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        self.say(tf("plantilla.added", &[&nombre]), false);
                    }
                    Err(error) => self.say(error.to_string(), true),
                }
            }
        }
    }

    fn action(&mut self, name: &str, studio: &mut Studio) {
        let Some(plantilla) = self.plantilla.as_mut() else {
            return;
        };
        match name {
            "choose-opening" => choose(Hueco::Apertura, t("plantilla.chooseCard"), &kit::EXTENSIONES_TARJETA),
            "choose-closing" => choose(Hueco::Cierre, t("plantilla.chooseCard"), &kit::EXTENSIONES_TARJETA),
            "choose-music" => choose(Hueco::Musica, t("plantilla.chooseMusic"), &MUSICA),
            "add-font" => choose(Hueco::Fuente, t("plantilla.chooseFont"), &["ttf", "otf"]),
            "clear-opening" => plantilla.apertura = None,
            "clear-closing" => plantilla.cierre = None,
            "clear-music" => plantilla.musica = None,
            "open-folder" => {
                let ruta = self.marcas.join(&plantilla.id).join("kit.yaml");
                if let Err(error) = platform::reveal(&ruta.to_string_lossy()) {
                    self.say(error, true);
                }
            }
            "save" => self.save(studio),
            "close" => self.close(),
            _ => {}
        }
    }

    /// The typed sizes and seconds read, and the kit written.
    fn save(&mut self, studio: &mut Studio) {
        let Some(plantilla) = self.plantilla.as_mut() else {
            return;
        };
        if plantilla.nombre.trim().is_empty() {
            self.nota = t("plantilla.nameMissing");
            self.error = true;
            return;
        }
        for (n, typed) in self.tams.iter().enumerate() {
            match leer_numero(typed) {
                Some(tam) => plantilla.letras[n].tam = tam.clamp(10.0, 600.0),
                None => {
                    self.nota = tf("plantilla.badSize", &[&typed.trim()]);
                    self.error = true;
                    return;
                }
            }
        }
        match leer_numero(&self.segundos) {
            Some(s) => plantilla.duracion_imagen = s.clamp(0.5, 15.0),
            None => {
                self.nota = tf("plantilla.badSize", &[&self.segundos.trim()]);
                self.error = true;
                return;
            }
        }
        for color in [&plantilla.color, &plantilla.borde] {
            if hex(color).is_none() {
                self.nota = tf("plantilla.badColor", &[color]);
                self.error = true;
                return;
            }
        }
        if self.nueva
            && let Err(error) = plantilla.a_su_carpeta(&self.marcas)
        {
            self.nota = error.to_string();
            self.error = true;
            return;
        }
        match plantilla.guardar(&self.marcas) {
            Ok(()) => {
                studio.notify(&tf("plantilla.saved", &[&plantilla.nombre.trim()]), false);
                self.guardada = Some(plantilla.id.clone());
                self.nueva = false;
                self.open = false;
            }
            Err(error) => {
                self.nota = error.to_string();
                self.error = true;
            }
        }
    }

    /// The sheet put away; a new kit never saved leaves no folder behind.
    fn close(&mut self) {
        self.open = false;
        if self.nueva
            && let Some(plantilla) = &self.plantilla
        {
            let carpeta = self.marcas.join(&plantilla.id);
            if !carpeta.join("kit.yaml").exists() {
                std::fs::remove_dir_all(carpeta).ok();
            }
        }
    }

    /// The sheet as Slint shows it.
    pub fn data(&self) -> PlantillaData {
        let Some(p) = &self.plantilla else {
            return PlantillaData::default();
        };
        let indice = |n: usize| {
            self.fuentes
                .iter()
                .position(|f| mismo(f, &p.letras[n].fuente))
                .unwrap_or(0) as i32
        };
        let flare = match p.destello {
            None => 0,
            Some(v) => {
                DESTELLOS
                    .iter()
                    .enumerate()
                    .min_by(|a, b| (a.1 - v).abs().total_cmp(&(b.1 - v).abs()))
                    .map_or(0, |(i, _)| i + 1) as i32
            }
        };
        let swatch = |texto: &str| hex(texto).unwrap_or(Color::from_argb_u8(0, 0, 0, 0));
        PlantillaData {
            open: self.open,
            nueva: self.nueva,
            name: p.nombre.as_str().into(),
            fonts: ModelRc::new(VecModel::from(
                self.fuentes.iter().map(SharedString::from).collect::<Vec<_>>(),
            )),
            font_normal: indice(0),
            font_emphasis: indice(1),
            font_key: indice(2),
            font_flash: indice(3),
            size_normal: self.tams[0].as_str().into(),
            size_emphasis: self.tams[1].as_str().into(),
            size_key: self.tams[2].as_str().into(),
            size_flash: self.tams[3].as_str().into(),
            color: p.color.as_str().into(),
            outline: p.borde.as_str().into(),
            color_swatch: swatch(&p.color),
            outline_swatch: swatch(&p.borde),
            opening: p.apertura.clone().unwrap_or_default().into(),
            closing: p.cierre.clone().unwrap_or_default().into(),
            music: p.musica.clone().unwrap_or_default().into(),
            seconds: self.segundos.as_str().into(),
            fade: p.fundido,
            flare,
            note: self.nota.as_str().into(),
            error: self.error,
        }
    }
}

/// What the music picker offers.
const MUSICA: [&str; 6] = ["mp3", "m4a", "wav", "aac", "ogg", "flac"];

/// A file picker on its own turn, answered as [`PlantillaMsg::Chosen`].
fn choose(hueco: Hueco, title: String, extensions: &'static [&'static str]) {
    crate::host::after_dialog(
        move || {
            platform::pick_files(&title, Some((title.as_str(), extensions)))
                .and_then(|files| files.into_iter().next())
        },
        move |studio, _, _, file| {
            studio.handle(Msg::Montaje(MontajeMsg::Plantilla(PlantillaMsg::Chosen(
                hueco, file,
            ))));
        },
    );
}

/// The look a field names after its prefix: "size-key" is the third.
fn look(field: &str, prefix: &str) -> Option<usize> {
    let name = field.strip_prefix(prefix)?;
    LOOKS.iter().position(|l| *l == name)
}

/// Two names of the same face: case and spaces aside.
fn mismo(a: &str, b: &str) -> bool {
    let clave = |s: &str| {
        s.chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    clave(a) == clave(b)
}

/// A number as the sheet writes it: "54", "2,5".
fn numero(valor: f64) -> String {
    if valor.fract().abs() < 1e-9 {
        format!("{valor:.0}")
    } else {
        format!("{valor}").replace('.', ",")
    }
}

/// A typed number, with a comma or a point.
fn leer_numero(texto: &str) -> Option<f64> {
    texto
        .trim()
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.0)
}

/// `#rrggbb` as a colour.
fn hex(texto: &str) -> Option<Color> {
    let digitos = texto.trim().strip_prefix('#')?;
    if digitos.len() != 6 || !digitos.is_ascii() {
        return None;
    }
    let canal = |i: usize| u8::from_str_radix(&digitos[i..i + 2], 16).ok();
    Some(Color::from_rgb_u8(canal(0)?, canal(2)?, canal(4)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_name_their_look() {
        assert_eq!(look("size-normal", "size-"), Some(0));
        assert_eq!(look("font-flash", "font-"), Some(3));
        assert_eq!(look("font-other", "font-"), None);
    }

    #[test]
    fn numbers_read_as_they_are_typed() {
        assert_eq!(leer_numero(" 2,5 "), Some(2.5));
        assert_eq!(leer_numero("54"), Some(54.0));
        assert_eq!(leer_numero("-3"), None);
        assert_eq!(numero(54.0), "54");
        assert_eq!(numero(2.5), "2,5");
    }

    #[test]
    fn colours_are_hex() {
        assert_eq!(hex("#FFD700"), Some(Color::from_rgb_u8(255, 215, 0)));
        assert_eq!(hex("FFD700"), None);
        assert_eq!(hex("#FFF"), None);
    }
}
