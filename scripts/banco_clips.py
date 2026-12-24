#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Komunikia
"""El banco de clips: análisis y montaje de tus clips, y un informe comparable.

    scripts/banco_clips.py <clips> <salida>
    scripts/banco_clips.py <clips> <salida> --referencias <carpeta>
    scripts/banco_clips.py <clips> <salida> --comparar <informe.json anterior>

No trae clips ni los descarga: los pones tú. Sin clips acaba con error.

    clips/                      referencias/          (fuera de clips)
      es/        saludo.mp4       es/saludo.txt       lo que se dice, tal cual
      eu/        agurra.mov       eu/agurra.txt
      es-plaza/  A001.mp4         es-plaza/A001.txt

Cada subcarpeta es un caso, y da un montaje. Si su nombre es `es` o `eu`, o
empieza por `es-` o `eu-` (vale también `_`), ese es el idioma; si no, se
detecta. Con los vídeos sueltos, sin subcarpetas, hay un solo caso.

Por cada caso pasa los mismos programas que ya tiene el repositorio
(`inventariar`, `trabajo` y `montaje`) y mide:

  - las palabras transcritas frente a la referencia (WER), si la hay;
  - la duración del material y la del montaje;
  - los subtítulos, y cuántos empiezan antes de que acabe otro;
  - el volumen de cada toma: el medido, el que le pone el montaje y el que
    queda;
  - lo que tarda cada paso.

El plan es siempre el mismo, sin IA: todas las tomas con voz, enteras y en
orden, con los subtítulos sacados de la voz. Así no gasta, no sale a la red
y dos informes se pueden comparar; a cambio no mide el plan de la IA, ni las
caras, ni la exportación.

El informe mide, no aprueba. Acaba con 0 si se pudo medir todo, con 1 si
algún clip o algún caso se quedó sin medir y con 2 si no llegó a empezar.
Dentro de <salida> quedan las rutas y lo que se dice en los clips: no la
subas al repositorio.
"""
from __future__ import annotations

import argparse
import datetime
import json
import math
import os
import pathlib
import platform
import re
import subprocess
import sys
import time
import unicodedata

ROOT = pathlib.Path(__file__).resolve().parent.parent
SRC = ROOT / "src"

# Cambia cuando cambia lo que se mide: informes de versiones distintas no
# se comparan.
VERSION = 1

# Los vídeos que lee el análisis (analisis/src/ingesta.rs).
VIDEO = {".mov", ".mp4", ".m4v", ".mkv", ".avi"}

COMPILAR = """\
    cd src
    cargo build --release -p analisis --features escucha,imagen --example inventariar --example trabajo
    cargo build --release -p montaje --bin montaje"""

RECETA = {
    "id": "banco",
    "nombre": "Banco de clips",
    "formato": "vertical",
    "formatos_extra": [],
    "subtitulos": "voz",
    "aparicion": "linea",
    "musica": "ninguna",
    # La palabra enorme del énfasis va encima de su subtítulo a propósito:
    # contaría como un solape.
    "gigante": False,
}

# Dos subtítulos se pisan si coinciden más que esto, en segundos.
SOLAPE_MIN = 0.01


class Fallo(Exception):
    """Lo que impide medir, en una frase."""


# --- Medidas -------------------------------------------------------------


def palabras(texto: str) -> list[str]:
    """Las palabras de un texto sin mayúsculas ni puntuación, con sus tildes."""
    limpio = unicodedata.normalize("NFC", texto).lower()
    return re.findall(r"[^\W_]+", limpio)


def errores(referencia: list[str], oidas: list[str]) -> dict:
    """Las palabras cambiadas, perdidas y de más entre lo dicho y lo oído."""
    # Cada celda: (total, cambiadas, perdidas, de más).
    fila = [(j, 0, 0, j) for j in range(len(oidas) + 1)]
    for i, dicha in enumerate(referencia, 1):
        nueva = [(i, 0, i, 0)]
        for j, oida in enumerate(oidas, 1):
            if dicha == oida:
                nueva.append(fila[j - 1])
                continue
            t, c, p, m = fila[j - 1]
            cambiada = (t + 1, c + 1, p, m)
            t, c, p, m = fila[j]
            perdida = (t + 1, c, p + 1, m)
            t, c, p, m = nueva[j - 1]
            de_mas = (t + 1, c, p, m + 1)
            nueva.append(min(cambiada, perdida, de_mas, key=lambda celda: celda[0]))
        fila = nueva
    total, cambiadas, perdidas, de_mas = fila[-1]
    return {
        "palabras_referencia": len(referencia),
        "errores": total,
        "cambiadas": cambiadas,
        "perdidas": perdidas,
        "de_mas": de_mas,
    }


