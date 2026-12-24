// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! El generador: de un [`Pedido`] («un clip de 5 s de un faro al
//! amanecer, en vertical») a archivos en una carpeta.
//!
//! Primero en local: elige el flujo (el que pida el pedido, el preferido de
//! `ia-local.json` o el mejor que quepa en la tarjeta y tenga sus
//! modelos), calcula tamaño y fotogramas, sube las entradas, encola, espera
//! y baja. A Google solo va lo que se pide con [`Motor::Google`]: cuesta
//! dinero, así que lo local que falla lo dice y no se cambia de vía solo.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::comfy::{Comfy, Sistema};
use crate::config::Config;
use crate::flujo::{Entrada, Flujo, Tipo};
use crate::respaldo;
use crate::tramos::{self, Medida};

/// Lo más que se espera a ComfyUI en un trabajo: un vídeo de 5 s tarda unos
/// 40 minutos en una tarjeta de 12 GB.
const LIMITE: Duration = Duration::from_secs(90 * 60);

/// Cada cuánto se le pregunta cómo va.
const CADA: Duration = Duration::from_secs(2);

/// Lo más que se espera a que ComfyUI arranque mientras su proceso siga
/// vivo: la primera vez, desde un disco mecánico, son varios minutos.
const ARRANQUE: Duration = Duration::from_secs(10 * 60);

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
        /// Cómo es, si es un vídeo: uno largo va por tramos.
        medida: Option<Medida>,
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

/// Quién se quiere que lo haga.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Motor {
    /// ComfyUI, en este ordenador.
    #[default]
    Local,
    /// La API de Google, que cobra.
    Google,
}

/// Por dónde va un pedido, para contarlo mientras se espera.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fase {
    /// ComfyUI está arrancando.
    Arrancando,
    /// Trabajando.
    Generando,
    /// Bajando lo que salió.
    Trayendo,
}

/// Por dónde va a ir un pedido.
#[derive(Debug)]
pub enum Via<'a> {
    /// En local, con este flujo.
    Local(&'a Flujo),
    /// Por la API.
    Api,
}

