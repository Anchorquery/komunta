// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! El generador: de un [`Pedido`] («un clip de 5 s de un faro al
//! amanecer, en vertical») a archivos en una carpeta.
//!
//! Primero en local: elige el flujo (el que pida el pedido, el preferido de
//! `ia-local.json` o el mejor que quepa en la tarjeta y tenga sus
//! modelos), calcula tamaño y fotogramas, sube las entradas, encola, espera
//! y baja. Si ComfyUI no está (y no se puede arrancar) o no tiene ningún
//! flujo de ese tipo con sus modelos, y hay respaldo, va a Google.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::comfy::{Comfy, Sistema};
use crate::config::Config;
use crate::flujo::{Entrada, Flujo, Tipo};
use crate::respaldo;

/// Lo más que se espera a ComfyUI en un trabajo.
const LIMITE: Duration = Duration::from_secs(45 * 60);

/// Cada cuánto se le pregunta cómo va.
const CADA: Duration = Duration::from_secs(2);

/// Lo que se espera a que ComfyUI arranque.
const ARRANQUE: Duration = Duration::from_secs(120);

/// Lo que se le dice a Wan que no haga si el pedido no dice nada.
const NEGATIVO: &str = "blurry, low quality, worst quality, jpeg artifacts, distorted, deformed, extra fingers, \
                        bad hands, watermark, text, subtitles, static frame, overexposed";

/// La forma del cuadro.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Formato {
    /// 16:9.
    #[default]
    Horizontal,
    /// 9:16.
    Vertical,
    /// 1:1.
    Cuadrado,
}

impl Formato {
    /// El formato por su nombre (`horizontal`, `vertical`, `cuadrado`, o
    /// `16:9`, `9:16`, `1:1`).
    pub fn desde(nombre: &str) -> Self {
        match nombre.trim().to_lowercase().as_str() {
            "vertical" | "9:16" | "9x16" => Self::Vertical,
            "cuadrado" | "1:1" | "1x1" => Self::Cuadrado,
            _ => Self::Horizontal,
        }
    }

    /// Ancho y alto a partir del tamaño natural en horizontal, en
    /// múltiplos de 16.
    pub fn lados(self, [ancho, alto]: [u32; 2]) -> (u32, u32) {
        let redondo = |n: u32| (n / 16).max(1) * 16;
        match self {
            Self::Horizontal => (redondo(ancho), redondo(alto)),
            Self::Vertical => (redondo(alto), redondo(ancho)),
            Self::Cuadrado => (redondo(alto), redondo(alto)),
        }
    }

    fn aspecto(self) -> &'static str {
        match self {
            Self::Horizontal => "16:9",
            Self::Vertical => "9:16",
            Self::Cuadrado => "1:1",
        }
    }
}

/// Lo que se pide.
#[derive(Clone, Debug, PartialEq)]
pub enum Pedido {
    /// Un clip de vídeo, de un texto o de una imagen y un texto.
    Video {
        /// Lo que se ve y cómo se mueve la cámara.
        prompt: String,
        /// Lo que no debe salir.
        negativo: Option<String>,
        /// La imagen de partida, si la hay.
        imagen: Option<PathBuf>,
        /// Su duración.
        segundos: f64,
        /// Su forma.
        formato: Formato,
        /// La semilla, para repetirlo igual.
        semilla: Option<u64>,
        /// Un flujo concreto, por su id.
        flujo: Option<String>,
    },
    /// Una imagen.
    Imagen {
        /// Lo que se ve.
        prompt: String,
        /// Su forma.
        formato: Formato,
        /// La semilla.
        semilla: Option<u64>,
        /// Un flujo concreto, por su id.
        flujo: Option<String>,
    },
    /// Una imagen o un vídeo más grande.
    Ampliar {
        /// El archivo.
        archivo: PathBuf,
        /// Cuántas veces: 2 o 4.
        factor: f64,
    },
    /// Un vídeo con más fotogramas (más fluido o a cámara lenta).
    Interpolar {
        /// El vídeo.
        archivo: PathBuf,
        /// Cuántos fotogramas por cada uno: 2 a 8.
        multiplicador: u32,
        /// Sus fotogramas por segundo.
        fps: f64,
        /// Si se queda con la misma duración (más fluido) o la alarga
        /// (cámara lenta).
        camara_lenta: bool,
    },
    /// Una imagen sin fondo, en PNG transparente.
    QuitarFondo {
        /// La imagen.
        archivo: PathBuf,
    },
}

