# IA local: vídeo, imagen y agente en tu ordenador

Komunta puede generar y mejorar material con IA **en tu propio ordenador**,
con modelos open-source y sin pagar por uso. La **API de Google** también
puede hacer vídeos e imágenes, pero cuesta dinero y solo se usa si se pide: si
lo local falla (ComfyUI apagado, faltan modelos, la tarjeta no da para más),
Komunta dice por qué y no se cambia a Google por su cuenta.

| Qué | En local (por defecto) | Con Google, si se pide |
|---|---|---|
| Texto a vídeo e imagen a vídeo | Wan 2.2 (TI2V 5B o A14B a 4 pasos) en ComfyUI | Gemini Omni 1.2 Flash |
| Texto a imagen | Z-Image Turbo o FLUX.2 Klein 4B en ComfyUI | Nano Banana 3 |
| Ampliar imagen o vídeo (2× o 4×) | Real-ESRGAN x4 en ComfyUI | no hay |
| Más fluidez o cámara lenta (interpolar) | FILM en ComfyUI | no hay |
| Quitar el fondo de una imagen | BiRefNet en ComfyUI | no hay |
| Cerebro del agente | Qwen 3.5 (u otro) en Ollama | Gemini, o la API con la que se planifica el montaje |
| Plan del montaje y descripción de los clips | el mismo modelo de Ollama | las IA de Ajustes › Montaje e IA |
| Voz en off en español | Davefx (Piper), se descarga en Ajustes › Voz | no hay |
| Voz en off en euskera | Maider (HiTZ, VITS), la pone el instalador | no hay |

Todos los modelos de vídeo, imagen y utilidades de serie tienen licencia
Apache-2.0, MIT o BSD, y se pueden usar en trabajos para clientes. LTX-2.5 es
opcional y tiene su propia licencia (LTX-2 Community: gratis por debajo de
10 M$ de facturación anual).
Se han dejado fuera a propósito HunyuanVideo 1.5 y MiniMax H3, porque sus
licencias excluyen la Unión Europea.

## Instalar desde la app (lo normal)

Komunta trae el instalador dentro (carpeta `ia-local` junto al programa). En
**Ajustes › Montaje e IA › IA local**:

1. Komunta dice qué tarjeta tienes y qué perfil le va. Elige el perfil (por
   defecto, el recomendado) y mira el espacio que hace falta y el que hay.
   **Elegir carpeta…** la pone en otro disco: se instala en una subcarpeta
   `KomuntaIA` de la que elijas, y Komunta se acuerda de cuál es. El botón
   desaparece cuando ya está instalada. Si no cabe, no se puede instalar: elige
   otra carpeta o un perfil más pequeño.
2. Pulsa **Instalar IA local**. Sale un paso cada vez («ComfyUI», «Modelos:
   Wan 2.2...»), con barra en las descargas de modelos y la última línea del
   instalador. Se puede seguir usando Komunta mientras tanto.
3. **Cancelar** lo para; lo bajado se queda y **Actualizar / reanudar** sigue
   donde iba. Ese mismo botón, con un perfil más alto, añade los modelos de más
   calidad.
4. **Añadir voz en euskera** instala solo la voz Maider.
5. **Desinstalar** (pide un segundo clic) borra la carpeta de la instalación,
   `ia-local.json` y la voz, y quita el modelo de Ollama. Ollama y los flujos
   propios del equipo se quedan.

Por debajo lanza el mismo `instalar.ps1` que se puede usar a mano (abajo).

### Si ya tienes ComfyUI

Pulsa **Ya tengo ComfyUI…** en la misma sección y elige su carpeta (la que
tiene `main.py` y `models`) o la que la contiene, como en la versión portátil.
Komunta lo apunta en `ia-local.json` y no instala nada encima:

