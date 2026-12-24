#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Komunikia
#
# Instala la IA local de Komunta en Linux y lo deja todo configurado:
# ComfyUI con PyTorch para tu tarjeta (con uv), los modelos de tu perfil
# (perfiles.json), Ollama con el modelo del agente, arrancar-comfyui.sh e
# ia-local.json, que Komunta lee. Es el gemelo de instalar.ps1.
#
#   scripts/ia-local/instalar.sh [--perfil auto|cpu|8gb|12gb|16gb|24gb]
#        [--carpeta ~/KomuntaIA] [--ltx --hf-token hf_xxx] [--amd]
#        [--sin-ollama] [--sin-modelos] [--agente-en-api] [--voces-euskera]
#        [--solo-voz] [--simular]
#        [--solo-modelos --comfy ~/ComfyUI --paquetes utilidades,z_image]
#
# --voces-euskera añade la voz en euskera «Maider» al lector de Komunta;
# --solo-voz instala solo eso. Komunta lo lanza desde Ajustes › Montaje e IA
# › IA local y lee sus pasos (las líneas «==> ...»).
#
# --solo-modelos baja esos paquetes a un ComfyUI que ya había, sin tocar los
# archivos que estén.
#
# --simular dice lo que haría (perfil, modelos, tamaño) y escribe solo
# ia-local.json, en la carpeta de KOMUNTA_DATOS si está definida.
set -euo pipefail

perfil=auto
carpeta="$HOME/KomuntaIA"
ltx=0
hf_token="${HF_TOKEN:-}"
sin_ollama=0
sin_modelos=0
agente_en_api=0
amd=0
simular=0
voces_euskera=0
solo_voz=0
solo_modelos=0
comfy_propio=""
paquetes_pedidos=""

while [ $# -gt 0 ]; do
  case "$1" in
    --perfil) perfil="$2"; shift 2 ;;
    --carpeta) carpeta="$2"; shift 2 ;;
    --ltx) ltx=1; shift ;;
    --hf-token) hf_token="$2"; shift 2 ;;
    --sin-ollama) sin_ollama=1; shift ;;
    --sin-modelos) sin_modelos=1; shift ;;
    --agente-en-api) agente_en_api=1; shift ;;
    --amd) amd=1; shift ;;
    --simular) simular=1; shift ;;
    --voces-euskera) voces_euskera=1; shift ;;
    --solo-voz) solo_voz=1; shift ;;
    --solo-modelos) solo_modelos=1; shift ;;
    --comfy) comfy_propio="$2"; shift 2 ;;
    --paquetes) paquetes_pedidos="$2"; shift 2 ;;
    -h|--help) sed -n '2,24p' "$0"; exit 0 ;;
    *) echo "opción desconocida: $1" >&2; exit 2 ;;
  esac
done

