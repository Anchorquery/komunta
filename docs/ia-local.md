# IA local: vídeo, imagen y agente en tu ordenador

Komunta puede generar y mejorar material con IA **en tu propio ordenador**,
con modelos open-source y sin pagar por uso. Si lo local no puede (ComfyUI
apagado, faltan modelos o la tarjeta no da para más), usa la **API de Google**
como respaldo, siempre preguntando antes.

| Qué | En local (por defecto) | Respaldo por API |
|---|---|---|
| Texto a vídeo e imagen a vídeo | Wan 2.2 (TI2V 5B o A14B a 4 pasos) en ComfyUI | Gemini Omni 1.2 Flash |
| Texto a imagen | Z-Image Turbo en ComfyUI | Nano Banana 3 |
| Ampliar imagen o vídeo (2× o 4×) | Real-ESRGAN x4 en ComfyUI | no hay |
| Más fluidez o cámara lenta (interpolar) | FILM en ComfyUI | no hay |
| Quitar el fondo de una imagen | BiRefNet en ComfyUI | no hay |
| Cerebro del agente | Qwen 3.5 (u otro) en Ollama | Gemini, Claude o GPT, como hasta ahora |
| Voz en off en euskera (lector) | Maider (HiTZ, VITS) con `-VocesEuskera` | no hay |

Todos los modelos locales de serie tienen licencia Apache-2.0, MIT o BSD, y
se pueden usar en trabajos para clientes. LTX-2.5 es opcional y tiene su propia
licencia (LTX-2 Community: gratis por debajo de 10 M$ de facturación anual).
Se han dejado fuera a propósito HunyuanVideo 1.5 y MiniMax H3, porque sus
licencias excluyen la Unión Europea.

## Instalar desde la app (lo normal)

Komunta trae el instalador dentro (carpeta `ia-local` junto al programa). En
**Ajustes › Montaje e IA › IA local**:

1. Komunta dice qué tarjeta tienes y qué perfil le va. Elige el perfil (por
   defecto, el recomendado) y mira el espacio que hace falta y el que hay.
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
| `cpu` | sin tarjeta útil | por API | por API | `qwen3.5:4b` | 0,1 GB |
| `8gb` | RTX 3060 Ti, 4060... | Wan 2.2 5B (con `--lowvram`) | Z-Image Turbo | `qwen3.5:4b` | 39 GB |
| `12gb` | RTX 3060 12 GB, 4070... | Wan 2.2 5B | Z-Image Turbo | `qwen3.5:9b` | 39 GB |
| `16gb` | RTX 4060 Ti 16 GB, 4080, 5070 Ti... | Wan 2.2 A14B a 4 pasos (y 5B) | Z-Image Turbo | `qwen3.5:9b` | 101 GB |
| `24gb` | RTX 3090, 4090, 5090... | Wan 2.2 A14B (y LTX-2.5 con `-Ltx`) | Z-Image Turbo | `qwen3.5:27b` | 101 GB (141 con LTX) |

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

No hay que tocar nada más. Pídeselo al asistente con tus palabras:

- «Genera un plano recurso de 5 segundos de una oficina luminosa con gente trabajando.»
- «Anima el fotograma del segundo 12: que la cámara se acerque despacio.»
- «Haz una imagen vertical para la portada con el texto "Jornadas 2027".»
- «Amplía el clip c4 a 4×, que se ve pixelado.»
- «Pon el clip c7 a cámara lenta suave.»
- «Quita el fondo al logo y ponlo arriba a la derecha.»

El agente usa la familia de herramientas **generativa**:

| Herramienta | Qué hace |
|---|---|
| `ia_local_estado` | si ComfyUI está en marcha, tarjeta y memoria, flujos y qué modelos les faltan |
| `generar_video` | clip de 1 a 5 s desde un texto, o desde una imagen, un clip o **el fotograma de un segundo del proyecto** |
| `generar_imagen` | imagen horizontal, vertical o cuadrada (por defecto, la forma del proyecto) |
| `ampliar_resolucion` | imagen o vídeo a 2× o 4× |
| `interpolar_fotogramas` | más fotogramas: más fluido, o cámara lenta con `camara_lenta` |
| `quitar_fondo_imagen` | PNG transparente (para el vídeo de una persona ya está el recorte de `clip_mask`) |

Cada una **pide permiso** antes de empezar, porque trae un archivo al proyecto,
y dice si irá en local o por la API (con coste). Lo generado se guarda en
`<proyecto>/generado/` y entra en **Medios**; el agente lo pone en la línea de
tiempo con `clip_add` y lo revisa con `ver_fotograma`. Si ComfyUI no está en
marcha, Komunta lo arranca con `arrancar-comfyui` y espera hasta 2 minutos.