- Para arrancarlo usa el `.bat` (`.sh` en Linux) que lance `main.py` y esté
  junto a la carpeta de ComfyUI o dentro de ella. Prefiere uno hecho por ti a
  los `run_…` de la versión portátil, y deja para el final el que trabaja sin
  tarjeta. Si no encuentra ninguno, ábrelo tú antes de generar.
- Usa los modelos que ya tengas, si son los de algún flujo. Los flujos
  preferidos de la instalación anterior se olvidan.
- Si le falta algún modelo de tu perfil, sale el botón **Descargar los que
  faltan**, con lo que ocupan. Los baja a esa carpeta sin tocar los archivos
  que ya estén, y no baja un modelo que solo haría lo que otro tuyo ya hace
  (con FLUX Klein no hace falta Z-Image).

## Instalar a mano

Hace falta una tarjeta NVIDIA (o AMD, con `-Amd`). En Windows, desde la
carpeta del repositorio y sin permisos de administrador:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\ia-local\instalar.ps1
```

En Linux:

```sh
scripts/ia-local/instalar.sh
```

El instalador hace todo esto él solo:

1. Mira tu tarjeta con `nvidia-smi` y elige un **perfil** (ver tabla).
2. Instala **uv**, que trae Python 3.13 y un entorno propio, y en él
   **ComfyUI** y **PyTorch** para CUDA 13 (o ROCm, o CPU).
3. Baja los **modelos** del perfil desde los repositorios oficiales de
   Comfy-Org y Lightricks (con reanudación: si se corta, vuelve a lanzarlo).
4. Instala **Ollama** y baja el modelo de lenguaje del agente.
5. Escribe `arrancar-comfyui.bat` (o `.sh`) y **`ia-local.json`**, que es lo
   que Komunta lee: dónde está ComfyUI, cómo arrancarlo, qué flujos usar y
   qué modelo de Ollama.

Se puede lanzar otra vez para actualizar: lo que ya está bien no se baja de
nuevo.

| Perfil | Tarjeta | Vídeo | Imagen | Agente (Ollama) | Descarga |
|---|---|---|---|---|---|
| `cpu` | sin tarjeta útil | solo con Google | solo con Google | `qwen3.5:4b` | 0,1 GB |
| `8gb` | RTX 3060 Ti, 4060... | Wan 2.2 5B (con `--lowvram`) | Z-Image Turbo | `qwen3.5:4b` | 39 GB |
| `12gb` | RTX 3060 12 GB, 4070... | Wan 2.2 5B | Z-Image Turbo | `qwen3.5:9b` | 39 GB |
| `16gb` | RTX 4060 Ti 16 GB, 4080, 5070 Ti... | Wan 2.2 A14B a 4 pasos (y 5B) | Z-Image Turbo | `qwen3.5:9b` | 101 GB |
| `24gb` | RTX 3090, 4090, 5090... | Wan 2.2 A14B (y LTX-2.5 con `-Ltx`) | Z-Image Turbo | `qwen3.5:27b` | 101 GB (141 con LTX) |

El instalador no baja **FLUX.2 Klein 4B**. Para usarlo, pon en la carpeta
`models` de ComfyUI `diffusion_models/flux-2-klein-4b.safetensors`,
`text_encoders/qwen_3_4b.safetensors` (el mismo de Z-Image) y
`vae/flux2-vae.safetensors`. Su flujo es `flux2_klein_4b`, pensado para 12 GB.
Komunta lo elige solo si no hay un flujo de imagen fijado; el instalador deja
fijado `z_image_turbo`, así que en ese caso cámbialo en `flujos.imagen` de
`ia-local.json` o pídeselo al agente por su id.

Opciones útiles:

| Windows | Linux | Para qué |
|---|---|---|
| `-Perfil 16gb` | `--perfil 16gb` | elegir perfil a mano |
| `-Carpeta D:\KomuntaIA` | `--carpeta /datos/ia` | instalar en otro disco (por defecto `KomuntaIA` en tu usuario) |
| `-Ltx -HfToken hf_...` | `--ltx --hf-token hf_...` | añadir LTX-2.5 (hay que pedir acceso en Hugging Face) |
| `-AgenteEnApi` | `--agente-en-api` | el agente sigue con Gemini o Claude; Ollama queda instalado |
| `-SinOllama`, `-SinModelos` | `--sin-ollama`, `--sin-modelos` | saltar partes |
| `-VocesEuskera` | `--voces-euskera` | añadir la voz en euskera «Maider» al lector (ver abajo) |
| | `--simular` | ver qué bajaría y cuánto ocupa, sin instalar nada |

## Usarlo en Komunta

### Crear con IA, sin el asistente

Con un proyecto abierto, el botón de la película de la barra de arriba, entre
el del montaje y el del asistente, abre **Crear con IA**. Escribe qué quieres
ver, elige imagen o vídeo, la forma, la duración (de 1 a 5 s) y dónde se hace:
**En este ordenador** o **Con Google (cuesta dinero)**. Google hay que elegirlo
cada vez: la ventana no lo deja puesto. Se puede cerrar y seguir trabajando;
al abrirla otra vez se ve cómo va, y **Detener** lo corta. Lo que sale va a
**Medios**. Hace imágenes y vídeos desde un texto; para partir de una imagen,
ampliar o quitar fondos, pídeselo al asistente.

### Con el asistente

Pídeselo con tus palabras:

- «Genera un plano recurso de 5 segundos de una oficina luminosa con gente trabajando.»
- «Anima el fotograma del segundo 12: que la cámara se acerque despacio.»
- «Haz una imagen vertical para la portada con el texto "Jornadas 2027".»
- «Amplía el clip c4 a 4×, que se ve pixelado.»
- «Pon el clip c7 a cámara lenta suave.»
- «Quita el fondo al logo y ponlo arriba a la derecha.»
- «Lee este párrafo en euskera y ponlo debajo de los planos.»

El agente usa la familia de herramientas **generativa**:

| Herramienta | Qué hace |
|---|---|
| `ia_local_estado` | si ComfyUI está en marcha, tarjeta y memoria, flujos y qué modelos les faltan |
| `generar_video` | clip de 1 a 5 s desde un texto, o desde una imagen, un clip o **el fotograma de un segundo del proyecto** |
| `generar_imagen` | imagen horizontal, vertical o cuadrada (por defecto, la forma del proyecto) |
| `ampliar_resolucion` | imagen o vídeo a 2× o 4× |
| `interpolar_fotogramas` | más fotogramas: más fluido, o cámara lenta con `camara_lenta` |
| `quitar_fondo_imagen` | PNG transparente (para el vídeo de una persona ya está el recorte de `clip_mask`) |
| `voz_en_off` | lee un texto en español, euskera o inglés con una voz de este ordenador (ver «Voces») |

Todas menos `ia_local_estado` **piden permiso** antes de empezar, porque traen
un archivo al proyecto. `generar_video` y `generar_imagen` van en local salvo
que el agente pida `motor: "google"`, que tiene reservado para cuando lo local
ha fallado o lo pides tú; entonces la tarjeta del permiso dice «por la API de
Google, con coste». Las demás solo existen en local.

Lo generado se guarda en `<proyecto>/generado/` (la voz, en
`<proyecto>/audio/`) y entra en **Medios**; el agente lo pone en la línea de
tiempo con `clip_add` y lo revisa con `ver_fotograma`.

**Arranque.** Si ComfyUI no está en marcha y Komunta sabe cómo arrancarlo, lo
arranca y espera hasta 10 minutos: la primera vez, desde un disco lento, tarda
varios. Si se cierra antes de contestar, lo dice enseguida.

**Vídeos largos al ampliar.** Un vídeo que no cabe en la memoria de una vez se
amplía por tramos de hasta unos 3 GB y luego se unen, con el sonido del
original entero, sin cortes. Los tramos se guardan en `output/komunta/` de
ComfyUI y se borran al acabar si Komunta sabe dónde está su carpeta; con un
ComfyUI de otro equipo hay que borrarlos a mano.

**Tiempos.** En una tarjeta de 12 GB, cuenta con unos 10 minutos por cada 2 s
de vídeo. Una imagen tarda unos minutos la primera vez, mientras se carga el
modelo. Cada trabajo de ComfyUI tiene un tope de 90 minutos. El turno del
agente espera, pero ese rato no gasta su límite de tiempo. **Parar** corta el
trabajo en ComfyUI, o la espera a que arranque; una petición a Google ya hecha
no se puede cortar.

**Memoria de vídeo compartida.** Ollama y ComfyUI usan la misma tarjeta. Con
el agente en local, Ollama suelta su modelo antes de generar y ComfyUI los
suyos al acabar, y cada cambio obliga a cargar de nuevo. Con 8-12 GB lo más
rápido es que el agente vaya por API (`-AgenteEnApi`) y la tarjeta quede para
generar.

## Ajustes › Montaje e IA › IA local

La misma página de Ajustes donde se eligen las API tiene, al final, la sección
**IA local**:

- **Estado**: perfil instalado, cuántos flujos tienen ya sus modelos y el
  modelo del agente. Se lee de `ia-local.json` y de la carpeta de ComfyUI, sin
  llamar a la red. Si no está instalado, ofrece instalarla o usar el ComfyUI
  que ya tengas.
- **Agente**: «Piensa con la API elegida arriba» o «Piensa en local con
  Ollama». Cambia `agente_local`; vale para la siguiente conversación.
- **Google como alternativa**: «Permitir (solo si se elige, cuesta dinero)» o
  «Nada: solo local». Permitirlo no lo usa: solo deja elegirlo. Cambia
  `respaldo.api`.
- **Ya tengo ComfyUI…** y, antes de instalar, **Elegir carpeta…** (ver
  «Instalar desde la app»).
- Botones **Arrancar ComfyUI**, **Abrir ComfyUI** (en el navegador) y
  **Flujos propios** (abre la carpeta de los flujos del equipo).

## Voces

La voz en off se hace en **Texto a voz** o con la herramienta `voz_en_off` del
asistente, siempre en este ordenador:

| Idioma | Voz | Cómo se instala |
|---|---|---|
| Español | **Davefx (español)**, masculina, de España (Piper, entrenada con grabaciones CC0) | se descarga en Ajustes › Voz, unos 67 MB |
| Euskera | **Maider (euskara)**, femenina (HiTZ) | con el instalador de la IA local (abajo) |
| Inglés | las de Kokoro (`voz_en_off` usa Heart) | se descarga en Ajustes › Voz |

`voz_en_off` no descarga voces: si falta la del idioma, el agente te dice que
la instales. Tampoco imita la voz de nadie.

**Copiar una voz.** «Usar voz de muestra», en Texto a voz, lee con la voz de
una grabación. Antes hay que marcar «Esta voz es mía, o su dueño me ha dado
permiso para copiarla»; sin eso no se lee con la muestra ni se guarda la voz.
Se pregunta otra vez con cada muestra.

### Voz en euskera

Con `-VocesEuskera` (`--voces-euskera` en Linux) el instalador añade
**Maider**, la voz femenina de HiTZ (VITS, en su versión para espeak-ng
`Phoonnx/vits-eu-maider-espeak-v2`): la baja, comprueba su huella SHA-256, la
convierte al formato de sherpa-onnx y la deja en
`<datos de Komunta>/tts-models/vits-eu-maider/`. Después aparece en el lector
como un modelo más, «Maider (euskara)», con su voz; no se descarga desde la
app. Para añadirla después, ejecuta el instalador otra vez solo con eso
(`-SinModelos -SinOllama -VocesEuskera`).

Antes de usarla en trabajos para clientes, revisa la licencia en la ficha del
modelo en Hugging Face. La voz masculina de HiTZ (Antton) no se incluye: usa
su propio procesador de texto (aHoTTS) en vez de espeak-ng y no la lee
sherpa-onnx. La transcripción en euskera ya estaba: Whisper `large-v3-eu` en
Ajustes › Transcriptor.

## El agente en local (Ollama)

Con `agente_local: true` en `ia-local.json` (lo pone el instalador) el panel
del asistente habla con el modelo de Ollama en vez de con Gemini o Claude: no
sale nada del ordenador y no hay cuota. El selector de modelo del panel enseña
el de Ollama. Ollama debe escuchar en `127.0.0.1:11434`, como viene. Para
volver a la API, elige «Piensa con la API» en Ajustes › Montaje e IA › IA
local (o pon `"agente_local": false`).

Los modelos pequeños se equivocan más con las herramientas que Gemini o Claude.
En tareas largas (montajes con muchos pasos) conviene la API; para encargos
concretos («pon un título», «genera un recurso») va bien en local.

## El montaje en local (Ollama)

En Ajustes › Montaje e IA se puede elegir **Ollama (en este ordenador)** como
«IA que planifica» y como «Quién describe los clips». Es una elección aparte
de la del agente. Usa la dirección y el modelo de Ollama de `ia-local.json`,
sin clave ni coste.

- **No sale a la nube por su cuenta.** Con Ollama planificando no hay
  respaldo, salvo que elijas uno en «De respaldo, en orden». Con la
  descripción en «Automático», también describe Ollama; si ahí eliges otra IA,
  los fotogramas van a esa.
- **Describir** necesita un modelo que vea imágenes. Al planificar, si el
  modelo no las ve, se guía por las descripciones y las transcripciones.
- **Tiene que caber.** Lee hasta 32 768 tokens de una vez. Si el material no
  cabe, falla y lo dice, en vez de planificar con una parte. Se puede subir con
  `ia.ollama.contexto` en los ajustes del montaje, si la tarjeta da para más.

## `ia-local.json`

Está en `%LOCALAPPDATA%\app.komunta.editor\ia-local\ia-local.json` (Windows) o
`~/.local/share/app.komunta.editor/ia-local/ia-local.json` (Linux). La variable
`KOMUNTA_IA_LOCAL` puede apuntar a otro. Sin archivo, Komunta busca ComfyUI en
`127.0.0.1:8188` y deja elegir Google.

```json
{
  "perfil": "16gb",
  "comfy": {
    "url": "http://127.0.0.1:8188",
    "carpeta": "C:\\Users\\yo\\KomuntaIA\\ComfyUI",
    "arrancar": "C:\\Users\\yo\\KomuntaIA\\arrancar-comfyui.bat"
  },
  "flujos": { "video_texto": "wan22_14b_texto", "video_imagen": "wan22_14b_imagen", "imagen": "z_image_turbo" },
  "ollama": { "url": "http://127.0.0.1:11434", "modelo": "qwen3.5:9b" },
  "agente_local": true,
  "respaldo": { "api": "google", "modelo_video": "gemini-omni-1.2-flash", "modelo_imagen": "gemini-nano-banana-3" }
}
```

- `comfy.carpeta` sirve para saber qué modelos hay sin preguntar a ComfyUI. Sin
  ella, se le preguntan a ComfyUI cuando está en marcha.
- `flujos` fija el flujo de cada cosa, tenga o no sus modelos. Sin él, Komunta
  elige el más exigente que quepa en la tarjeta y tenga sus modelos.
- `respaldo.api`: `"google"` deja elegir Google; `"ninguna"` lo quita. La clave
  de Google es la misma de Ajustes › Montaje e IA. Google cambia los nombres de
  sus modelos a menudo: si uno deja de existir, se cambia aquí.

## Flujos propios del equipo

Cualquier flujo de ComfyUI se puede dar al agente:

1. Móntalo y pruébalo en ComfyUI (`http://127.0.0.1:8188`).
2. Menú › **Exportar (API)**. Sale un JSON con los nodos.
3. Cambia los valores que deben venir del pedido por **huecos**: `"$PROMPT"`,
   `"$NEGATIVO"`, `"$SEMILLA"`, `"$ANCHO"`, `"$ALTO"`, `"$FOTOGRAMAS"`,
   `"$FPS"`, `"$IMAGEN"`, `"$VIDEO"`, `"$ESCALA"`, `"$MULTIPLICADOR"` y
   `"$PREFIJO"` (este va en el `filename_prefix` del nodo que guarda).