impl Pedido {
    fn tipo_y_entrada(&self) -> (Tipo, Entrada) {
        match self {
            Self::Video {
                imagen: Some(_), ..
            } => (Tipo::Video, Entrada::Imagen),
            Self::Video { .. } => (Tipo::Video, Entrada::Texto),
            Self::Imagen { .. } => (Tipo::Imagen, Entrada::Texto),
            Self::Ampliar { archivo, .. } if es_video(archivo) => (Tipo::Ampliar, Entrada::Video),
            Self::Ampliar { .. } => (Tipo::Ampliar, Entrada::Imagen),
            Self::Interpolar { .. } => (Tipo::Interpolar, Entrada::Video),
            Self::QuitarFondo { .. } => (Tipo::Fondo, Entrada::Imagen),
        }
    }

    fn flujo_pedido(&self) -> Option<&str> {
        match self {
            Self::Video { flujo, .. } | Self::Imagen { flujo, .. } => flujo.as_deref(),
            _ => None,
        }
    }
}

/// Lo que salió.
#[derive(Clone, Debug, PartialEq)]
pub struct Hecho {
    /// Los archivos, en la carpeta pedida.
    pub archivos: Vec<PathBuf>,
    /// Quién lo hizo: `ComfyUI` o `Google`.
    pub motor: String,
    /// Con qué flujo o modelo.
    pub modelo: String,
    /// Cuánto tardó, en segundos.
    pub segundos: f64,
    /// La semilla usada, si la hubo.
    pub semilla: Option<u64>,
}

/// Por dónde va a ir un pedido.
#[derive(Debug)]
pub enum Via<'a> {
    /// En local, con este flujo.
    Local(&'a Flujo),
    /// Por la API, por este motivo.
    Api(String),
}

/// El generador: la configuración, los flujos y la clave de Google.
pub struct Generador {
    config: Config,
    flujos: Vec<Flujo>,
    comfy: Comfy,
    clave_google: Option<String>,
}

impl Generador {
    /// Un generador con `config`, los `flujos` que hay y, si la hay, la
    /// clave de Google para el respaldo.
    pub fn new(config: Config, flujos: Vec<Flujo>, clave_google: Option<String>) -> Self {
        let comfy = Comfy::new(&config.comfy.url);
        Self {
            config,
            flujos,
            comfy,
            clave_google,
        }
    }

    /// La configuración.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Los flujos que conoce.
    pub fn flujos(&self) -> &[Flujo] {
        &self.flujos
    }

    /// Cómo está todo, para el agente y para la persona: ComfyUI, su
    /// tarjeta, cada flujo con lo que le falta, Ollama y el respaldo.
    pub fn estado(&self) -> Value {
        let sistema = self.comfy.sistema();
        let modelos = self.config.modelos();
        let flujos: Vec<Value> = self
            .flujos
            .iter()
            .map(|flujo| {
                let faltan = modelos.as_deref().map(|carpeta| flujo.faltan(carpeta));
                json!({
                    "id": flujo.meta.id,
                    "nombre": flujo.meta.nombre,
                    "tipo": format!("{:?}", flujo.meta.tipo).to_lowercase(),
                    "entrada": format!("{:?}", flujo.meta.entrada).to_lowercase(),
                    "vram_gb": flujo.meta.vram_gb,
                    "instalado": faltan.as_ref().map(Vec::is_empty),
                    "faltan": faltan,
                    "propio": flujo.origen.is_some(),
                })
            })
            .collect();
        json!({
            "comfyui": match &sistema {
                Ok(s) => json!({"en_marcha": true, "url": self.comfy.url(), "version": s.version,
                                "tarjeta": s.dispositivo, "vram_gb": redondo(s.vram_gb), "vram_libre_gb": redondo(s.vram_libre_gb)}),
                Err(motivo) => json!({"en_marcha": false, "url": self.comfy.url(), "motivo": motivo,
                                      "se_puede_arrancar": self.config.comfy.arrancar.is_some()}),
            },
            "perfil": self.config.perfil,
            "flujos": flujos,
            "agente_local": self.config.modelo_agente(),
            "respaldo": if self.puede_api() {
                json!({"api": "google", "video": self.config.respaldo.modelo_video, "imagen": self.config.respaldo.modelo_imagen})
            } else {
                json!(null)
            },
        })
    }

