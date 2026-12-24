#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Komunikia
"""Prepara la página donde una persona compara montajes sin saber de quién son.

    pagina.py <caso.json> <carpeta de salida>

El caso: {"titulo", "analisis", "editor": <editor.json>, "montajes":
[{"nombre", "video", "linea"?}]}; el que no lleva `linea` es el del editor.
Escribe index.html y los vídeos con letras al azar y sin metadatos; quién es
quién queda en `<carpeta de salida>.clave.json`, fuera de lo que se entrega.
"""
from __future__ import annotations

import concurrent.futures as cf
import html
import json
import pathlib
import random
import subprocess
import sys

from desmontar import programa
from medir import Material, cruce, de_linea, del_editor

PLANTILLA = pathlib.Path(__file__).with_name("pagina.html")


def planos(m: dict, mat: Material) -> list[dict]:
    sale = []
    for a, b, clip in m["apoyo"]:
        frase = " ".join(filter(None, (mat.dicho(c, i + max(a, x) - x, i + min(b, y) - x)
                                       for x, y, c, i in m["voz"] if cruce(a, b, x, y) > 0.1)))
        sale.append({"t": round(a, 1), "fin": round(b, 1), "frase": frase})
    return sale


def copiar(origen: str, destino: pathlib.Path) -> None:
    # Mismo tamaño y sin metadatos: que nada diga de dónde sale cada uno.
    subprocess.run([programa("ffmpeg"), "-v", "error", "-y", "-i", origen, "-map", "0:v:0", "-map", "0:a:0",
                    "-map_metadata", "-1", "-vf", "scale=720:1280", "-r", "30", "-c:v", "libx264", "-preset", "veryfast",
                    "-crf", "22", "-g", "30", "-threads", "3", "-c:a", "aac", "-b:a", "160k", "-movflags", "+faststart", str(destino)], check=True)


def main() -> int:
    caso = json.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
    salida = pathlib.Path(sys.argv[2])
    salida.mkdir(parents=True, exist_ok=True)
    mat = Material(json.loads(pathlib.Path(caso["analisis"]).read_text(encoding="utf-8")))
    montajes = list(caso["montajes"])
    clave = pathlib.Path(f"{salida}.clave.json")
    letras = json.loads(clave.read_text(encoding="utf-8")) if clave.exists() else {}
    # Rehacer la página no cambia las letras: valdrían las notas ya puestas.
    if {m["nombre"] for m in montajes} != set(letras.values()):
        random.SystemRandom().shuffle(montajes)
        letras = {chr(65 + i): m["nombre"] for i, m in enumerate(montajes)}
        clave.write_text(json.dumps(letras, ensure_ascii=False, indent=1), encoding="utf-8")
    por_nombre = {m["nombre"]: m for m in montajes}
    datos = {"titulo": caso["titulo"], "videos": []}
    for letra, nombre in sorted(letras.items()):
        m = por_nombre[nombre]
        leido = (de_linea(pathlib.Path(m["linea"]).read_text(encoding="utf-8")) if m.get("linea")
                 else del_editor(json.loads(pathlib.Path(caso["editor"]).read_text(encoding="utf-8"))))
        datos["videos"].append({"letra": letra, "archivo": f"{letra}.mp4", "planos": planos(leido, mat)})
    with cf.ThreadPoolExecutor(3) as hilos:
        list(hilos.map(lambda par: copiar(por_nombre[par[1]]["video"], salida / f"{par[0]}.mp4"), letras.items()))
    # «</» dentro de un <script> lo cerraría.
    texto = PLANTILLA.read_text(encoding="utf-8").replace("__TITULO__", html.escape(caso["titulo"]))
    texto = texto.replace("__DATOS__", json.dumps(datos, ensure_ascii=False).replace("</", "<\\/"))
    (salida / "index.html").write_text(texto, encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