4. Envuélvelo así y guárdalo en la carpeta `flujos` junto a `ia-local.json`:

```json
{
  "komunta": {
    "id": "mi_flujo", "tipo": "video", "entrada": "texto",
    "nombre": "Nuestro estilo de recursos", "vram_gb": 12,
    "fps": 24, "lados": [1280, 704], "maximo_segundos": 5, "multiplo_fotogramas": 4,
    "modelos": ["diffusion_models/....safetensors"]
  },
  "prompt": { "...": "lo exportado" }
}
```

`tipo`: `video`, `imagen`, `ampliar`, `interpolar` o `fondo`. `entrada`:
`texto`, `imagen` o `video`. Uno con el `id` de uno de serie lo sustituye. El
agente lo ve en `ia_local_estado` y lo puede pedir por su `id`, o se fija como
preferido en `flujos` de `ia-local.json`.

## Cómo está hecho

- `src/crates/generativo`: cliente de la API de ComfyUI (`/prompt`,
  `/history`, `/upload/image`, `/view`, `/models`, `/free`, `/interrupt`), los
  flujos con huecos, la elección de flujo por tarjeta y modelos, y Google (API
  Interactions para vídeo y `generateContent` para imagen). Se prueba sin
  ventana; hay una prueba contra un ComfyUI de verdad
  (`KOMUNTA_COMFY_PRUEBA=http://127.0.0.1:8188 cargo test -p generativo -- --ignored`).