def tasa(medidas: list[dict]) -> float | None:
    """El WER de varias medidas juntas: errores entre palabras dichas."""
    dichas = sum(m["palabras_referencia"] for m in medidas)
    return sum(m["errores"] for m in medidas) / dichas if dichas else None


def solapes(subtitulos: list[tuple[float, float]]) -> int:
    """Cuántos subtítulos empiezan antes de que acabe otro anterior."""
    cuantos, hasta = 0, -math.inf
    for ini, fin in sorted(subtitulos):
        if hasta - ini > SOLAPE_MIN:
            cuantos += 1
        hasta = max(hasta, fin)
    return cuantos


def medir_montaje(proyecto: dict, analisis: dict) -> dict:
    """Duración, subtítulos y volumen por toma de un `concat.json`."""
    linea = next(
        (t for t in proyecto["timelines"] if t["name"].startswith("Montaje · ")), None
    )
    if linea is None or not linea["clips"]:
        raise Fallo("el proyecto no trae ninguna línea de montaje")
    clips = linea["clips"]
    niveles = {c["id"]: c.get("nivel") for c in analisis["clips"]}
    tomas = {}
    for clip in clips:
        # Los clips de la voz llevan de nombre el id del inventario.
        if clip["kind"] != "video" or clip["name"] not in niveles or clip["name"] in tomas:
            continue
        nivel, volumen = niveles[clip["name"]], clip["volume"]
        ganancia = 20 * math.log10(volumen) if volumen > 0 else None
        tomas[clip["name"]] = {
            "clip": clip["name"],
            "lufs": nivel and nivel["lufs"],
            "pico_db": nivel and nivel["pico_db"],
            "volumen": round(volumen, 4),
            "lufs_montaje": (
                round(nivel["lufs"] + ganancia, 2) if nivel and ganancia is not None else None
            ),
        }
    textos = [(c["start"], c["start"] + c["duration"]) for c in clips if c["kind"] == "text"]
    quedan = [t["lufs_montaje"] for t in tomas.values() if t["lufs_montaje"] is not None]
    return {
        "duracion_s": round(max(c["start"] + c["duration"] for c in clips), 2),
        "subtitulos": len(textos),
        "solapes": solapes(textos),
        "tomas": list(tomas.values()),
        # Con una sola toma medida no hay nada que igualar.
        "diferencia_lufs": round(max(quedan) - min(quedan), 2) if len(quedan) > 1 else None,
    }


def plan_fijo(inventario: dict, analisis: dict) -> dict:
    """Todas las tomas con voz, enteras y en el orden del inventario."""
    oidos = {c["id"]: (c.get("transcripcion") or {}).get("palabras") or [] for c in analisis["clips"]}
    return {
        "plantilla": RECETA["id"],
        "tomas": [
            {"clip": v["id"], "desde": 0, "hasta": len(oidos[v["id"]]) - 1}
            for v in inventario["videos"]
            if oidos.get(v["id"])
        ],
        "subtitulos": [],
        "recursos": [],
    }


# --- Los programas -------------------------------------------------------


def carpeta_modelos() -> pathlib.Path:
    """Donde la aplicación guarda los modelos de transcripción."""
    casa = pathlib.Path.home()
    if sys.platform == "win32":
        datos = pathlib.Path(os.environ.get("LOCALAPPDATA", casa / "AppData" / "Local"))
    elif sys.platform == "darwin":
        datos = casa / "Library" / "Application Support"
    else:
        datos = pathlib.Path(os.environ.get("XDG_DATA_HOME", casa / ".local" / "share"))
    return datos / "app.komunta.editor" / "whisper-models"