    /// Por dónde irá `pedido`: en local con qué flujo, o por la API y por
    /// qué. Error si no puede ir por ninguna. Arranca ComfyUI si hace
    /// falta y se sabe cómo.
    pub fn via(&self, pedido: &Pedido) -> Result<Via<'_>, String> {
        let (tipo, entrada) = pedido.tipo_y_entrada();
        let local = self
            .asegurar_comfy()
            .and_then(|sistema| self.elegir(tipo, entrada, pedido.flujo_pedido(), &sistema));
        match local {
            Ok(flujo) => Ok(Via::Local(flujo)),
            Err(motivo) if matches!(tipo, Tipo::Video | Tipo::Imagen) && self.puede_api() => {
                Ok(Via::Api(motivo))
            }
            Err(motivo) if matches!(tipo, Tipo::Video | Tipo::Imagen) => Err(format!(
                "{motivo}. Tampoco hay respaldo por API: falta la clave de Google o ia-local.json lo tiene apagado"
            )),
            Err(motivo) => Err(motivo),
        }
    }

    /// Si `pedido` irá en local, sin arrancar nada ni esperar: ComfyUI
    /// contesta (o se sabe arrancar) y tiene un flujo con sus modelos. Para
    /// decirlo al pedir permiso.
    pub fn ira_en_local(&self, pedido: &Pedido) -> bool {
        let (tipo, entrada) = pedido.tipo_y_entrada();
        let sistema = match self.comfy.sistema() {
            Ok(sistema) => sistema,
            Err(_) if self.config.comfy.arrancar.is_some() => Sistema {
                version: String::new(),
                dispositivo: String::new(),
                vram_gb: 0.0,
                vram_libre_gb: 0.0,
            },
            Err(_) => return false,
        };
        self.elegir(tipo, entrada, pedido.flujo_pedido(), &sistema)
            .is_ok()
    }

    /// Hace `pedido` y deja lo que salga en `destino`. `parada` lo corta
    /// (en local; una llamada a la API ya hecha no se puede cortar).
    pub fn generar(
        &self,
        pedido: &Pedido,
        destino: &Path,
        parada: &AtomicBool,
    ) -> Result<Hecho, String> {
        let inicio = Instant::now();
        let mut hecho = match self.via(pedido)? {
            Via::Local(flujo) => self.en_local(flujo, pedido, destino, parada)?,
            Via::Api(motivo) => {
                log::info!("generativo: por la API porque {motivo}");
                self.por_api(pedido, destino)?
            }
        };
        hecho.segundos = inicio.elapsed().as_secs_f64();
        Ok(hecho)
    }

    /// El flujo para `tipo` y `entrada`: el pedido, si lo hay; si no, el
    /// preferido en `ia-local.json`; si no, el más exigente que quepa en la
    /// tarjeta y tenga sus modelos.
    pub fn elegir(
        &self,
        tipo: Tipo,
        entrada: Entrada,
        pedido: Option<&str>,
        sistema: &Sistema,
    ) -> Result<&Flujo, String> {
        let sirve = |flujo: &&Flujo| flujo.meta.tipo == tipo && flujo.meta.entrada == entrada;
        let preferido = match (tipo, entrada) {
            (Tipo::Video, Entrada::Texto) => self.config.flujos.video_texto.as_deref(),
            (Tipo::Video, Entrada::Imagen) => self.config.flujos.video_imagen.as_deref(),
            (Tipo::Imagen, _) => self.config.flujos.imagen.as_deref(),
            _ => None,
        };
        if let Some(id) = pedido.or(preferido) {
            let flujo = self
                .flujos
                .iter()
                .find(|flujo| flujo.meta.id == id)
                .ok_or_else(|| format!("no hay ningún flujo «{id}»"))?;
            if !sirve(&flujo) {
                return Err(format!("el flujo «{id}» no hace eso"));
            }
            return Ok(flujo);
        }
        let modelos = self.config.modelos();
        let instalado = |flujo: &&Flujo| {
            modelos
                .as_deref()
                .is_none_or(|carpeta| flujo.faltan(carpeta).is_empty())
        };
        let mut candidatos: Vec<&Flujo> = self.flujos.iter().filter(sirve).collect();
        if candidatos.is_empty() {
            return Err(format!("no hay ningún flujo de {tipo:?} desde {entrada:?}").to_lowercase());
        }
        candidatos.retain(instalado);
        if candidatos.is_empty() {
            return Err("ComfyUI no tiene los modelos de ningún flujo de ese tipo: ejecuta el instalador de scripts/ia-local".into());
        }
        let cabe = |flujo: &&&Flujo| {
            sistema.vram_gb <= 0.5 || f64::from(flujo.meta.vram_gb) <= sistema.vram_gb + 0.5
        };
        let mejor = candidatos
            .iter()
            .filter(cabe)
            .max_by_key(|flujo| flujo.meta.vram_gb)
            .or_else(|| candidatos.iter().min_by_key(|flujo| flujo.meta.vram_gb));
        mejor.copied().ok_or_else(|| "no hay flujo".into())
    }

    fn puede_api(&self) -> bool {
        self.config.respaldo.activo() && self.clave_google.is_some()
    }

    /// ComfyUI en marcha: si no contesta y `ia-local.json` dice cómo
    /// arrancarlo, lo arranca y espera a que conteste.
    fn asegurar_comfy(&self) -> Result<Sistema, String> {
        let motivo = match self.comfy.sistema() {
            Ok(sistema) => return Ok(sistema),
            Err(motivo) => motivo,
        };
        let Some(programa) = &self.config.comfy.arrancar else {
            return Err(motivo);
        };
        log::info!("generativo: arrancando ComfyUI con {}", programa.display());
        arrancar(programa).map_err(|error| {
            format!(
                "no se pudo arrancar ComfyUI con {}: {error}",
                programa.display()
            )
        })?;
        let inicio = Instant::now();
        while inicio.elapsed() < ARRANQUE {
            std::thread::sleep(Duration::from_secs(2));
            if let Ok(sistema) = self.comfy.sistema() {
                return Ok(sistema);
            }
        }
        Err(format!(
            "ComfyUI no contestó en {} s tras arrancarlo",
            ARRANQUE.as_secs()
        ))
    }

    fn en_local(
        &self,
        flujo: &Flujo,
        pedido: &Pedido,
        destino: &Path,
        parada: &AtomicBool,
    ) -> Result<Hecho, String> {
        let (valores, semilla) = self.valores(flujo, pedido)?;
        let grafo = flujo.rellenar(&valores)?;
        let id = self.comfy.encolar(&grafo)?;
        log::info!(
            "generativo: {} encolado en ComfyUI como {id}",
            flujo.meta.id
        );
        let salidas = self.comfy.esperar(&id, parada, LIMITE, CADA)?;
        let archivos = salidas
            .iter()
            .map(|salida| self.comfy.bajar(salida, destino))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Hecho {
            archivos,
            motor: "ComfyUI".into(),
            modelo: flujo.meta.nombre.clone(),
            segundos: 0.0,
            semilla,
        })
    }

    /// Los valores de los huecos de `flujo` para `pedido` (las entradas ya
    /// subidas a ComfyUI), y la semilla.
    fn valores(
        &self,
        flujo: &Flujo,
        pedido: &Pedido,
    ) -> Result<(BTreeMap<String, Value>, Option<u64>), String> {
        let mut valores = BTreeMap::new();
        let mut poner = |nombre: &str, valor: Value| {
            valores.insert(nombre.to_owned(), valor);
        };
        let mut semilla_usada = None;
        match pedido {
            Pedido::Video {
                prompt,
                negativo,
                imagen,
                segundos,
                formato,
                semilla,
                ..
            } => {
                let semilla = semilla.unwrap_or_else(semilla_nueva);
                semilla_usada = Some(semilla);
                let fps = flujo.meta.fps.unwrap_or(16.0);
                let (ancho, alto) = formato.lados(flujo.meta.lados.unwrap_or([832, 480]));
                poner("PROMPT", json!(prompt));
                poner("NEGATIVO", json!(negativo.as_deref().unwrap_or(NEGATIVO)));
                poner("SEMILLA", json!(semilla));
                poner("ANCHO", json!(ancho));
                poner("ALTO", json!(alto));
                poner("FPS", json!(fps));
                poner("FOTOGRAMAS", json!(fotogramas(flujo, *segundos)));
                poner("PREFIJO", json!(format!("komunta/video_{semilla}")));
                if let Some(imagen) = imagen {
                    poner("IMAGEN", json!(self.comfy.subir(imagen)?));
                }
            }
            Pedido::Imagen {
                prompt,
                formato,
                semilla,
                ..
            } => {
                let semilla = semilla.unwrap_or_else(semilla_nueva);
                semilla_usada = Some(semilla);
                let (ancho, alto) = formato.lados(flujo.meta.lados.unwrap_or([1344, 768]));
                poner("PROMPT", json!(prompt));
                poner("NEGATIVO", json!(""));
                poner("SEMILLA", json!(semilla));
                poner("ANCHO", json!(ancho));
                poner("ALTO", json!(alto));
                poner("PREFIJO", json!(format!("komunta/imagen_{semilla}")));
            }
            Pedido::Ampliar { archivo, factor } => {
                let hueco = if es_video(archivo) { "VIDEO" } else { "IMAGEN" };
                poner(hueco, json!(self.comfy.subir(archivo)?));
                poner(
                    "ESCALA",
                    json!((factor.clamp(1.0, 4.0) / 4.0 * 100.0).round() / 100.0),
                );
                poner(
                    "PREFIJO",
                    json!(format!("komunta/{}_x{factor}", base(archivo))),
                );
            }
            Pedido::Interpolar {
                archivo,
                multiplicador,
                fps,
                camara_lenta,
            } => {
                let multiplicador = (*multiplicador).clamp(2, 8);
                poner("VIDEO", json!(self.comfy.subir(archivo)?));
                poner("MULTIPLICADOR", json!(multiplicador));
                let salida = if *camara_lenta {
                    *fps
                } else {
                    fps * f64::from(multiplicador)
                };
                poner("FPS", json!(salida));
                poner(
                    "PREFIJO",
                    json!(format!("komunta/{}_fluido", base(archivo))),
                );
            }
            Pedido::QuitarFondo { archivo } => {
                poner("IMAGEN", json!(self.comfy.subir(archivo)?));
                poner(
                    "PREFIJO",
                    json!(format!("komunta/{}_sin_fondo", base(archivo))),
                );
            }
        }
        // A team's flow may not use every value: only its own holes go.
        let huecos = flujo.huecos();
        valores.retain(|nombre, _| huecos.iter().any(|hueco| hueco[1..] == *nombre));
        Ok((valores, semilla_usada))
    }

    fn por_api(&self, pedido: &Pedido, destino: &Path) -> Result<Hecho, String> {
        let clave = self
            .clave_google
            .as_deref()
            .ok_or("no hay clave de Google")?;
        let respaldo = &self.config.respaldo;
        let (archivo, modelo) = match pedido {
            Pedido::Video {
                prompt,
                imagen,
                segundos,
                formato,
                ..
            } => {
                let vertical = *formato == Formato::Vertical;
                let ruta = respaldo::video(
                    clave,
                    &respaldo.modelo_video,
                    prompt,
                    imagen.as_deref(),
                    *segundos,
                    vertical,
                    destino,
                    &format!("video_{}", semilla_nueva()),
                )?;
                (ruta, respaldo.modelo_video.clone())
            }
            Pedido::Imagen {
                prompt, formato, ..
            } => {
                let ruta = respaldo::imagen(
                    clave,
                    &respaldo.modelo_imagen,
                    prompt,
                    formato.aspecto(),
                    destino,
                    &format!("imagen_{}", semilla_nueva()),
                )?;
                (ruta, respaldo.modelo_imagen.clone())
            }
            _ => return Err("eso solo se hace en local, con ComfyUI".into()),
        };
        Ok(Hecho {
            archivos: vec![archivo],
            motor: "Google".into(),
            modelo,
            segundos: 0.0,
            semilla: None,
        })
    }
}