aqui=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
perfiles="$aqui/perfiles.json"
paso() { printf '\n\033[36m==> %s\033[0m\n' "$*"; }
hecho() { printf '    \033[32m%s\033[0m\n' "$*"; }
aviso() { printf '    \033[33m%s\033[0m\n' "$*"; }
# Lee perfiles.json con Python (lo hay en cualquier Linux con escritorio).
# Lo pedido va en su propia línea: un «for» no puede ir detrás de «;».
json() { python3 -c "import json,sys; d=json.load(open('$perfiles', encoding='utf-8'))
$1" "${@:2}"; }

# ── Solo la voz en euskera ────────────────────────────────────────────────
if [ "$solo_voz" = 1 ]; then
  paso "uv (gestor de Python)"
  if ! command -v uv >/dev/null 2>&1; then
    [ -x "$HOME/.local/bin/uv" ] || curl -LsSf https://astral.sh/uv/install.sh | sh
    export PATH="$HOME/.local/bin:$PATH"
  fi
  hecho "$(command -v uv)"
  paso "Voz en euskera (Maider)"
  uv run --no-project --python 3.13 --with onnx python "$aqui/voz_euskera.py" \
    --datos "${KOMUNTA_DATOS:-${XDG_DATA_HOME:-$HOME/.local/share}/app.komunta.editor}"
  hecho "listo"
  exit 0
fi

# ── Solo los modelos que faltan, en un ComfyUI que ya había ───────────────
# Nunca escribe encima de un archivo que esté: es de la persona.
if [ "$solo_modelos" = 1 ]; then
  [ -f "$comfy_propio/main.py" ] || { echo "en $comfy_propio no hay ningún ComfyUI" >&2; exit 2; }
  for id in ${paquetes_pedidos//,/ }; do
    paso "Modelos: $(json 'p=d["paquetes"][sys.argv[1]]; print(p["nombre"], "[" + p["licencia"] + "]")' "$id")"
    while IFS=$'\t' read -r sub archivo url bytes; do
      destino="$comfy_propio/models/$sub"
      if [ -f "$destino/$archivo" ]; then hecho "ya está: $archivo"; continue; fi
      mkdir -p "$destino"
      parte="$destino/$archivo.part"
      if [ ! -f "$parte" ] || [ "$(wc -c <"$parte" | tr -d ' ')" != "$bytes" ]; then
        echo "    bajando $archivo..."
        curl -sS -L --fail --retry 5 --retry-delay 5 -C - -o "$parte" "$url"
      fi
      bajado=$(wc -c <"$parte" | tr -d ' ')
      if [ "$bytes" != None ] && [ "$bajado" != "$bytes" ]; then
        rm -f "$parte"
        echo "$archivo llegó con $bajado bytes y debía tener $bytes; vuelve a intentarlo" >&2
        exit 1
      fi
      mv "$parte" "$destino/$archivo"
      hecho "listo: $archivo"
    done < <(json 'for m in d["paquetes"][sys.argv[1]]["modelos"]: print(m["carpeta"], m["archivo"], m["url"], m["bytes"], sep="\t")' "$id")
  done
  paso "Hecho"
  exit 0
fi

# ── 1. Tarjeta y perfil ─────────────────────────────────────────────────
paso "Tarjeta gráfica"
vram=0
tarjeta="ninguna NVIDIA"
if command -v nvidia-smi >/dev/null 2>&1; then
  linea=$(nvidia-smi --query-gpu=name,memory.total --format=csv,noheader,nounits | head -1 || true)
  if [ -n "$linea" ]; then
    tarjeta=$(echo "$linea" | cut -d, -f1 | xargs)
    vram=$(echo "$linea" | cut -d, -f2 | xargs | awk '{printf "%.0f", $1/1024}')
  fi
fi
hecho "$tarjeta, $vram GB"
if [ "$perfil" = auto ]; then
  if [ "$vram" -ge 22 ]; then perfil=24gb
  elif [ "$vram" -ge 15 ]; then perfil=16gb
  elif [ "$vram" -ge 11 ]; then perfil=12gb
  elif [ "$vram" -ge 7 ]; then perfil=8gb
  elif [ "$amd" = 1 ]; then perfil=16gb; aviso "AMD: no se detecta la memoria; uso 16gb (cámbialo con --perfil)"
  else perfil=cpu
  fi
fi
json 'p=d["perfiles"][sys.argv[1]]' "$perfil" 2>/dev/null || { echo "no hay perfil $perfil" >&2; exit 2; }
hecho "Perfil $perfil: $(json 'print(d["perfiles"][sys.argv[1]]["descripcion"])' "$perfil")"

paquetes=$(json 'print(" ".join(d["perfiles"][sys.argv[1]]["paquetes"]))' "$perfil")
[ "$ltx" = 1 ] && paquetes="$paquetes ltx25"
comfy="$carpeta/ComfyUI"
venv="$carpeta/venv"
arranque="$carpeta/arrancar-comfyui.sh"
modelo_ollama=$(json 'print(d["perfiles"][sys.argv[1]]["ollama"])' "$perfil")

if [ "$simular" = 1 ]; then
  paso "Simulación: lo que se bajaría"
  json '
tot=0; vistos=set()
for p in sys.argv[1].split():
    paq=d["paquetes"][p]; print("  [%s] %s" % (paq["licencia"], paq["nombre"]))
    for m in paq["modelos"]:
        if m["archivo"] in vistos: continue
        vistos.add(m["archivo"]); tot+=m["bytes"] or 0
        print("     %s/%s" % (m["carpeta"], m["archivo"]))
print("  Total: %.1f GB" % (tot/1e9))' "$paquetes"
  hecho "Ollama: $modelo_ollama"
else
  # ── 2. uv, ComfyUI y PyTorch ──────────────────────────────────────────
  mkdir -p "$carpeta"
  paso "uv (gestor de Python)"
  if ! command -v uv >/dev/null 2>&1; then
    curl -LsSf https://astral.sh/uv/install.sh | sh
    export PATH="$HOME/.local/bin:$PATH"
  fi
  hecho "$(command -v uv)"

  paso "ComfyUI"
  repo=$(json 'print(d["comfyui"]["repositorio"])')
  if [ -f "$comfy/main.py" ]; then
    if [ -d "$comfy/.git" ]; then git -C "$comfy" pull --ff-only >/dev/null && hecho "actualizado"; else hecho "ya estaba"; fi
  else
    git clone --depth 1 "$repo.git" "$comfy"
  fi
  [ -x "$venv/bin/python" ] || uv venv --python "$(json 'print(d["comfyui"]["python"])')" "$venv"
  python="$venv/bin/python"

  paso "PyTorch y dependencias de ComfyUI (la primera vez tarda)"
  if [ "$amd" = 1 ]; then
    uv pip install --python "$python" torch torchvision torchaudio --index-url "$(json 'print(d["comfyui"]["torch_rocm_linux"])')"
  elif [ "$perfil" = cpu ]; then
    uv pip install --python "$python" torch torchvision torchaudio --index-url https://download.pytorch.org/whl/cpu
  else
    uv pip install --python "$python" torch torchvision torchaudio \
      --extra-index-url "$(json 'print(d["comfyui"]["torch_nvidia"])')" --index-strategy unsafe-best-match
  fi
  uv pip install --python "$python" -r "$comfy/requirements.txt"
  hecho "listo"

  # ── 3. Modelos ────────────────────────────────────────────────────────
  if [ "$sin_modelos" = 0 ]; then
    for id in $paquetes; do
      paso "Modelos: $(json 'p=d["paquetes"][sys.argv[1]]; print(p["nombre"], "[" + p["licencia"] + "]")' "$id")"
      cabecera=()
      if [ "$(json 'print(int(d["paquetes"][sys.argv[1]].get("token", False)))' "$id")" = 1 ]; then
        if [ -z "$hf_token" ]; then aviso "hace falta --hf-token (o HF_TOKEN) con acceso a Lightricks/LTX-2.5; se salta"; continue; fi
        cabecera=(-H "Authorization: Bearer $hf_token")
      fi
      while IFS=$'\t' read -r sub archivo url bytes; do
        destino="$comfy/models/$sub"
        mkdir -p "$destino"
        if [ -f "$destino/$archivo" ] && [ "$bytes" != None ] && [ "$(stat -c %s "$destino/$archivo")" = "$bytes" ]; then
          hecho "ya está: $archivo"; continue
        fi
        echo "    bajando $archivo..."
        curl -L --fail --retry 5 --retry-delay 5 -C - "${cabecera[@]}" -o "$destino/$archivo" "$url"
      done < <(json 'for m in d["paquetes"][sys.argv[1]]["modelos"]: print(m["carpeta"], m["archivo"], m["url"], m["bytes"], sep="\t")' "$id")
    done
  fi

  # ── 4. Arranque ───────────────────────────────────────────────────────
  paso "arrancar-comfyui.sh"
  extra=$(json 'print(" ".join(d["perfiles"][sys.argv[1]]["comfy_args"]))' "$perfil")
  cat > "$arranque" <<EOF
#!/bin/sh
# Hecho por scripts/ia-local/instalar.sh de Komunta. Komunta lo arranca solo cuando le hace falta.
cd "$comfy" && exec "$python" main.py --listen 127.0.0.1 --port 8188 $extra
EOF
  chmod +x "$arranque"
  hecho "$arranque"

  # ── 5. Ollama ─────────────────────────────────────────────────────────
  if [ "$sin_ollama" = 0 ]; then
    paso "Ollama y $modelo_ollama"
    command -v ollama >/dev/null 2>&1 || curl -fsSL https://ollama.com/install.sh | sh
    ollama pull "$modelo_ollama"
    hecho "listo"
  fi
fi

# ── 6. ia-local.json ──────────────────────────────────────────────────────
paso "Configuración de Komunta"
datos="${KOMUNTA_DATOS:-${XDG_DATA_HOME:-$HOME/.local/share}/app.komunta.editor}/ia-local"
mkdir -p "$datos/flujos"
agente_local=true
{ [ "$sin_ollama" = 1 ] || [ "$agente_en_api" = 1 ]; } && agente_local=false
json '
import json as j
perfil, comfy, arranque, modelo, local, salida = sys.argv[1:7]
ajustes = {
    "perfil": perfil,
    "comfy": {"url": "http://127.0.0.1:8188", "carpeta": comfy, "arrancar": arranque},
    "flujos": d["perfiles"][perfil]["flujos"],
    "ollama": {"url": "http://127.0.0.1:11434", "modelo": modelo},
    "agente_local": local == "true",
    "respaldo": {"api": "google", "modelo_video": "gemini-omni-1.2-flash", "modelo_imagen": "gemini-nano-banana-3"},
}
open(salida, "w", encoding="utf-8").write(j.dumps(ajustes, ensure_ascii=False, indent=2))
' "$perfil" "$comfy" "$arranque" "$modelo_ollama" "$agente_local" "$datos/ia-local.json"
hecho "$datos/ia-local.json"

# ── 7. Voz en euskera ─────────────────────────────────────────────────────
if [ "$voces_euskera" = 1 ]; then
  paso "Voz en euskera (Maider)"
  if [ "$simular" = 1 ]; then
    hecho "se instalaría en $(dirname "$datos")/tts-models/vits-eu-maider"
  else
    uv run --no-project --python 3.13 --with onnx python "$aqui/voz_euskera.py" --datos "$(dirname "$datos")"
  fi
fi

paso "Hecho"
echo "    Abre Komunta y pide al asistente, por ejemplo: «genera un plano recurso de 5 s de una ciudad al amanecer»."
echo "    Para ver ComfyUI por dentro: $arranque y abre http://127.0.0.1:8188"
