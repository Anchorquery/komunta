// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! La instalación de la IA local desde la app: los scripts de
//! `scripts/ia-local` (que el instalador de Komunta deja junto al
//! programa, en `ia-local/`), la tarjeta, el perfil que le toca, lo que hay
//! que bajar y el script en marcha, con sus pasos, para la página de
//! Ajustes.
//!
//! El trabajo lo sigue haciendo el script, que ya sabe reanudar: aquí solo
//! se lanza, se leen sus pasos (`==> ...`) y se mide lo bajado mirando el
//! tamaño de los archivos de modelos, que es lo que más tarda.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use serde::Deserialize;

use crate::flujo::Flujo;

/// Los perfiles y paquetes de `perfiles.json`, lo que la app necesita de él.
#[derive(Clone, Debug, Deserialize)]
pub struct Perfiles {
    /// Los paquetes de modelos, por id.
    pub paquetes: BTreeMap<String, Paquete>,
    /// Los perfiles de tarjeta, por id (`12gb`...).
    pub perfiles: BTreeMap<String, Perfil>,
}

/// Un paquete de modelos.
#[derive(Clone, Debug, Deserialize)]
pub struct Paquete {
    /// Lo que es, como lo escribe el paso del script.
    pub nombre: String,
    /// Su licencia.
    #[serde(default)]
    pub licencia: String,
    /// Necesita un token de Hugging Face (LTX): la app no lo instala.
    #[serde(default)]
    pub token: bool,
    /// Sus archivos.
    pub modelos: Vec<Modelo>,
}

/// Un archivo de modelo, bajo `ComfyUI/models/<carpeta>/`.
#[derive(Clone, Debug, Deserialize)]
pub struct Modelo {
    /// La carpeta bajo `models`.
    pub carpeta: String,
    /// El nombre del archivo.
    pub archivo: String,
    /// Lo que ocupa entero.
    #[serde(default)]
    pub bytes: Option<u64>,
}

/// Un perfil de tarjeta.
#[derive(Clone, Debug, Deserialize)]
pub struct Perfil {
    /// Para qué tarjeta es.
    pub descripcion: String,
    /// Sus paquetes, por id.
    pub paquetes: Vec<String>,
    /// El modelo de Ollama del agente.
    pub ollama: String,
}

/// Lo que ocupa, aparte de los modelos: Python, PyTorch, ComfyUI y el
/// modelo de Ollama, por lo alto.
pub const EXTRA_BYTES: u64 = 15_000_000_000;

/// Los perfiles en el orden en que se ofrecen.
pub const ORDEN: [&str; 5] = ["cpu", "8gb", "12gb", "16gb", "24gb"];

impl Perfiles {
    /// `perfiles.json` de la carpeta de scripts.
    pub fn leer(scripts: &Path) -> Result<Self, String> {
        let ruta = scripts.join("perfiles.json");
        let texto = std::fs::read_to_string(&ruta)
            .map_err(|error| format!("no se puede leer {}: {error}", ruta.display()))?;
        serde_json::from_str(texto.trim_start_matches('\u{feff}'))
            .map_err(|error| format!("{} está mal escrito: {error}", ruta.display()))
    }

    /// Los modelos de un perfil, sin repetir (los paquetes con token no).
    pub fn modelos(&self, perfil: &str) -> Vec<&Modelo> {
        let mut vistos = std::collections::BTreeSet::new();
        self.perfiles
            .get(perfil)
            .into_iter()
            .flat_map(|p| p.paquetes.iter())
            .filter_map(|id| self.paquetes.get(id))
            .filter(|paquete| !paquete.token)
            .flat_map(|paquete| paquete.modelos.iter())
            .filter(|modelo| vistos.insert((modelo.carpeta.clone(), modelo.archivo.clone())))
            .collect()
    }

    /// El paquete cuyo nombre empieza el paso `Modelos: <nombre> [licencia]`.
    pub fn paquete_del_paso(&self, paso: &str) -> Option<&Paquete> {
        let resto = paso.strip_prefix("Modelos: ")?;
        self.paquetes
            .values()
            .find(|paquete| resto.starts_with(&paquete.nombre))
    }
}