/// Los fotogramas para `segundos` en `flujo`: de N en N más uno, sin pasar
/// de lo que el flujo hace.
pub fn fotogramas(flujo: &Flujo, segundos: f64) -> u32 {
    let fps = flujo.meta.fps.unwrap_or(16.0);
    let paso = flujo.meta.multiplo_fotogramas.unwrap_or(4).max(1);
    let maximo = flujo.meta.maximo_segundos.unwrap_or(5.0);
    let segundos = segundos.clamp(0.5, maximo);
    let bloques = ((segundos * fps) / f64::from(paso)).round().max(1.0) as u32;
    bloques * paso + 1
}

fn es_video(ruta: &Path) -> bool {
    const VIDEO: [&str; 7] = ["mp4", "mov", "mkv", "webm", "avi", "m4v", "gif"];
    ruta.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .is_some_and(|e| VIDEO.contains(&e.as_str()))
}

fn base(ruta: &Path) -> String {
    ruta.file_stem()
        .map(|s| s.to_string_lossy().replace(['/', '\\'], "_"))
        .unwrap_or_else(|| "archivo".into())
}

fn semilla_nueva() -> u64 {
    let ahora = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    (ahora.as_nanos() as u64 ^ 0x5851_f42d_4c95_7f2d) % 1_000_000_000_000
}