def buscar_programas(carpeta: pathlib.Path | None) -> dict[str, pathlib.Path]:
    """Los tres programas ya compilados; este script no compila nada."""
    if carpeta:
        sitios = [carpeta, carpeta / "examples"]
    else:
        destino = pathlib.Path(os.environ.get("CARGO_TARGET_DIR") or SRC / "target")
        sitios = [destino / perfil / sub for perfil in ("release", "debug") for sub in ("", "examples")]
    extension = ".exe" if sys.platform == "win32" else ""
    hallados = {}
    for programa in ("inventariar", "trabajo", "montaje"):
        rutas = (sitio / f"{programa}{extension}" for sitio in sitios)
        ruta = next((r for r in rutas if r.is_file()), None)
        if ruta:
            hallados[programa] = ruta.resolve()
    faltan = [p for p in ("inventariar", "trabajo", "montaje") if p not in hallados]
    if faltan:
        raise Fallo(
            f"faltan programas compilados: {', '.join(faltan)}.\nCompílalos y vuelve a lanzarlo"
            f" (o di dónde están con --binarios):\n\n{COMPILAR}"
        )
    return hallados


def entorno(programas: dict[str, pathlib.Path]) -> dict[str, str]:
    """El entorno con las bibliotecas de FFmpeg y de la compilación a mano."""
    env = dict(os.environ)
    sitios = []
    if env.get("FFMPEG_DIR"):
        sitios.append(str(pathlib.Path(env["FFMPEG_DIR"]) / ("bin" if sys.platform == "win32" else "lib")))
    for programa in programas.values():
        sitios += [str(programa.parent), str(programa.parent.parent)]
    variable = {"win32": "PATH", "darwin": "DYLD_LIBRARY_PATH"}.get(sys.platform, "LD_LIBRARY_PATH")
    env[variable] = os.pathsep.join(dict.fromkeys(sitios + [env.get(variable, "")])).strip(os.pathsep)
    return env


def lanzar(orden: list, env: dict[str, str], registro: pathlib.Path) -> float:
    """Ejecuta un paso, con lo que diga en `registro`, y da lo que tarda."""
    inicio = time.monotonic()
    with registro.open("w", encoding="utf-8") as salida:
        try:
            codigo = subprocess.run(
                [str(parte) for parte in orden], env=env, stdout=salida, stderr=subprocess.STDOUT
            ).returncode
        except OSError as error:
            raise Fallo(f"no se pudo lanzar {orden[0]}: {error}") from error
    tarda = time.monotonic() - inicio
    if codigo:
        nombre = pathlib.Path(orden[0]).stem
        # STATUS_DLL_NOT_FOUND: Windows no dice cuál, y no escribe nada.
        if codigo & 0xFFFFFFFF == 0xC0000135:
            raise Fallo(f"{nombre} no encuentra sus DLL: pon FFMPEG_DIR, como al compilar")
        lineas = registro.read_text(encoding="utf-8", errors="replace").strip().splitlines()
        raise Fallo(f"{nombre} acabó con {codigo}: {lineas[-1] if lineas else 'sin decir nada'} ({registro})")
    return round(tarda, 2)


def leer(ruta: pathlib.Path) -> dict:
    try:
        return json.loads(ruta.read_text(encoding="utf-8-sig"))
    except (OSError, ValueError) as error:
        raise Fallo(f"no se puede leer {ruta}: {error}") from error


# --- Los casos -----------------------------------------------------------


def videos(carpeta: pathlib.Path) -> list[pathlib.Path]:
    return sorted(r for r in carpeta.rglob("*") if r.is_file() and r.suffix.lower() in VIDEO)


def idioma_de(nombre: str) -> str | None:
    marca = re.match(r"(es|eu)([-_]|$)", nombre.lower())
    return marca.group(1) if marca else None


def buscar_casos(clips: pathlib.Path) -> list[pathlib.Path]:
    """Las subcarpetas con vídeos, o la carpeta entera si están sueltos."""
    if not clips.is_dir():
        raise Fallo(f"no existe la carpeta de clips {clips}")
    todos = videos(clips)
    if not todos:
        raise Fallo(
            f"no hay ningún clip en {clips} ({', '.join(sorted(VIDEO))}).\n"
            "No se ha medido nada. El banco no trae clips: pon los tuyos en es/ y eu/."
        )
    sueltos = [v for v in todos if v.parent == clips]
    casos = sorted(c for c in clips.iterdir() if c.is_dir() and videos(c))
    if sueltos and casos:
        raise Fallo(f"en {clips} hay vídeos sueltos y también subcarpetas con vídeos: pon los sueltos en una")
    return casos or [clips]