- `src/crates/generativo/flujos/*.json`: los 10 flujos de serie, solo con nodos
  nativos de ComfyUI (0.47), validados contra su API.
- `src/crates/generativo/src/tramos.rs`: en cuántos tramos se amplía un vídeo,
  y los flujos que cortan (`Video Slice`) y unen (`ConcatenateVideo`).
- `src/crates/concat/src/panes/asistente_generativo.rs`: las herramientas del
  agente; `asistente_ia.rs` elige Ollama cuando `ia-local.json` lo dice.
- `src/crates/concat/src/panes/generar.rs`: la ventana «Crear con IA», con el
  mismo generador.
- `src/crates/montaje/src/plan/ollama.rs`: Ollama para el plan y la descripción.
- `scripts/ia-local/`: `perfiles.json` (paquetes de modelos con sus URL y
  tamaños, y los perfiles) y los dos instaladores, que lo leen.

## Si algo falla

- **«ComfyUI se cerró al arrancar»** o no contesta: lanza a mano el archivo que
  dice el mensaje (con el instalador, `arrancar-comfyui`) y mira el error en su
  ventana. Lo normal es un PyTorch sin CUDA: vuelve a ejecutar el instalador.
- **«ComfyUI no acepta el flujo... modelo sin descargar»**: vuelve a ejecutar
  el instalador con tu perfil.
- **«CUDA out of memory»**: baja de perfil (`-Perfil 8gb` añade `--lowvram`), cierra
  otros programas que usen la tarjeta, o pide clips más cortos.
- **«ollama: no responde»**: abre Ollama y vuelve a probar.
- **«ollama: el material no cabe…»**: usa menos material, o sube
  `ia.ollama.contexto` si la tarjeta da para más.
- **El agente local no usa bien las herramientas**: prueba un modelo mayor
  (`ollama pull qwen3.5:27b` y cámbialo en `ia-local.json`) o vuelve a la API.