fn redondo(gb: f64) -> f64 {
    (gb * 10.0).round() / 10.0
}

/// Arranca `programa` (un `.bat`, `.cmd`, `.ps1`, `.sh` o ejecutable) sin
/// esperarlo.
pub fn arrancar(programa: &Path) -> std::io::Result<()> {
    let extension = programa
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase());
    let mut orden = match extension.as_deref() {
        Some("ps1") => {
            let mut orden = std::process::Command::new("powershell");
            orden.args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-WindowStyle",
                "Minimized",
                "-File",
            ]);
            orden.arg(programa);
            orden
        }
        Some("bat" | "cmd") => {
            let mut orden = std::process::Command::new("cmd");
            orden.args(["/C", "start", "\"ComfyUI\"", "/MIN"]);
            orden.arg(programa);
            orden
        }
        Some("sh") => {
            let mut orden = std::process::Command::new("sh");
            orden.arg(programa);
            orden
        }
        _ => std::process::Command::new(programa),
    };
    if let Some(carpeta) = programa.parent() {
        orden.current_dir(carpeta);
    }
    orden
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flujo;

    fn sistema(vram_gb: f64) -> Sistema {
        Sistema {
            version: "0.47.0".into(),
            dispositivo: "cuda:0".into(),
            vram_gb,
            vram_libre_gb: vram_gb,
        }
    }

    fn generador(config: Config) -> Generador {
        Generador::new(config, flujo::todos(None), None)
    }

    #[test]
    fn frames_go_four_by_four_plus_one_and_stop_at_the_flow_s_longest() {
        let flujos = flujo::todos(None);
        let cinco_b = flujos
            .iter()
            .find(|f| f.meta.id == "wan22_5b_texto")
            .unwrap();
        assert_eq!(fotogramas(cinco_b, 5.0), 121, "the 5B's 5 s at 24 fps");
        assert_eq!(fotogramas(cinco_b, 60.0), 121, "no more than it makes");
        assert_eq!(fotogramas(cinco_b, 2.0), 49);
        let catorce = flujos
            .iter()
            .find(|f| f.meta.id == "wan22_14b_texto")
            .unwrap();
        assert_eq!(fotogramas(catorce, 5.0), 81, "the 14B's 5 s at 16 fps");
        for segundos in [0.1, 1.3, 3.7, 5.0] {
            assert_eq!((fotogramas(catorce, segundos) - 1) % 4, 0);
        }
    }

    #[test]
    fn a_vertical_frame_turns_the_natural_size_and_keeps_to_sixteens() {
        assert_eq!(Formato::Horizontal.lados([1280, 704]), (1280, 704));
        assert_eq!(Formato::Vertical.lados([1280, 704]), (704, 1280));
        assert_eq!(Formato::Cuadrado.lados([1280, 720]), (720, 720));
        assert_eq!(Formato::Horizontal.lados([1000, 500]), (992, 496));
        assert_eq!(Formato::desde("9:16"), Formato::Vertical);
        assert_eq!(Formato::desde("Cuadrado"), Formato::Cuadrado);
        assert_eq!(Formato::desde("lo que sea"), Formato::Horizontal);
    }

    #[test]
    fn the_best_flow_that_fits_the_card_is_chosen() {
        let generador = generador(Config::default());
        let elegido = |vram| {
            generador
                .elegir(Tipo::Video, Entrada::Texto, None, &sistema(vram))
                .unwrap()
                .meta
                .id
                .clone()
        };
        assert_eq!(elegido(24.0), "wan22_14b_texto");
        assert_eq!(elegido(16.0), "wan22_14b_texto");
        assert_eq!(elegido(12.0), "wan22_5b_texto");
        assert_eq!(elegido(8.0), "wan22_5b_texto");
        assert_eq!(
            elegido(4.0),
            "wan22_5b_texto",
            "the lightest when none fits: ComfyUI offloads"
        );
        let desde_imagen = generador
            .elegir(Tipo::Video, Entrada::Imagen, None, &sistema(12.0))
            .unwrap();
        assert_eq!(desde_imagen.meta.id, "wan22_5b_imagen");
    }

    #[test]
    fn the_request_s_flow_then_the_preferred_one_win_over_the_card() {
        let mut config = Config::default();
        config.flujos.video_texto = Some("wan22_5b_texto".into());
        let generador = generador(config);
        let s = sistema(24.0);
        assert_eq!(
            generador
                .elegir(Tipo::Video, Entrada::Texto, None, &s)
                .unwrap()
                .meta
                .id,
            "wan22_5b_texto"
        );
        assert_eq!(
            generador
                .elegir(Tipo::Video, Entrada::Texto, Some("wan22_14b_texto"), &s)
                .unwrap()
                .meta
                .id,
            "wan22_14b_texto"
        );
        assert!(
            generador
                .elegir(Tipo::Video, Entrada::Texto, Some("z_image_turbo"), &s)
                .is_err()
        );
        assert!(
            generador
                .elegir(Tipo::Video, Entrada::Texto, Some("no_existe"), &s)
                .is_err()
        );
    }

    #[test]
    fn flows_whose_models_are_missing_are_left_out() {
        let carpeta = std::env::temp_dir().join(format!("komunta-gen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&carpeta);
        let modelos = carpeta.join("models");
        for archivo in [
            "diffusion_models/wan2.2_ti2v_5B_fp16.safetensors",
            "text_encoders/umt5_xxl_fp8_e4m3fn_scaled.safetensors",
            "vae/wan2.2_vae.safetensors",
        ] {
            let ruta = modelos.join(archivo);
            std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
            std::fs::write(ruta, b"").unwrap();
        }
        let mut config = Config::default();
        config.comfy.carpeta = Some(carpeta.clone());
        let generador = generador(config);
        let elegido = generador
            .elegir(Tipo::Video, Entrada::Texto, None, &sistema(24.0))
            .unwrap();
        assert_eq!(
            elegido.meta.id, "wan22_5b_texto",
            "the 14B would fit but is not there"
        );
        let error = generador
            .elegir(Tipo::Imagen, Entrada::Texto, None, &sistema(24.0))
            .unwrap_err();
        assert!(error.contains("instalador"), "{error}");
        let _ = std::fs::remove_dir_all(&carpeta);
    }

    #[test]
    fn a_video_s_values_fill_every_hole_of_its_flow() {
        let generador = generador(Config::default());
        let flujo = generador
            .flujos()
            .iter()
            .find(|f| f.meta.id == "wan22_14b_texto")
            .unwrap();
        let pedido = Pedido::Video {
            prompt: "a lighthouse at dawn, slow dolly in".into(),
            negativo: None,
            imagen: None,
            segundos: 3.0,
            formato: Formato::Vertical,
            semilla: Some(7),
            flujo: None,
        };
        let (valores, semilla) = generador.valores(flujo, &pedido).unwrap();
        assert_eq!(semilla, Some(7));
        let grafo = flujo.rellenar(&valores).unwrap();
        assert_eq!(grafo["11"]["inputs"]["width"], 720);
        assert_eq!(grafo["11"]["inputs"]["height"], 1280);
        assert_eq!(grafo["11"]["inputs"]["length"], 49);
        assert_eq!(grafo["12"]["inputs"]["noise_seed"], 7);
        assert_eq!(grafo["16"]["inputs"]["filename_prefix"], "komunta/video_7");
    }

    #[test]
    fn with_comfyui_away_and_no_key_a_picture_says_why_it_cannot_be_made() {
        let oyente = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut config = Config::default();
        config.comfy.url = format!("http://{}", oyente.local_addr().unwrap());
        drop(oyente);
        let generador = generador(config);
        let pedido = Pedido::Imagen {
            prompt: "x".into(),
            formato: Formato::Horizontal,
            semilla: None,
            flujo: None,
        };
        let error = generador.via(&pedido).unwrap_err();
        assert!(
            error.contains("no contesta") && error.contains("clave de Google"),
            "{error}"
        );
        let con_clave = Generador::new(
            generador.config().clone(),
            flujo::todos(None),
            Some("k".into()),
        );
        assert!(matches!(con_clave.via(&pedido), Ok(Via::Api(_))));
        let ampliar = Pedido::Ampliar {
            archivo: "a.png".into(),
            factor: 2.0,
        };
        assert!(con_clave.via(&ampliar).is_err(), "no API for an upscale");
    }
}