def referencia_de(carpeta: pathlib.Path, ruta: str, referencias: pathlib.Path) -> pathlib.Path:
    """`<referencias>/<caso>/<ruta del clip en el caso>.txt`."""
    relativa = pathlib.Path(ruta).resolve().relative_to(carpeta.resolve())
    return referencias / carpeta.name / relativa.with_suffix(".txt")


def medir_clips(
    carpeta: pathlib.Path, inventario: dict, analisis: dict, referencias: pathlib.Path | None
) -> list[dict]:
    """Lo que se oyó en cada vídeo, y frente a su referencia si la tiene."""
    oidos = {c["id"]: c for c in analisis["clips"]}
    medidos = []
    for video in inventario["videos"]:
        clip = oidos.get(video["id"])
        dicho = (clip or {}).get("transcripcion") or {}
        texto = " ".join(p["txt"].strip() for p in dicho.get("palabras") or [])
        medida = {
            "id": video["id"],
            "duracion_s": video["duracion"],
            "bytes": pathlib.Path(video["ruta"]).stat().st_size,
            "analizado": clip is not None,
            "idioma": dicho.get("idioma"),
            "palabras": len(palabras(texto)),
            "transcripcion": None,
        }
        if clip is not None and referencias:
            archivo = referencia_de(carpeta, video["ruta"], referencias)
            if archivo.is_file():
                try:
                    escrita = palabras(archivo.read_text(encoding="utf-8-sig"))
                except ValueError as error:
                    raise Fallo(f"{archivo} no está en UTF-8: {error}") from error
                if not escrita:
                    raise Fallo(f"la referencia {archivo} está vacía")
                medida["transcripcion"] = errores(escrita, palabras(texto))
        medidos.append(medida)
    return medidos


def medir_caso(carpeta, programas, env, args) -> dict:
    """Un caso de principio a fin. Lo que falle queda en `error`."""
    caso = {
        "caso": carpeta.name,
        "idioma": args.idioma or idioma_de(carpeta.name),
        "tiempos_s": {},
        "clips": [],
        "descartados": [],
        "montaje": None,
        "error": None,
    }
    donde = args.salida / "casos" / carpeta.name
    trabajo, proyecto = donde / "trabajo", donde / "proyecto"
    trabajo.mkdir(parents=True)
    tiempos = caso["tiempos_s"]
    try:
        tiempos["inventario"] = lanzar(
            [programas["inventariar"], carpeta, trabajo], env, trabajo / "inventariar.log"
        )
        inventario = leer(trabajo / "inventario.json")
        caso["descartados"] = inventario["descartados"]
        orden = [programas["trabajo"], args.modelos, args.modelo_es, args.modelo_eu, trabajo]
        if caso["idioma"]:
            orden += ["--idioma", caso["idioma"]]
        tiempos["analisis"] = lanzar(orden, env, trabajo / "trabajo.log")
        analisis = leer(trabajo / "analisis.json")
        caso["clips"] = medir_clips(carpeta, inventario, analisis, args.referencias)
        plan = plan_fijo(inventario, analisis)
        if not plan["tomas"]:
            raise Fallo("no se oyó voz en ningún clip: no hay nada que montar")
        (trabajo / "ia").mkdir(exist_ok=True)
        (trabajo / "ia" / "plan.json").write_text(
            json.dumps(plan, ensure_ascii=False, indent=2), encoding="utf-8"
        )
        tiempos["montaje"] = lanzar(
            [programas["montaje"], trabajo, proyecto, "--recetas", args.salida / "recetas", "--receta", RECETA["id"]],
            env,
            trabajo / "montaje.log",
        )
        caso["montaje"] = medir_montaje(leer(proyecto / "concat.json"), analisis)
    except Fallo as fallo:
        caso["error"] = str(fallo)
    return caso


