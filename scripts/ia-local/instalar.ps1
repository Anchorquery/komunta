# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Komunikia
#
# Instala la IA local de Komunta en Windows y lo deja todo configurado:
#
#   1. ComfyUI (el motor de los flujos de vídeo e imagen) en su propio
#      entorno de Python, hecho con uv, con PyTorch para tu tarjeta.
#   2. Los modelos open-source del perfil de tu tarjeta (perfiles.json).
#   3. Ollama y el modelo de lenguaje del agente.
#   4. arrancar-comfyui.bat y ia-local.json, que Komunta lee para saber
#      dónde está todo y arrancar ComfyUI cuando le haga falta.
#
# Se puede ejecutar otra vez: lo que ya está bien no se vuelve a bajar.
#
# Uso (PowerShell, sin permisos de administrador):
#
#   powershell -ExecutionPolicy Bypass -File scripts\ia-local\instalar.ps1
#   ... -Perfil 16gb                 # elegir perfil en vez de detectarlo
#   ... -Carpeta D:\KomuntaIA        # dónde instalar (hacen falta 40-150 GB)
#   ... -Ltx -HfToken hf_xxx         # añadir LTX-2.5 (acceso aprobado en Hugging Face)
#   ... -SinOllama -SinModelos       # saltar partes
#   ... -AgenteEnApi                 # el agente sigue con Gemini/Claude; Ollama solo instalado
#   ... -VocesEuskera                # añadir la voz en euskera «Maider» al lector
#   ... -SoloVoz                     # solo la voz en euskera (lo usa el botón de Ajustes)
#   ... -SoloModelos -Comfy D:\ComfyUI -Paquetes utilidades,z_image
#                                    # solo esos modelos, en un ComfyUI que ya tenías
#
# Komunta lo lanza también desde Ajustes › Montaje e IA › IA local, y lee
# sus pasos (las líneas «==> ...») para enseñar el progreso.

[CmdletBinding()]
param(
    [ValidateSet("auto", "cpu", "8gb", "12gb", "16gb", "24gb")]
    [string]$Perfil = "auto",
    [string]$Carpeta = (Join-Path $env:USERPROFILE "KomuntaIA"),
    [switch]$Ltx,
    [string]$HfToken = $env:HF_TOKEN,
    [switch]$SinOllama,
    [switch]$SinModelos,
    [switch]$AgenteEnApi,
    [switch]$Amd,
    [switch]$VocesEuskera,
    [switch]$SoloVoz,
    [switch]$SoloModelos,
    [string]$Comfy = "",
    [string]$Paquetes = ""
)

$ErrorActionPreference = "Stop"
# Lo que se escribe, en UTF-8: Komunta lo lee por una tubería.
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$ProgressPreference = "SilentlyContinue"
$aqui = Split-Path -Parent $MyInvocation.MyCommand.Path
$config = Get-Content -Raw -Encoding UTF8 (Join-Path $aqui "perfiles.json") | ConvertFrom-Json

function Paso($texto) { Write-Host ""; Write-Host "==> $texto" -ForegroundColor Cyan }
function Hecho($texto) { Write-Host "    $texto" -ForegroundColor Green }
function Aviso($texto) { Write-Host "    $texto" -ForegroundColor Yellow }