**Tiempos.** Un clip de 5 s tarda varios minutos, según la tarjeta y el
flujo; una imagen con Z-Image Turbo, segundos. Mientras tanto el turno del
agente espera. El botón **Parar** del panel corta el trabajo en ComfyUI.

**Memoria de vídeo compartida.** Ollama y ComfyUI usan la misma tarjeta.
Ollama suelta el modelo a los 5 minutos sin uso, y ComfyUI descarga a la RAM lo
que no cabe, así que funciona; pero con 8-12 GB lo más rápido es que el agente
vaya por API (`-AgenteEnApi`) y la tarjeta quede para generar.

## Ajustes › Montaje e IA › IA local

La misma página de Ajustes donde se eligen las API tiene, al final, la sección
**IA local**:

- **Estado**: perfil instalado, cuántos flujos tienen ya sus modelos y el
  modelo del agente. Se lee de `ia-local.json` y de la carpeta de ComfyUI, sin
  llamar a la red. Si no está instalado, dice qué ejecutar.
- **Agente**: «Piensa con la API elegida arriba» o «Piensa en local con
  Ollama». Cambia `agente_local`; vale para la siguiente conversación.
- **Si lo local no puede**: usar Google (pregunta antes, cuesta) o nada.
  Cambia `respaldo.api`.
- Botones **Arrancar ComfyUI**, **Abrir ComfyUI** (en el navegador) y
  **Flujos propios** (abre la carpeta de los flujos del equipo).

## Voz en euskera

Para la voz en off, el lector de Komunta (Kokoro, Pocket, Chatterbox) no habla
euskera. Con `-VocesEuskera` (`--voces-euskera` en Linux) el instalador añade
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

## `ia-local.json`

Está en `%LOCALAPPDATA%\app.komunta.editor\ia-local\ia-local.json` (Windows) o
`~/.local/share/app.komunta.editor/ia-local/ia-local.json` (Linux). La variable
`KOMUNTA_IA_LOCAL` puede apuntar a otro. Sin archivo, Komunta busca ComfyUI en
`127.0.0.1:8188` y usa Google de respaldo.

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

- `comfy.carpeta` sirve para saber qué modelos hay sin preguntar a ComfyUI: un
  flujo al que le falta un modelo no se elige.
- `flujos` fija el flujo de cada cosa. Sin él, Komunta elige el más exigente que
  quepa en la tarjeta y tenga sus modelos.
- `respaldo.api`: `"ninguna"` para no usar nunca la API. La clave de Google es la
  misma de Ajustes › Montaje e IA. Google cambia los nombres de sus modelos a
  menudo: si uno deja de existir, se cambia aquí.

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
  `/history`, `/upload/image`, `/view`, `/interrupt`), los flujos con huecos, la
  elección de flujo por tarjeta y modelos, y el respaldo de Google (API
  Interactions para vídeo y `generateContent` para imagen). Se prueba sin
  ventana; hay una prueba contra un ComfyUI de verdad
  (`KOMUNTA_COMFY_PRUEBA=http://127.0.0.1:8188 cargo test -p generativo -- --ignored`).
- `src/crates/generativo/flujos/*.json`: los 9 flujos de serie, solo con nodos
  nativos de ComfyUI (0.47), validados contra su API.
- `src/crates/concat/src/panes/asistente_generativo.rs`: las herramientas del
  agente; `asistente_ia.rs` elige Ollama cuando `ia-local.json` lo dice.
- `scripts/ia-local/`: `perfiles.json` (paquetes de modelos con sus URL y
  tamaños, y los perfiles) y los dos instaladores, que lo leen.

## Si algo falla

- **«ComfyUI no contesta»**: lanza `arrancar-comfyui` a mano y mira el error
  en su ventana. Lo normal es un PyTorch sin CUDA: vuelve a ejecutar el
  instalador.
- **«ComfyUI no acepta el flujo... modelo sin descargar»**: vuelve a ejecutar
  el instalador con tu perfil.
- **«CUDA out of memory»**: baja de perfil (`-Perfil 8gb` añade `--lowvram`), cierra
  otros programas que usen la tarjeta, o pide clips más cortos.
- **El agente local no usa bien las herramientas**: prueba un modelo mayor
  (`ollama pull qwen3.5:27b` y cámbialo en `ia-local.json`) o vuelve a la API.