def pendientes(caso: dict) -> list[str]:
    """Lo que se quedó sin medir en un caso."""
    faltan = [f"no se terminó: {caso['error']}"] if caso["error"] else []
    faltan += [f"{d['archivo']}: {d['motivo']}" for d in caso["descartados"]]
    faltan += [f"{c['id']}: no se pudo analizar" for c in caso["clips"] if not c["analizado"]]
    return faltan


# --- El informe ----------------------------------------------------------


def resumen(caso: dict) -> dict:
    """Las cifras de un caso que se comparan entre informes."""
    montaje = caso["montaje"] or {}
    material = sum(c["duracion_s"] for c in caso["clips"])
    analisis = caso["tiempos_s"].get("analisis")
    wer = tasa([c["transcripcion"] for c in caso["clips"] if c["transcripcion"]])
    return {
        "WER (%)": None if wer is None else round(wer * 100, 1),
        "Palabras oídas": sum(c["palabras"] for c in caso["clips"]) if caso["clips"] else None,
        "Material (s)": round(material, 1) if caso["clips"] else None,
        "Montaje (s)": montaje.get("duracion_s"),
        "Subtítulos": montaje.get("subtitulos"),
        "Solapes": montaje.get("solapes"),
        "Diferencia entre tomas (LU)": montaje.get("diferencia_lufs"),
        "Análisis (s)": analisis,
        "Análisis / material": round(analisis / material, 2) if analisis and material else None,
        "Montaje, cálculo (s)": caso["tiempos_s"].get("montaje"),
    }


def cifra(valor) -> str:
    return "—" if valor is None else str(valor).replace(".", ",")


def tabla(cabecera: list[str], filas: list[list]) -> list[str]:
    limpia = lambda v: v.replace("|", "\\|") if isinstance(v, str) else cifra(v)
    lineas = [cabecera, ["---"] * len(cabecera), *([limpia(v) for v in fila] for fila in filas)]
    return ["| " + " | ".join(linea) + " |" for linea in lineas] + [""]


def comparacion(ahora: dict, antes: dict) -> list[str]:
    """Las cifras que cambian de un informe a otro, y si valen para comparar."""
    lineas = [f"## Frente al informe de {antes['fecha']} ({antes['commit']})", ""]
    if antes["version"] != ahora["version"]:
        return lineas + ["No se comparan: son de versiones distintas del banco.", ""]
    avisos = [f"cambia {c}: antes {antes[c]}, ahora {ahora[c]}" for c in ("equipo", "modelos") if antes[c] != ahora[c]]
    viejos = {c["caso"]: c for c in antes["casos"]}
    huella = lambda caso: sorted((c["id"], c["bytes"]) for c in caso["clips"])
    dichas = lambda caso: {
        c["id"]: c["transcripcion"] and c["transcripcion"]["palabras_referencia"] for c in caso["clips"]
    }
    filas = []
    for caso in ahora["casos"]:
        viejo = viejos.pop(caso["caso"], None)
        if viejo is None:
            avisos.append(f"{caso['caso']} no estaba en el anterior")
            continue
        if huella(caso) != huella(viejo):
            avisos.append(f"{caso['caso']} no tiene los mismos clips: sus cifras no se comparan")
            continue
        mismas = dichas(caso) == dichas(viejo)
        if not mismas:
            avisos.append(f"{caso['caso']}: han cambiado las referencias, su WER no se compara")
        previo = resumen(viejo)
        for nombre, valor in resumen(caso).items():
            if valor != previo[nombre] and (mismas or nombre != "WER (%)"):
                resta = None if None in (valor, previo[nombre]) else round(valor - previo[nombre], 2)
                signo = "+" if resta is not None and resta > 0 else ""
                filas.append([caso["caso"], nombre, previo[nombre], valor, signo + cifra(resta)])
    avisos += [f"{nombre} estaba en el anterior y ahora no" for nombre in viejos]
    lineas += [f"- Ojo: {aviso}." for aviso in avisos] + ([""] if avisos else [])
    if filas:
        return lineas + tabla(["Caso", "Medida", "Antes", "Ahora", "Cambio"], filas)
    return lineas + ["Ninguna cifra cambia en los casos que se pueden comparar.", ""]


