# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Komunikia
"""Instala la voz en euskera «Maider» para el lector de Komunta.

Baja la voz VITS de HiTZ en formato Piper (Phoonnx/vits-eu-maider-espeak-v2),
comprueba su huella, le pone los metadatos que pide sherpa-onnx, escribe
tokens.txt con su tabla de fonemas y añade espeak-ng-data. Lo deja en
<datos de Komunta>/tts-models/vits-eu-maider/, donde Komunta lo busca.

Lo llaman instalar.ps1 (-VocesEuskera) e instalar.sh (--voces-euskera):

    uv run --with onnx python voz_euskera.py --datos <carpeta de datos>

Se puede ejecutar otra vez: si la voz ya está, no hace nada.
"""
import argparse
import hashlib
import json
import pathlib
import shutil
import sys
import tarfile
import urllib.request

ID = "vits-eu-maider"
REPO = "https://huggingface.co/Phoonnx/vits-eu-maider-espeak-v2/resolve/main"
MODELO = ("model.onnx", 63_221_984,
          "29afdb42cad95c8785384fb5bdc666f5c5915da9a7a80ec5a314835893745dec")
ESPEAK = "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/espeak-ng-data.tar.bz2"


def bajar(url, destino):
    print(f"    bajando {url}")
    with urllib.request.urlopen(url) as respuesta, open(destino, "wb") as archivo:
        shutil.copyfileobj(respuesta, archivo, 1 << 20)


def huella(ruta):
    h = hashlib.sha256()
    with open(ruta, "rb") as archivo:
        for trozo in iter(lambda: archivo.read(1 << 20), b""):
            h.update(trozo)
    return h.hexdigest()


def main():
    argumentos = argparse.ArgumentParser()
    argumentos.add_argument("--datos", required=True,
                            help="la carpeta de datos de Komunta (app.komunta.editor)")
    datos = pathlib.Path(argumentos.parse_args().datos)
    destino = datos / "tts-models" / ID
    if (destino / "tokens.txt").is_file() and any(destino.glob("*.onnx")):
        print(f"    ya está: {destino}")
        return 0

    import onnx  # con uv run --with onnx

    obra = datos / "tts-models" / f".staging-{ID}"
    shutil.rmtree(obra, ignore_errors=True)
    obra.mkdir(parents=True)

    nombre, bytes_, sha = MODELO
    red = obra / nombre
    bajar(f"{REPO}/{nombre}", red)
    if red.stat().st_size != bytes_ or huella(red) != sha:
        print(f"    {nombre} no es el esperado (tamaño o huella); no se instala", file=sys.stderr)
        return 1
    bajar(f"{REPO}/config.json", obra / "config.json")
    config = json.loads((obra / "config.json").read_text(encoding="utf-8"))

    tabla = config.get("phoneme_id_map")
    if not tabla:
        print("    config.json no trae phoneme_id_map; no se puede convertir", file=sys.stderr)
        return 1
    with open(obra / "tokens.txt", "w", encoding="utf-8") as tokens:
        for simbolo, ids in tabla.items():
            tokens.write(f"{simbolo} {ids[0]}\n")

    audio = config.get("audio", {})
    meta = {
        "model_type": "vits",
        "comment": "piper",
        "language": "Basque",
        "voice": config.get("espeak", {}).get("voice", "eu"),
        "has_espeak": 1,
        "n_speakers": config.get("num_speakers", 1),
        "sample_rate": audio.get("sample_rate", config.get("sample_rate", 22050)),
    }
    modelo = onnx.load(str(red))
    while len(modelo.metadata_props):
        modelo.metadata_props.pop()
    for clave, valor in meta.items():
        propiedad = modelo.metadata_props.add()
        propiedad.key, propiedad.value = clave, str(valor)
    onnx.save(modelo, str(red))

    paquete = obra / "espeak-ng-data.tar.bz2"
    bajar(ESPEAK, paquete)
    with tarfile.open(paquete) as tar:
        tar.extractall(obra, filter="data")
    paquete.unlink()
    if not (obra / "espeak-ng-data").is_dir():
        print("    el paquete de espeak-ng no trae espeak-ng-data", file=sys.stderr)
        return 1

    shutil.rmtree(destino, ignore_errors=True)
    obra.rename(destino)
    print(f"    voz Maider lista en {destino}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