/// Los paquetes de un perfil que merece la pena bajar a un ComfyUI que ya
/// había, con sus modelos en `modelos`: aquellos a los que les falta algún
/// archivo, salvo los que solo hacen lo que otro flujo ya puede hacer con lo
/// que hay (quien tiene FLUX Klein no necesita además Z-Image).
pub fn paquetes_que_faltan(perfiles: &Perfiles, perfil: &str, flujos: &[Flujo], modelos: &Path) -> Vec<String> {
    let hace = |flujo: &Flujo| (flujo.meta.tipo, flujo.meta.entrada);
    let mut cubierto: Vec<_> = flujos
        .iter()
        .filter(|flujo| flujo.faltan(modelos).is_empty())
        .map(hace)
        .collect();
    let mut faltan = Vec::new();
    let Some(perfil) = perfiles.perfiles.get(perfil) else {
        return faltan;
    };
    for id in &perfil.paquetes {
        let Some(paquete) = perfiles.paquetes.get(id).filter(|paquete| !paquete.token) else {
            continue;
        };
        let archivos: Vec<String> = paquete
            .modelos
            .iter()
            .map(|modelo| format!("{}/{}", modelo.carpeta, modelo.archivo))
            .collect();
        if archivos.iter().all(|archivo| modelos.join(archivo).is_file()) {
            continue;
        }
        let suyos: Vec<_> = flujos
            .iter()
            .filter(|flujo| !flujo.meta.modelos.is_empty() && flujo.meta.modelos.iter().all(|m| archivos.contains(m)))
            .map(hace)
            .collect();
        if !suyos.is_empty() && suyos.iter().all(|que| cubierto.contains(que)) {
            continue;
        }
        cubierto.extend(suyos);
        faltan.push(id.clone());
    }
    faltan
}

/// Bytes de `modelos` ya en `ComfyUI/models` y bytes en total.
pub fn bajado(carpeta: &Path, modelos: &[&Modelo]) -> (u64, u64) {
    bajado_en(&carpeta.join("ComfyUI").join("models"), modelos)
}

/// Lo que queda por bajar de `modelos` a la carpeta `base`, en un ComfyUI
/// que ya había: un archivo que está no se vuelve a bajar, mida lo que mida.
pub fn por_bajar(base: &Path, modelos: &[&Modelo]) -> u64 {
    modelos
        .iter()
        .filter(|modelo| !base.join(&modelo.carpeta).join(&modelo.archivo).is_file())
        .map(|modelo| {
            let (hay, total) = bajado_en(base, &[modelo]);
            total.saturating_sub(hay)
        })
        .sum()
}

/// [`bajado`] con la carpeta de modelos dada; cuenta también lo que va por
/// la mitad (`.part`).
pub fn bajado_en(base: &Path, modelos: &[&Modelo]) -> (u64, u64) {
    modelos.iter().fold((0, 0), |(hay, total), modelo| {
        let esperado = modelo.bytes.unwrap_or(0);
        let archivo = base.join(&modelo.carpeta).join(&modelo.archivo);
        let parte = base.join(&modelo.carpeta).join(format!("{}.part", modelo.archivo));
        let tiene = std::fs::metadata(archivo)
            .or_else(|_| std::fs::metadata(parte))
            .map(|m| m.len())
            .unwrap_or(0);
        let cuenta = if esperado > 0 {
            tiene.min(esperado)
        } else {
            tiene
        };
        (hay + cuenta, total + esperado)
    })
}

/// La carpeta de los scripts: `ia-local/` junto al programa (lo que deja
/// el instalador de Komunta) o, en una copia del repositorio, la
/// `scripts/ia-local` más cercana subiendo desde el programa.
pub fn scripts() -> Option<PathBuf> {
    if let Some(ruta) = std::env::var_os("KOMUNTA_IA_LOCAL_SCRIPTS") {
        return Some(PathBuf::from(ruta));
    }
    let programa = std::env::current_exe().ok()?;
    let junto = programa.parent()?.join("ia-local");
    if junto.join("perfiles.json").is_file() {
        return Some(junto);
    }
    programa
        .ancestors()
        .map(|carpeta| carpeta.join("scripts").join("ia-local"))
        .find(|carpeta| carpeta.join("perfiles.json").is_file())
}