def informe_md(informe: dict, antes: dict | None) -> str:
    casos = informe["casos"]
    lineas = [
        "# Banco de clips",
        "",
        f"{informe['fecha']} · commit {informe['commit']} · {informe['equipo']}",
        f"Transcripción: {informe['modelos']['es']} (es), {informe['modelos']['eu']} (eu).",
        "",
        "Son medidas, no un aprobado: qué es aceptable lo decide quien lo lee. El plan es fijo, sin IA;"
        " no se miden el plan de la IA, las caras ni la exportación.",
        "",
    ]
    faltan = [f"- **{c['caso']}**: {motivo}" for c in casos for motivo in pendientes(c)]
    if faltan:
        lineas += ["## Sin medir", "", *faltan, ""]
    lineas += ["## Resumen", ""]
    cifras = [resumen(c) for c in casos]
    lineas += tabla(
        ["Medida", *(f"{c['caso']} ({c['idioma'] or 'detectado'})" for c in casos)],
        [[nombre, *(c[nombre] for c in cifras)] for nombre in cifras[0]],
    )
    lineas += [f"- {aviso}" for aviso in informe["avisos"]] + ([""] if informe["avisos"] else [])
    for caso in casos:
        if caso["clips"]:
            lineas += [f"## {caso['caso']}", ""]
            filas = []
            for c in caso["clips"]:
                t = c["transcripcion"]
                filas.append([
                    c["id"], c["duracion_s"], c["idioma"], c["palabras"],
                    t and t["palabras_referencia"], t and round(tasa([t]) * 100, 1),
                    t and t["cambiadas"], t and t["perdidas"], t and t["de_mas"],
                ])
            lineas += tabla(
                ["Clip", "Dura (s)", "Idioma", "Oídas", "Dichas", "WER (%)", "Cambiadas", "Perdidas", "De más"], filas
            )
        if caso["montaje"]:
            lineas += tabla(
                ["Toma", "Voz (LUFS)", "Pico (dBFS)", "Volumen", "Queda en (LUFS)"],
                [
                    [t["clip"], t["lufs"], t["pico_db"], t["volumen"], t["lufs_montaje"]]
                    for t in caso["montaje"]["tomas"]
                ],
            )
    return "\n".join(lineas + (comparacion(informe, antes) if antes else []))


def avisos_de(casos: list[dict], referencias: pathlib.Path | None, usadas: set[pathlib.Path]) -> list[str]:
    """Lo que el informe no puede decir, dicho."""
    avisos = []
    clips = [c for caso in casos for c in caso["clips"]]
    sin = [c for c in clips if not c["transcripcion"]]
    if sin:
        avisos.append(f"Precisión no medida en {len(sin)} de {len(clips)} clips: no tienen texto de referencia.")
    if referencias:
        de_mas = sorted(set(referencias.rglob("*.txt")) - usadas)
        avisos += [f"La referencia {r.relative_to(referencias)} no corresponde a ningún clip medido." for r in de_mas]
    hablados = {caso["idioma"] for caso in casos} | {c["idioma"] for c in clips}
    for codigo, nombre in (("es", "castellano"), ("eu", "euskera")):
        if codigo not in hablados:
            avisos.append(f"No hay clips en {nombre}: ese idioma no se ha medido.")
    if any(c["transcripcion"] for c in clips):
        avisos.append("El WER compara sin mayúsculas ni puntuación; una cifra escrita como «20» y dicha «veinte» cuenta como error.")
    return avisos


def commit() -> str:
    """El commit medido, con «+cambios» si hay algo sin confirmar."""
    def git(*orden):
        return subprocess.run(["git", "-C", str(ROOT), *orden], capture_output=True, text=True, check=True).stdout.strip()
    try:
        return git("rev-parse", "--short", "HEAD") + ("+cambios" if git("status", "--porcelain") else "")
    except (OSError, subprocess.CalledProcessError):
        return "desconocido"


def argumentos() -> argparse.Namespace:
    p = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    p.add_argument("clips", type=pathlib.Path, help="carpeta con tus clips")
    p.add_argument("salida", type=pathlib.Path, help="carpeta nueva para los trabajos y el informe")
    p.add_argument("--referencias", type=pathlib.Path, help="carpeta con lo que se dice en cada clip")
    p.add_argument("--comparar", type=pathlib.Path, help="informe.json de otra vez")
    p.add_argument("--idioma", choices=("es", "eu"), help="el de todos los casos, diga lo que diga su nombre")
    p.add_argument("--binarios", type=pathlib.Path, help="carpeta con los programas ya compilados")
    p.add_argument("--modelos", type=pathlib.Path, default=carpeta_modelos(), help="carpeta de los modelos de whisper")
    # Los de montaje/src/ia.rs, WHISPER_ES y WHISPER_EU.
    p.add_argument("--modelo-es", default="large-v3-q5_0")
    p.add_argument("--modelo-eu", default="large-v3-eu")
    return p.parse_args()