function Uv {
    $uv = (Get-Command uv -ErrorAction SilentlyContinue).Source
    if (-not $uv) {
        $uv = Join-Path $env:USERPROFILE ".local\bin\uv.exe"
        if (-not (Test-Path $uv)) { Invoke-RestMethod https://astral.sh/uv/install.ps1 | Invoke-Expression | Out-Null }
    }
    return $uv
}

# ── Solo la voz en euskera ──────────────────────────────────────────────
if ($SoloVoz) {
    Paso "uv (gestor de Python)"
    $uv = Uv
    Hecho $uv
    Paso "Voz en euskera (Maider)"
    & $uv run --no-project --python 3.13 --with onnx python (Join-Path $aqui "voz_euskera.py") --datos (Join-Path $env:LOCALAPPDATA "app.komunta.editor")
    if ($LASTEXITCODE -ne 0) { throw "la voz no se instaló" }
    Hecho "listo"
    exit 0
}

# ── Solo los modelos que faltan, en un ComfyUI que ya había ─────────────
# Nunca escribe encima de un archivo que esté, aunque mida otra cosa: es de
# la persona. Baja a «.part» y le da su nombre al terminar.
if ($SoloModelos) {
    if (-not (Test-Path -LiteralPath (Join-Path $Comfy "main.py"))) { throw "en «$Comfy» no hay ningún ComfyUI" }
    foreach ($id in ($Paquetes.Split(",") | Where-Object { $_ })) {
        $paquete = $config.paquetes.$id
        if (-not $paquete) { throw "no hay paquete $id" }
        Paso "Modelos: $($paquete.nombre) [$($paquete.licencia)]"
        foreach ($modelo in $paquete.modelos) {
            $destino = Join-Path (Join-Path $Comfy "models") $modelo.carpeta
            $archivo = Join-Path $destino $modelo.archivo
            if (Test-Path -LiteralPath $archivo) { Hecho "ya está: $($modelo.archivo)"; continue }
            New-Item -ItemType Directory -Force -Path $destino | Out-Null
            $parte = "$archivo.part"
            $bajado = if (Test-Path -LiteralPath $parte) { (Get-Item -LiteralPath $parte).Length } else { 0 }
            if (-not $modelo.bytes -or $bajado -ne [int64]$modelo.bytes) {
                Write-Host "    bajando $($modelo.archivo)..."
                & curl.exe -sS -L --fail --retry 5 --retry-delay 5 -C - -o $parte $modelo.url
                if ($LASTEXITCODE -ne 0) { throw "no se pudo bajar $($modelo.url)" }
            }
            $bajado = (Get-Item -LiteralPath $parte).Length
            if ($modelo.bytes -and $bajado -ne [int64]$modelo.bytes) {
                Remove-Item -LiteralPath $parte
                throw "$($modelo.archivo) llegó con $bajado bytes y debía tener $($modelo.bytes); vuelve a intentarlo"
            }
            Move-Item -LiteralPath $parte -Destination $archivo
            Hecho "listo: $($modelo.archivo)"
        }
    }
    Paso "Hecho"
    exit 0
}

# ── 1. Tarjeta y perfil ─────────────────────────────────────────────────
Paso "Tarjeta gráfica"
$vram = 0
$tarjeta = "ninguna NVIDIA"
if (Get-Command nvidia-smi -ErrorAction SilentlyContinue) {
    $linea = (& nvidia-smi --query-gpu=name,memory.total --format=csv,noheader,nounits | Select-Object -First 1)
    if ($linea) {
        $partes = $linea.Split(",")
        $tarjeta = $partes[0].Trim()
        $vram = [math]::Round([double]$partes[1].Trim() / 1024, 1)
    }
}
Hecho "$tarjeta, $vram GB"
if ($Perfil -eq "auto") {
    $Perfil = if ($vram -ge 22) { "24gb" } elseif ($vram -ge 15) { "16gb" } elseif ($vram -ge 11) { "12gb" } elseif ($vram -ge 7) { "8gb" } else { "cpu" }
    if ($Amd -and $Perfil -eq "cpu") { $Perfil = "16gb"; Aviso "AMD: no se detecta la memoria; uso 16gb (cámbialo con -Perfil)" }
}
$elegido = $config.perfiles.$Perfil
Hecho "Perfil $Perfil : $($elegido.descripcion)"

New-Item -ItemType Directory -Force -Path $Carpeta | Out-Null
$comfy = Join-Path $Carpeta "ComfyUI"
$venv = Join-Path $Carpeta "venv"

# ── 2. uv y Python ──────────────────────────────────────────────────────
Paso "uv (gestor de Python)"
$uv = Uv
Hecho $uv

# ── 3. ComfyUI ──────────────────────────────────────────────────────────
Paso "ComfyUI"
if (Test-Path (Join-Path $comfy "main.py")) {
    if (Get-Command git -ErrorAction SilentlyContinue) {
        if (Test-Path (Join-Path $comfy ".git")) { git -C $comfy pull --ff-only | Out-Null; Hecho "actualizado" } else { Hecho "ya estaba" }
    } else { Hecho "ya estaba" }
} elseif (Get-Command git -ErrorAction SilentlyContinue) {
    git clone --depth 1 "$($config.comfyui.repositorio).git" $comfy
} else {
    $zip = Join-Path $Carpeta "comfyui.zip"
    Invoke-WebRequest "$($config.comfyui.repositorio)/archive/refs/heads/master.zip" -OutFile $zip
    Expand-Archive $zip -DestinationPath $Carpeta -Force
    Move-Item (Join-Path $Carpeta "ComfyUI-master") $comfy
    Remove-Item $zip
}

if (-not (Test-Path (Join-Path $venv "Scripts\python.exe"))) {
    & $uv venv --python $config.comfyui.python $venv
}
$python = Join-Path $venv "Scripts\python.exe"
Paso "PyTorch y dependencias de ComfyUI (la primera vez tarda)"
if ($Amd) {
    & $uv pip install --python $python --index-url https://stable.repo.amd.com/rocm/whl-next/ "torch[device-all]" "torchvision[device-all]" torchaudio
} elseif ($Perfil -eq "cpu") {
    & $uv pip install --python $python torch torchvision torchaudio
} else {
    & $uv pip install --python $python torch torchvision torchaudio --extra-index-url $config.comfyui.torch_nvidia --index-strategy unsafe-best-match
}
& $uv pip install --python $python -r (Join-Path $comfy "requirements.txt")
Hecho "listo"

# ── 4. Modelos ──────────────────────────────────────────────────────────
function Bajar($modelo, $cabeceras) {
    $destino = Join-Path (Join-Path $comfy "models") $modelo.carpeta
    New-Item -ItemType Directory -Force -Path $destino | Out-Null
    $archivo = Join-Path $destino $modelo.archivo
    if ((Test-Path $archivo) -and $modelo.bytes -and ((Get-Item $archivo).Length -eq [int64]$modelo.bytes)) {
        Hecho "ya está: $($modelo.archivo)"
        return
    }
    $gb = if ($modelo.bytes) { "{0:N1} GB" -f ([int64]$modelo.bytes / 1GB) } else { "?" }
    Write-Host "    bajando $($modelo.archivo) ($gb)..."
    $argumentos = @("-L", "--fail", "--retry", "5", "--retry-delay", "5", "-C", "-", "-o", $archivo)
    foreach ($c in $cabeceras) { $argumentos += @("-H", $c) }
    & curl.exe @argumentos $modelo.url
    if ($LASTEXITCODE -ne 0) { throw "no se pudo bajar $($modelo.url)" }
}

if (-not $SinModelos) {
    $paquetes = @($elegido.paquetes)
    if ($Ltx) { $paquetes += "ltx25" }
    foreach ($id in $paquetes) {
        $paquete = $config.paquetes.$id
        Paso "Modelos: $($paquete.nombre) [$($paquete.licencia)]"
        $cabeceras = @()
        if ($paquete.token) {
            if (-not $HfToken) { Aviso "hace falta -HfToken (o HF_TOKEN) con acceso aprobado a Lightricks/LTX-2.5; se salta"; continue }
            $cabeceras += "Authorization: Bearer $HfToken"
        }
        foreach ($modelo in $paquete.modelos) { Bajar $modelo $cabeceras }
    }
}

# ── 5. Arranque de ComfyUI ──────────────────────────────────────────────
Paso "arrancar-comfyui.bat"
$argumentosComfy = (@("--listen", "127.0.0.1", "--port", "8188") + @($elegido.comfy_args)) -join " "
$bat = Join-Path $Carpeta "arrancar-comfyui.bat"
@"
@echo off
rem Hecho por scripts\ia-local\instalar.ps1 de Komunta. Komunta lo arranca solo cuando le hace falta.
cd /d "%~dp0ComfyUI"
"%~dp0venv\Scripts\python.exe" main.py $argumentosComfy
"@ | Set-Content -Encoding ASCII $bat
Hecho $bat

# ── 6. Ollama ───────────────────────────────────────────────────────────
$modeloOllama = $elegido.ollama
if (-not $SinOllama) {
    Paso "Ollama y $modeloOllama"
    $ollama = (Get-Command ollama -ErrorAction SilentlyContinue).Source
    if (-not $ollama) {
        if (Get-Command winget -ErrorAction SilentlyContinue) {
            winget install --id Ollama.Ollama -e --silent --accept-package-agreements --accept-source-agreements
        } else {
            $setup = Join-Path $env:TEMP "OllamaSetup.exe"
            Invoke-WebRequest https://ollama.com/download/OllamaSetup.exe -OutFile $setup
            Start-Process $setup -ArgumentList "/VERYSILENT", "/NORESTART" -Wait
        }
        $ollama = Join-Path $env:LOCALAPPDATA "Programs\Ollama\ollama.exe"
    }
    & $ollama pull $modeloOllama
    Hecho "listo"
}

# ── 7. ia-local.json para Komunta ───────────────────────────────────────
Paso "Configuración de Komunta"
$datos = Join-Path $env:LOCALAPPDATA "app.komunta.editor\ia-local"
New-Item -ItemType Directory -Force -Path (Join-Path $datos "flujos") | Out-Null
$ajustes = [ordered]@{
    perfil       = $Perfil
    comfy        = [ordered]@{ url = "http://127.0.0.1:8188"; carpeta = $comfy; arrancar = $bat }
    flujos       = $elegido.flujos
    ollama       = [ordered]@{ url = "http://127.0.0.1:11434"; modelo = $modeloOllama }
    agente_local = (-not $SinOllama) -and (-not $AgenteEnApi)
    respaldo     = [ordered]@{ api = "google"; modelo_video = "gemini-omni-1.2-flash"; modelo_imagen = "gemini-nano-banana-3" }
}
$json = Join-Path $datos "ia-local.json"
# Sin BOM: Windows PowerShell 5.1 lo pone con -Encoding UTF8.
[System.IO.File]::WriteAllText($json, ($ajustes | ConvertTo-Json -Depth 5), (New-Object System.Text.UTF8Encoding $false))
Hecho $json

# ── 8. Voz en euskera ───────────────────────────────────────────────────
if ($VocesEuskera) {
    Paso "Voz en euskera (Maider)"
    & $uv run --no-project --python 3.13 --with onnx python (Join-Path $aqui "voz_euskera.py") --datos (Split-Path -Parent $datos)
    if ($LASTEXITCODE -ne 0) { Aviso "la voz no se instaló; lo demás está listo" } else { Hecho "listo" }
}

Paso "Hecho"
Write-Host "    Abre Komunta y pide al asistente, por ejemplo: «genera un plano recurso de 5 s de una ciudad al amanecer»."
Write-Host "    Para ver ComfyUI por dentro: $bat y abre http://127.0.0.1:8188"