/// La tarjeta NVIDIA que ve `nvidia-smi`.
#[derive(Clone, Debug, PartialEq)]
pub struct Tarjeta {
    /// Su nombre.
    pub nombre: String,
    /// Su memoria, en GB.
    pub vram_gb: f64,
}

/// La primera tarjeta NVIDIA, si la hay.
pub fn tarjeta() -> Option<Tarjeta> {
    let mut orden = Command::new("nvidia-smi");
    orden.args([
        "--query-gpu=name,memory.total",
        "--format=csv,noheader,nounits",
    ]);
    sin_ventana(&mut orden);
    let salida = orden.output().ok()?;
    if !salida.status.success() {
        return None;
    }
    leer_tarjeta(&String::from_utf8_lossy(&salida.stdout))
}

/// Una línea de `nvidia-smi`: `NVIDIA GeForce RTX 3060, 12288`.
fn leer_tarjeta(texto: &str) -> Option<Tarjeta> {
    let linea = texto.lines().next()?;
    let (nombre, memoria) = linea.rsplit_once(',')?;
    let mib: f64 = memoria.trim().parse().ok()?;
    Some(Tarjeta {
        nombre: nombre.trim().to_owned(),
        vram_gb: (mib / 1024.0 * 10.0).round() / 10.0,
    })
}

/// El perfil para tantos GB de tarjeta, como lo elige el script.
pub fn perfil_para(vram_gb: f64) -> &'static str {
    match vram_gb {
        v if v >= 22.0 => "24gb",
        v if v >= 15.0 => "16gb",
        v if v >= 11.0 => "12gb",
        v if v >= 7.0 => "8gb",
        _ => "cpu",
    }
}

/// La carpeta donde se instala por defecto: `KomuntaIA` en la del usuario.
pub fn carpeta_por_defecto() -> PathBuf {
    let casa = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    casa.join("KomuntaIA")
}

/// Qué se le pide al script.
#[derive(Clone, Debug, PartialEq)]
pub enum Encargo {
    /// Todo, con este perfil; y la voz en euskera si se pide.
    Instalar {
        /// El perfil.
        perfil: String,
        /// Con la voz en euskera.
        voz: bool,
    },
    /// Solo la voz en euskera.
    SoloVoz,
    /// Solo estos paquetes de modelos, en un ComfyUI que ya había.
    SoloModelos {
        /// La carpeta de ese ComfyUI, la que tiene `main.py`.
        comfy: PathBuf,
        /// Los paquetes, por id.
        paquetes: Vec<String>,
    },
}

/// La orden que lanza el script para `encargo`.
pub fn orden(scripts: &Path, carpeta: &Path, datos: &Path, encargo: &Encargo) -> Command {
    let mut orden;
    if cfg!(windows) {
        orden = Command::new("powershell.exe");
        orden.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ]);
        orden.arg(scripts.join("instalar.ps1"));
        orden.arg("-Carpeta").arg(carpeta);
        match encargo {
            Encargo::Instalar { perfil, voz } => {
                orden.args(["-Perfil", perfil]);
                if *voz {
                    orden.arg("-VocesEuskera");
                }
            }
            Encargo::SoloVoz => {
                orden.arg("-SoloVoz");
            }
            Encargo::SoloModelos { comfy, paquetes } => {
                orden.arg("-SoloModelos").arg("-Comfy").arg(comfy);
                orden.arg("-Paquetes").arg(paquetes.join(","));
            }
        }
    } else {
        orden = Command::new("bash");
        orden.arg(scripts.join("instalar.sh"));
        orden.arg("--carpeta").arg(carpeta);
        match encargo {
            Encargo::Instalar { perfil, voz } => {
                orden.args(["--perfil", perfil]);
                if *voz {
                    orden.arg("--voces-euskera");
                }
            }
            Encargo::SoloVoz => {
                orden.arg("--solo-voz");
            }
            Encargo::SoloModelos { comfy, paquetes } => {
                orden.arg("--solo-modelos").arg("--comfy").arg(comfy);
                orden.arg("--paquetes").arg(paquetes.join(","));
            }
        }
        // El script de Linux busca los datos de Komunta aquí.
        orden.env("KOMUNTA_DATOS", datos);
    }
    sin_ventana(&mut orden);
    orden
}