def preparar(args) -> tuple[list[pathlib.Path], dict, dict | None]:
    """Todo lo que se puede comprobar antes de empezar."""
    args.clips, args.salida = args.clips.resolve(), args.salida.resolve()
    casos = buscar_casos(args.clips)
    if args.salida.is_relative_to(args.clips):
        raise Fallo("la salida no puede ir dentro de los clips: se analizaría como material")
    if args.salida.exists() and (not args.salida.is_dir() or any(args.salida.iterdir())):
        raise Fallo(f"{args.salida} ya tiene algo: elige una carpeta nueva")
    if args.referencias:
        args.referencias = args.referencias.resolve()
        if not args.referencias.is_dir():
            raise Fallo(f"no existe la carpeta de referencias {args.referencias}")
        if args.referencias.is_relative_to(args.clips):
            raise Fallo("las referencias no pueden ir dentro de los clips: se tomarían por el guion")
    antes = leer(args.comparar) if args.comparar else None
    if antes is not None and not {"version", "fecha", "commit", "equipo", "modelos", "casos"} <= antes.keys():
        raise Fallo(f"{args.comparar} no es un informe de este banco")
    programas = buscar_programas(args.binarios)
    archivos = [f"ggml-{m}.bin" for m in (args.modelo_es, args.modelo_eu, "silero-v5.1.2")]
    faltan = [a for a in archivos if not (args.modelos / a).is_file()]
    if faltan:
        raise Fallo(
            f"faltan modelos en {args.modelos}: {', '.join(faltan)}.\n"
            "Descárgalos en Komunta, en Ajustes › Transcriptor, o di dónde están con --modelos."
        )
    return casos, programas, antes


def main() -> int:
    for flujo in (sys.stdout, sys.stderr):
        flujo.reconfigure(encoding="utf-8")
    args = argumentos()
    try:
        carpetas, programas, antes = preparar(args)
        (args.salida / "recetas").mkdir(parents=True)
        (args.salida / "recetas" / "banco.json").write_text(
            json.dumps(RECETA, ensure_ascii=False, indent=2), encoding="utf-8"
        )
    except (Fallo, OSError) as fallo:
        print(f"banco_clips: {fallo}", file=sys.stderr)
        return 2
    env, casos, usadas = entorno(programas), [], set()
    for n, carpeta in enumerate(carpetas, 1):
        print(f"[{n}/{len(carpetas)}] {carpeta.name}: {len(videos(carpeta))} clips…", flush=True)
        caso = medir_caso(carpeta, programas, env, args)
        casos.append(caso)
        for motivo in pendientes(caso):
            print(f"    sin medir: {motivo}", file=sys.stderr, flush=True)
        if args.referencias:
            usadas |= {
                (args.referencias / carpeta.name / v.relative_to(carpeta)).with_suffix(".txt") for v in videos(carpeta)
            }
    informe = {
        "version": VERSION,
        "fecha": datetime.datetime.now().astimezone().isoformat(timespec="seconds"),
        "commit": commit(),
        "equipo": f"{platform.system()} {platform.machine()}, {os.cpu_count()} hilos",
        "modelos": {"es": args.modelo_es, "eu": args.modelo_eu},
        "avisos": avisos_de(casos, args.referencias, usadas),
        "casos": casos,
    }
    (args.salida / "informe.json").write_text(
        json.dumps(informe, ensure_ascii=False, indent=2), encoding="utf-8"
    )
    (args.salida / "informe.md").write_text(informe_md(informe, antes), encoding="utf-8")
    print(args.salida / "informe.md")
    sin_medir = [c["caso"] for c in casos if pendientes(c)]
    if sin_medir:
        print(f"banco_clips: medido a medias ({', '.join(sin_medir)}): mira «Sin medir»", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