/// El generador: la configuración, los flujos y la clave de Google.
pub struct Generador {
    config: Config,
    flujos: Vec<Flujo>,
    comfy: Comfy,
    clave_google: Option<String>,
    /// Los modelos que ComfyUI dijo tener, por carpeta.
    vistos: RefCell<BTreeMap<String, Vec<String>>>,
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
            vistos: RefCell::default(),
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
        let flujos: Vec<Value> = self
            .flujos
            .iter()
            .map(|flujo| {
                let faltan = self.faltan(flujo);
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

    /// Los modelos que le faltan a `flujo`: mirando la carpeta de ComfyUI
    /// si se sabe cuál es, o preguntándoselo. Ninguno si no se puede saber.
    pub fn faltan(&self, flujo: &Flujo) -> Option<Vec<String>> {
        if let Some(carpeta) = self.config.modelos() {
            return Some(flujo.faltan(&carpeta));
        }
        let mut faltan = Vec::new();
        for modelo in &flujo.meta.modelos {
            let (carpeta, archivo) = modelo.split_once('/')?;
            if !self.vistos.borrow().contains_key(carpeta) {
                let hay = self.comfy.modelos(carpeta).ok()?;
                self.vistos.borrow_mut().insert(carpeta.to_owned(), hay);
            }
            if !self.vistos.borrow()[carpeta].iter().any(|a| a == archivo) {
                faltan.push(modelo.clone());
            }
        }
        Some(faltan)
    }

    /// Por dónde irá `pedido`: en local con qué flujo, o por la API si se
    /// pidió. Arranca ComfyUI si hace falta y se sabe cómo. Si lo local no
    /// puede y Google sí, el error lo dice: gastar lo decide la persona.
    pub fn via(
        &self,
        pedido: &Pedido,
        motor: Motor,
        parada: &AtomicBool,
        avisar: &dyn Fn(Fase),
    ) -> Result<Via<'_>, String> {
        let (tipo, entrada) = pedido.tipo_y_entrada();
        let en_api = matches!(tipo, Tipo::Video | Tipo::Imagen);
        if motor == Motor::Google {
            return if !en_api {
                Err("eso solo se hace en local, con ComfyUI".into())
            } else if !self.puede_api() {
                Err("no hay respaldo por API: falta la clave de Google o ia-local.json lo tiene apagado".into())
            } else {
                Ok(Via::Api)
            };
        }
        let local = self
            .asegurar_comfy(parada, avisar)
            .and_then(|sistema| self.elegir(tipo, entrada, pedido.flujo_pedido(), &sistema));
        match local {
            Ok(flujo) => Ok(Via::Local(flujo)),
            Err(motivo) if parada.load(Ordering::Relaxed) => Err(motivo),
            Err(motivo) if en_api && self.puede_api() => Err(format!(
                "{motivo}. Google puede hacerlo, con coste, si la persona quiere: pídelo con motor «google»"
            )),
            Err(motivo) => Err(motivo),
        }
    }

    /// Hace `pedido` con `motor` y deja lo que salga en `destino`, contando
    /// por dónde va a `avisar`. `parada` lo corta (en local; una llamada a
    /// la API ya hecha no se puede cortar).
    pub fn generar(
        &self,
        pedido: &Pedido,
        motor: Motor,
        destino: &Path,
        parada: &AtomicBool,
        avisar: &dyn Fn(Fase),
    ) -> Result<Hecho, String> {
        let inicio = Instant::now();
        let mut hecho = match self.via(pedido, motor, parada, avisar)? {
            Via::Local(flujo) => {
                // La tarjeta no da para los dos: el agente de Ollama deja su
                // memoria mientras se genera, y ComfyUI la suya después.
                let compartida = self.config.agente_local;
                if compartida {
                    self.soltar_ollama();
                }
                let hecho = self.en_local(flujo, pedido, destino, parada, avisar);
                if compartida {
                    self.comfy.soltar();
                }
                hecho?
            }
            Via::Api => {
                avisar(Fase::Generando);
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
        let instalado =
            |flujo: &&Flujo| self.faltan(flujo).is_none_or(|faltan| faltan.is_empty());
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

    /// Pide a Ollama que saque de la tarjeta el modelo del agente; vuelve
    /// solo la próxima vez que se le hable.
    fn soltar_ollama(&self) {
        let Some(modelo) = &self.config.ollama.modelo else {
            return;
        };
        let url = self.config.ollama.url.trim_end_matches('/');
        let pedido = ureq::post(&format!("{url}/api/generate"))
            .timeout(Duration::from_secs(15))
            .send_json(json!({"model": modelo, "keep_alive": 0}));
        if let Err(error) = pedido {
            log::info!("generativo: Ollama no soltó la tarjeta: {error}");
        }
    }

    /// ComfyUI en marcha: si no contesta y `ia-local.json` dice cómo
    /// arrancarlo, lo arranca y espera a que conteste mientras viva.
    fn asegurar_comfy(
        &self,
        parada: &AtomicBool,
        avisar: &dyn Fn(Fase),
    ) -> Result<Sistema, String> {
        let motivo = match self.comfy.sistema() {
            Ok(sistema) => return Ok(sistema),
            Err(motivo) => motivo,
        };
        let Some(programa) = &self.config.comfy.arrancar else {
            return Err(motivo);
        };
        log::info!("generativo: arrancando ComfyUI con {}", programa.display());
        avisar(Fase::Arrancando);
        let mut proceso = arrancar(programa).map_err(|error| {
            format!(
                "no se pudo arrancar ComfyUI con {}: {error}",
                programa.display()
            )
        })?;
        let inicio = Instant::now();
        while inicio.elapsed() < ARRANQUE {
            std::thread::sleep(Duration::from_secs(1));
            if parada.load(Ordering::Relaxed) {
                return Err("parado: ComfyUI sigue arrancando y servirá la próxima vez".into());
            }
            if let Ok(sistema) = self.comfy.sistema() {
                return Ok(sistema);
            }
            if let Ok(Some(_)) = proceso.try_wait() {
                return Err(format!(
                    "ComfyUI se cerró al arrancar: ejecuta {} a mano para ver por qué",
                    programa.display()
                ));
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
        avisar: &dyn Fn(Fase),
    ) -> Result<Hecho, String> {
        avisar(Fase::Generando);
        let (valores, semilla) = self.valores(flujo, pedido)?;
        let grafo = flujo.rellenar(&valores)?;
        if let Pedido::Ampliar { archivo, factor, medida: Some(medida) } = pedido
            && let Some(hechos) = self.por_tramos(&grafo, archivo, *factor, *medida, destino, parada, avisar)?
        {
            return Ok(Hecho {
                archivos: hechos,
                motor: "ComfyUI".into(),
                modelo: flujo.meta.nombre.clone(),
                segundos: 0.0,
                semilla,
            });
        }
        let id = self.comfy.encolar(&grafo)?;
        log::info!(
            "generativo: {} encolado en ComfyUI como {id}",
            flujo.meta.id
        );
        let salidas = self.comfy.esperar(&id, parada, LIMITE, CADA)?;
        avisar(Fase::Trayendo);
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

    /// Amplía el vídeo del `grafo` ya relleno tramo a tramo y los une.
    /// Ninguno si cabe entero o el flujo no se deja cortar.
    #[allow(clippy::too_many_arguments)]
    fn por_tramos(
        &self,
        grafo: &Value,
        archivo: &Path,
        factor: f64,
        medida: Medida,
        destino: &Path,
        parada: &AtomicBool,
        avisar: &dyn Fn(Fase),
    ) -> Result<Option<Vec<PathBuf>>, String> {
        let cortes = tramos::tramos(medida);
        let carpeta = format!("komunta/tramos_{}", semilla_nueva());
        let mut grafos = Vec::new();
        for (k, (inicio, duracion)) in cortes.iter().enumerate() {
            match tramos::de_tramo(grafo, *inicio, *duracion, &format!("{carpeta}/{k:04}")) {
                Some(grafo) => grafos.push(grafo),
                None => return Ok(None),
            }
        }
        if grafos.is_empty() {
            return Ok(None);
        }
        let resultado = (|| {
            let mut partes = Vec::new();
            for (k, grafo) in grafos.iter().enumerate() {
                log::info!("generativo: ampliando el tramo {} de {}", k + 1, grafos.len());
                let id = self.comfy.encolar(grafo)?;
                let salidas = self.comfy.esperar(&id, parada, LIMITE, CADA)?;
                let salida = salidas.first().ok_or("ComfyUI no dejó el tramo")?;
                partes.push(format!("{}/{}", salida.subcarpeta.replace('\\', "/"), salida.archivo));
                // Los fotogramas de este tramo ya no hacen falta.
                self.comfy.soltar();
            }
            let audio = grafo
                .as_object()
                .into_iter()
                .flat_map(|nodos| nodos.values())
                .find(|nodo| nodo["class_type"] == "LoadVideo")
                .and_then(|nodo| nodo["inputs"]["file"].as_str())
                .filter(|_| medida.audio);
            let prefijo = format!("komunta/{}_x{factor}", base(archivo));
            let id = self.comfy.encolar(&tramos::unir(&partes, audio, &prefijo))?;
            let salidas = self.comfy.esperar(&id, parada, LIMITE, CADA)?;
            avisar(Fase::Trayendo);
            // Los vídeos que carga se cuentan también como salidas suyas.
            salidas
                .iter()
                .filter(|salida| salida.tipo == "output" && !salida.subcarpeta.contains("tramos_"))
                .map(|salida| self.comfy.bajar(salida, destino))
                .collect::<Result<Vec<_>, _>>()
        })();
        // Los tramos sueltos no sirven a nadie, salga bien o mal.
        if let Some(comfy) = &self.config.comfy.carpeta {
            let _ = std::fs::remove_dir_all(comfy.join("output").join(&carpeta));
        }
        match resultado {
            Ok(archivos) if archivos.is_empty() => Err("ComfyUI no dejó el vídeo ampliado".into()),
            otro => otro.map(Some),
        }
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
            Pedido::Ampliar { archivo, factor, .. } => {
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

/// La orden que abre `programa`, un `.bat`, en su ventana minimizada, y dura
/// lo que él. Va escrita tal cual: `cmd` no entiende las comillas escapadas
/// con las que Rust pasa los argumentos, y buscaba un programa `\ComfyUI\`.
#[cfg_attr(not(windows), allow(dead_code))]
fn orden_bat(programa: &Path) -> String {
    format!(
        "/D /C start \"ComfyUI\" /MIN /WAIT cmd /D /C call \"{}\"",
        programa.display()
    )
}

/// Arranca `programa` (un `.bat`, `.cmd`, `.ps1`, `.sh` o ejecutable) sin
/// esperarlo; el proceso devuelto vive mientras viva él.
pub fn arrancar(programa: &Path) -> std::io::Result<Child> {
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
        #[cfg(windows)]
        Some("bat" | "cmd") => {
            use std::os::windows::process::CommandExt;
            const SIN_VENTANA: u32 = 0x0800_0000;
            let mut orden = std::process::Command::new("cmd");
            orden.raw_arg(orden_bat(programa)).creation_flags(SIN_VENTANA);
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

    fn generador(mut config: Config) -> Generador {
        // Nunca el ComfyUI que haya abierto en el equipo.
        if config == Config::default() {
            config.comfy.url = "http://127.0.0.1:9".into();
        }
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
        let via = |generador: &Generador, pedido: &Pedido, motor| {
            generador
                .via(pedido, motor, &AtomicBool::new(false), &|_| {})
                .map(|via| matches!(via, Via::Api))
        };
        let error = via(&generador, &pedido, Motor::Local).unwrap_err();
        assert!(error.contains("no contesta") && !error.contains("Google"), "{error}");
        let error = via(&generador, &pedido, Motor::Google).unwrap_err();
        assert!(error.contains("clave de Google"), "{error}");
        let con_clave = Generador::new(
            generador.config().clone(),
            flujo::todos(None),
            Some("k".into()),
        );
        let error = via(&con_clave, &pedido, Motor::Local).unwrap_err();
        assert!(error.contains("con coste"), "never paid for unasked: {error}");
        assert_eq!(via(&con_clave, &pedido, Motor::Google), Ok(true));
        let ampliar = Pedido::Ampliar {
            archivo: "a.png".into(),
            factor: 2.0,
            medida: None,
        };
        assert!(via(&con_clave, &ampliar, Motor::Google).is_err(), "no API for an upscale");
    }

    /// A real `.bat` in a folder with a space and brackets: it runs, and
    /// one that ends is told from one still starting.
    #[cfg(windows)]
    #[test]
    fn a_bat_starts_and_one_that_dies_is_not_waited_for() {
        let carpeta = std::env::temp_dir().join(format!("komunta bat (x) {}", std::process::id()));
        std::fs::create_dir_all(&carpeta).unwrap();
        let bat = carpeta.join("arrancar comfy.bat");
        std::fs::write(&bat, "@echo off\r\necho hola> \"%~dp0hecho.txt\"\r\nexit /b 1\r\n").unwrap();
        let mut config = Config::default();
        config.comfy.url = "http://127.0.0.1:9".into();
        config.comfy.arrancar = Some(bat);
        let inicio = Instant::now();
        let error = generador(config)
            .asegurar_comfy(&AtomicBool::new(false), &|_| {})
            .unwrap_err();
        let corrio = carpeta.join("hecho.txt").is_file();
        let _ = std::fs::remove_dir_all(&carpeta);
        assert!(corrio, "the .bat ran");
        assert!(error.contains("se cerró"), "{error}");
        assert!(inicio.elapsed() < Duration::from_secs(60));
    }

    #[test]
    fn without_a_folder_comfyui_is_asked_which_models_it_has() {
        use std::io::{BufRead, BufReader, Write};
        let oyente = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut config = Config::default();
        config.comfy.url = format!("http://{}", oyente.local_addr().unwrap());
        std::thread::spawn(move || {
            for conexion in oyente.incoming().flatten() {
                let mut lector = BufReader::new(conexion);
                let mut primera = String::new();
                let _ = lector.read_line(&mut primera);
                let mut linea = String::new();
                while lector.read_line(&mut linea).is_ok_and(|n| n > 2) {
                    linea.clear();
                }
                let cuerpo = if primera.contains("diffusion_models") {
                    r#"["flux-2-klein-4b.safetensors"]"#
                } else if primera.contains("text_encoders") {
                    r#"["qwen_3_4b.safetensors"]"#
                } else {
                    r#"["flux2-vae.safetensors"]"#
                };
                let _ = write!(
                    lector.into_inner(),
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{cuerpo}",
                    cuerpo.len()
                );
            }
        });
        let generador = generador(config);
        let elegido = generador
            .elegir(Tipo::Imagen, Entrada::Texto, None, &sistema(12.0))
            .unwrap();
        assert_eq!(elegido.meta.id, "flux2_klein_4b", "Z-Image is not there");
        assert!(
            generador
                .elegir(Tipo::Video, Entrada::Texto, None, &sistema(12.0))
                .is_err()
        );
    }

    /// Against a real ComfyUI, without RealESRGAN (a plain ×4 stands in
    /// for it): `KOMUNTA_COMFY_PRUEBA` is its address and
    /// `KOMUNTA_VIDEO_PRUEBA` a 640×360 video of 5 s at 25 fps with sound.
    #[test]
    #[ignore = "needs a ComfyUI running and a video"]
    fn a_real_comfyui_enlarges_a_long_video_in_stretches() {
        let mut config = Config::default();
        config.comfy.url = std::env::var("KOMUNTA_COMFY_PRUEBA").unwrap();
        let mut flujos = flujo::todos(None);
        flujos.retain(|f| f.meta.id == "ampliar_video");
        flujos[0].meta.modelos.clear();
        flujos[0].prompt.as_object_mut().unwrap().remove("3");
        flujos[0].prompt["4"] = json!({
            "class_type": "ImageScaleBy",
            "inputs": {"image": ["2", 0], "upscale_method": "nearest-exact", "scale_by": 4.0},
        });
        let generador = Generador::new(config, flujos, None);
        let pedido = Pedido::Ampliar {
            archivo: std::env::var("KOMUNTA_VIDEO_PRUEBA").unwrap().into(),
            factor: 2.0,
            // Said to be bigger than it is, for more stretches.
            medida: Some(Medida { ancho: 1920, alto: 1080, fps: 25.0, segundos: 5.0, audio: true }),
        };
        let destino = std::env::temp_dir().join(format!("komunta-tramos-{}", std::process::id()));
        let hecho = generador
            .generar(&pedido, Motor::Local, &destino, &AtomicBool::new(false), &|_| {})
            .unwrap();
        assert_eq!(hecho.archivos.len(), 1, "{:?}", hecho.archivos);
        eprintln!("hecho: {}", hecho.archivos[0].display());
    }
}