/// Lo que cuenta el script mientras trabaja.
#[derive(Clone, Debug, PartialEq)]
pub enum Evento {
    /// Empieza un paso (`==> texto`).
    Paso(String),
    /// Una línea cualquiera: la última se enseña bajo la barra.
    Linea(String),
    /// Terminó: bien, o por qué no.
    Fin(Result<(), String>),
}

/// Lee una línea de la salida del script.
pub fn leer_linea(linea: &str) -> Option<Evento> {
    let limpia = quitar_colores(linea);
    let limpia = limpia.trim();
    if limpia.is_empty() {
        return None;
    }
    Some(match limpia.strip_prefix("==> ") {
        Some(paso) => Evento::Paso(paso.trim().to_owned()),
        None => Evento::Linea(limpia.to_owned()),
    })
}

/// Sin las secuencias de color de la terminal (`instalar.sh` las pone).
fn quitar_colores(texto: &str) -> String {
    let mut fuera = String::with_capacity(texto.len());
    let mut caracteres = texto.chars().peekable();
    while let Some(c) = caracteres.next() {
        if c == '\u{1b}' {
            if caracteres.peek() == Some(&'[') {
                caracteres.next();
                for siguiente in caracteres.by_ref() {
                    if siguiente.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
        } else {
            fuera.push(c);
        }
    }
    fuera
}

/// El script en marcha.
pub struct Trabajo {
    hijo: Child,
}

impl Trabajo {
    /// Lanza `orden` y llama a `avisar` con cada paso y línea, en hilos
    /// propios, hasta [`Evento::Fin`].
    pub fn lanzar(
        mut orden: Command,
        avisar: impl Fn(Evento) + Send + Sync + 'static,
    ) -> Result<Self, String> {
        orden
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // Su propio grupo, para pararlo con todo lo que lance.
            orden.process_group(0);
        }
        let mut hijo = orden
            .spawn()
            .map_err(|error| format!("no se pudo lanzar el instalador: {error}"))?;
        let avisar = std::sync::Arc::new(avisar);
        let mut lectores = Vec::new();
        if let Some(salida) = hijo.stdout.take() {
            let avisar = std::sync::Arc::clone(&avisar);
            lectores.push(std::thread::spawn(move || leer(salida, &*avisar)));
        }
        if let Some(errores) = hijo.stderr.take() {
            let avisar = std::sync::Arc::clone(&avisar);
            lectores.push(std::thread::spawn(move || leer(errores, &*avisar)));
        }
        let _ = lectores;
        Ok(Self { hijo })
    }

    /// El número de proceso, para esperarlo o pararlo desde otro hilo.
    pub fn id(&self) -> u32 {
        self.hijo.id()
    }

    /// Espera a que termine.
    pub fn esperar(mut self) -> Result<(), String> {
        let estado = self
            .hijo
            .wait()
            .map_err(|error| format!("el instalador se perdió: {error}"))?;
        if estado.success() {
            Ok(())
        } else {
            Err(match estado.code() {
                Some(codigo) => format!("el instalador terminó con el código {codigo}"),
                None => "el instalador se paró".to_owned(),
            })
        }
    }
}

fn leer(flujo: impl std::io::Read, avisar: &dyn Fn(Evento)) {
    for linea in BufReader::new(flujo).split(b'\n').map_while(Result::ok) {
        if let Some(evento) = leer_linea(&String::from_utf8_lossy(&linea)) {
            avisar(evento);
        }
    }
}

/// Para el proceso `id` y todo lo que lanzó (curl, pip, Ollama). Lo bajado
/// se queda: el script sigue donde lo dejó la próxima vez.
pub fn parar(id: u32) {
    let mut orden = if cfg!(windows) {
        let mut orden = Command::new("taskkill");
        orden.args(["/T", "/F", "/PID", &id.to_string()]);
        orden
    } else {
        let mut orden = Command::new("kill");
        orden.args(["-TERM", "--", &format!("-{id}")]);
        orden
    };
    sin_ventana(&mut orden);
    let _ = orden.status();
}

/// En Windows, sin abrir una consola negra encima de Komunta.
fn sin_ventana(orden: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        orden.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = orden;
}

/// La carpeta de la instalación que se puede borrar entera: la que tiene
/// `ComfyUI`, `venv` y el script de arranque que deja el instalador. Así
/// nunca se borra otra cosa por un `ia-local.json` mal escrito.
pub fn carpeta_instalada(comfy: &Path) -> Option<PathBuf> {
    let carpeta = comfy.parent()?;
    let es = comfy.file_name().is_some_and(|nombre| nombre == "ComfyUI")
        && carpeta.join("venv").is_dir()
        && (carpeta.join("arrancar-comfyui.bat").is_file()
            || carpeta.join("arrancar-comfyui.sh").is_file());
    es.then(|| carpeta.to_path_buf())
}

/// Lo que ocupa una carpeta, recorriéndola.
pub fn tamano(carpeta: &Path) -> u64 {
    let Ok(entradas) = std::fs::read_dir(carpeta) else {
        return 0;
    };
    entradas
        .flatten()
        .map(|entrada| match entrada.file_type() {
            Ok(tipo) if tipo.is_dir() => tamano(&entrada.path()),
            Ok(tipo) if tipo.is_file() => entrada.metadata().map(|m| m.len()).unwrap_or(0),
            _ => 0,
        })
        .sum()
}

/// GB con una cifra decimal, para los textos.
pub fn gb(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1e9)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn perfiles() -> Perfiles {
        let ruta = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../scripts/ia-local");
        Perfiles::leer(&ruta).unwrap()
    }

    #[test]
    fn the_repositorys_profiles_read_and_add_up() {
        let perfiles = perfiles();
        for id in ORDEN {
            assert!(perfiles.perfiles.contains_key(id), "{id}");
        }
        let doce: u64 = perfiles
            .modelos("12gb")
            .iter()
            .filter_map(|m| m.bytes)
            .sum();
        let dieciseis: u64 = perfiles
            .modelos("16gb")
            .iter()
            .filter_map(|m| m.bytes)
            .sum();
        assert!(doce > 30_000_000_000 && dieciseis > doce);
        // El paquete con token (LTX) nunca entra.
        assert!(
            perfiles
                .modelos("24gb")
                .iter()
                .all(|m| !m.archivo.contains("ltx"))
        );
    }

    #[test]
    fn a_models_step_names_its_package() {
        let perfiles = perfiles();
        let wan = &perfiles.paquetes["wan22_5b"];
        let paso = format!("Modelos: {} [{}]", wan.nombre, wan.licencia);
        assert_eq!(
            perfiles.paquete_del_paso(&paso).map(|p| &p.nombre),
            Some(&wan.nombre)
        );
        assert!(perfiles.paquete_del_paso("ComfyUI").is_none());
    }

    #[test]
    fn what_is_downloaded_is_measured_on_disk() {
        let carpeta = std::env::temp_dir().join(format!("komunta-bajado-{}", std::process::id()));
        let modelos = [
            Modelo {
                carpeta: "vae".into(),
                archivo: "a.safetensors".into(),
                bytes: Some(10),
            },
            Modelo {
                carpeta: "vae".into(),
                archivo: "b.safetensors".into(),
                bytes: Some(30),
            },
        ];
        let lista: Vec<&Modelo> = modelos.iter().collect();
        assert_eq!(bajado(&carpeta, &lista), (0, 40));
        let vae = carpeta.join("ComfyUI/models/vae");
        std::fs::create_dir_all(&vae).unwrap();
        std::fs::write(vae.join("a.safetensors"), [0u8; 10]).unwrap();
        std::fs::write(vae.join("b.safetensors"), [0u8; 5]).unwrap();
        assert_eq!(bajado(&carpeta, &lista), (15, 40));
        std::fs::remove_dir_all(&carpeta).unwrap();
    }

    #[test]
    fn a_comfyui_of_ones_own_gets_only_what_it_cannot_do_yet() {
        let base = std::env::temp_dir().join(format!("komunta-faltan-{}", std::process::id()));
        let perfiles = perfiles();
        let flujos = crate::flujo::todos(None);
        let faltan = || paquetes_que_faltan(&perfiles, "12gb", &flujos, &base);
        let poner = |id: &str| {
            let flujo = flujos.iter().find(|f| f.meta.id == id).unwrap();
            for modelo in &flujo.meta.modelos {
                let ruta = base.join(modelo);
                std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
                std::fs::write(ruta, "x").unwrap();
            }
        };
        assert_eq!(faltan(), ["wan22_5b", "z_image", "utilidades"]);
        poner("flux2_klein_4b");
        poner("wan22_5b_texto");
        assert_eq!(faltan(), ["utilidades"]);
        let utilidades: Vec<&Modelo> = perfiles.paquetes["utilidades"].modelos.iter().collect();
        let (_, total) = bajado_en(&base, &utilidades);
        assert_eq!(por_bajar(&base, &utilidades), total);
        poner("ampliar_imagen");
        assert_eq!(faltan(), ["utilidades"]);
        assert_eq!(por_bajar(&base, &utilidades), total - utilidades[0].bytes.unwrap());
        poner("interpolar_video");
        poner("quitar_fondo");
        assert!(faltan().is_empty());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn nvidia_smi_lines_and_profiles() {
        let tarjeta = leer_tarjeta("NVIDIA GeForce RTX 3060, 12288\n").unwrap();
        assert_eq!(tarjeta.nombre, "NVIDIA GeForce RTX 3060");
        assert_eq!(tarjeta.vram_gb, 12.0);
        assert_eq!(perfil_para(tarjeta.vram_gb), "12gb");
        assert_eq!(perfil_para(16.0), "16gb");
        assert_eq!(perfil_para(24.0), "24gb");
        assert_eq!(perfil_para(6.0), "cpu");
        assert!(leer_tarjeta("").is_none());
    }

    #[test]
    fn script_lines_become_steps() {
        assert_eq!(
            leer_linea("\u{1b}[36m==> ComfyUI\u{1b}[0m"),
            Some(Evento::Paso("ComfyUI".into()))
        );
        assert_eq!(
            leer_linea("    bajando x (9.3 GB)..."),
            Some(Evento::Linea("bajando x (9.3 GB)...".into()))
        );
        assert_eq!(leer_linea("   "), None);
    }

    #[test]
    fn only_an_installers_folder_may_be_deleted() {
        let raiz = std::env::temp_dir().join(format!("komunta-borrar-{}", std::process::id()));
        let comfy = raiz.join("ComfyUI");
        std::fs::create_dir_all(&comfy).unwrap();
        assert_eq!(carpeta_instalada(&comfy), None);
        std::fs::create_dir_all(raiz.join("venv")).unwrap();
        std::fs::write(raiz.join("arrancar-comfyui.bat"), "").unwrap();
        assert_eq!(carpeta_instalada(&comfy), Some(raiz.clone()));
        assert_eq!(carpeta_instalada(&raiz.join("otra")), None);
        std::fs::remove_dir_all(&raiz).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn a_script_runs_reports_and_ends() {
        let mut orden = Command::new("sh");
        orden.args(["-c", "echo '==> Paso uno'; echo hola; exit 3"]);
        let vistos = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let copia = std::sync::Arc::clone(&vistos);
        let trabajo = Trabajo::lanzar(orden, move |e| copia.lock().unwrap().push(e)).unwrap();
        let fin = trabajo.esperar();
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(fin.unwrap_err().contains('3'));
        let vistos = vistos.lock().unwrap();
        assert!(vistos.contains(&Evento::Paso("Paso uno".into())));
        assert!(vistos.contains(&Evento::Linea("hola".into())));
    }
}
