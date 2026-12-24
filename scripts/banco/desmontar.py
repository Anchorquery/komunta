#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Komunikia
"""Desmonta un vídeo ya montado: qué clip del material se ve y cuál se oye.

    desmontar.py <vídeo final> <carpeta del material> <salida.json>

La imagen se reconoce por puntos (SIFT) contra fotogramas del material; la voz,
por correlación de la onda. No usa IA ni red. Necesita numpy, scipy, OpenCV y
ffmpeg/ffprobe (en el PATH o en la carpeta de la variable FFMPEG_DIR).

La salida tiene:
  planos  [{t, fin, clip, src, parecido}]  lo que se ve, corte a corte
  voz     [{t, fin, clip, ini, hasta}]     lo que se oye, y de qué segundos
Lo que no se reconoce lleva clip null: un rótulo, una cortinilla, un archivo
que no está en el material. No se inventa.
"""
from __future__ import annotations

import collections
import concurrent.futures as cf
import json
import os
import pathlib
import pickle
import subprocess
import sys

import cv2
import numpy as np
from scipy import fft as sfft

VIDEO = {".mov", ".mp4", ".m4v", ".mkv", ".avi"}
FOTO = {".jpg", ".jpeg", ".png", ".webp"}
ALTO = 480
FPS_MATERIAL = 2.0
FPS_FINAL = 4.0
HZ = 8000
VENTANA, SALTO = 1.5, 0.25
# Puntos que casan tras quitar los que no cuadran: menos es casualidad.
CASAN = 14
OIDO = 0.35


def programa(nombre: str) -> str:
    carpeta = os.environ.get("FFMPEG_DIR")
    return str(pathlib.Path(carpeta) / nombre) if carpeta else nombre


def medidas(ruta: pathlib.Path) -> tuple[int, int, float]:
    orden = [programa("ffprobe"), "-v", "error", "-select_streams", "v:0", "-show_entries",
             "stream=width,height:stream_side_data=rotation:format=duration", "-of", "json", str(ruta)]
    d = json.loads(subprocess.run(orden, capture_output=True, check=True).stdout)
    s = d["streams"][0]
    giro = next((abs(int(x["rotation"])) for x in s.get("side_data_list", []) if "rotation" in x), 0)
    w, h = s["width"], s["height"]
    return (h, w, float(d["format"]["duration"])) if giro % 180 == 90 else (w, h, float(d["format"]["duration"]))


def fotogramas(ruta: pathlib.Path, fps: float, alto: int = ALTO) -> np.ndarray:
    w, h, _ = medidas(ruta)
    ancho = max(2, round(w * alto / h / 2) * 2)
    orden = [programa("ffmpeg"), "-v", "error", "-threads", "2", "-i", str(ruta), "-vf",
             f"fps={fps},scale={ancho}:{alto}", "-pix_fmt", "gray", "-f", "rawvideo", "-"]
    crudo = subprocess.run(orden, capture_output=True, check=True).stdout
    return np.frombuffer(crudo, np.uint8).reshape(-1, alto, ancho)


def foto(ruta: pathlib.Path) -> np.ndarray:
    img = cv2.imdecode(np.fromfile(ruta, np.uint8), cv2.IMREAD_GRAYSCALE)
    return cv2.resize(img, (max(2, round(img.shape[1] * ALTO / img.shape[0])), ALTO), interpolation=cv2.INTER_AREA)[None]


def sonido(ruta: pathlib.Path) -> np.ndarray:
    orden = [programa("ffmpeg"), "-v", "error", "-i", str(ruta), "-vn", "-ac", "1", "-ar", str(HZ), "-f", "f32le", "-"]
    onda = np.frombuffer(subprocess.run(orden, capture_output=True).stdout, np.float32)
    # Fuera los graves: ahí manda la música.
    return np.diff(onda, prepend=0).astype(np.float32) if len(onda) else onda


def puntos(img: np.ndarray, sift) -> tuple:
    kp, des = sift.detectAndCompute(img, None)
    if des is None:
        return np.zeros((0, 2), np.float32), np.zeros((0, 128), np.float32)
    des = np.sqrt(des / (des.sum(1, keepdims=True) + 1e-7))
    return np.float32([k.pt for k in kp]), des.astype(np.float32)


def casan(a: tuple, b: tuple) -> int:
    if len(a[0]) < 8 or len(b[0]) < 8:
        return 0
    cerca = a[1] @ b[1].T
    dos = np.partition(cerca, -2, axis=1)[:, -2:]
    d1, d2 = np.sqrt(np.maximum(0, 2 - 2 * dos[:, 1])), np.sqrt(np.maximum(0, 2 - 2 * dos[:, 0]))
    bien = np.where(d1 < 0.8 * d2)[0]
    if len(bien) < 8:
        return 0
    _, dentro = cv2.estimateAffinePartial2D(a[0][bien], b[0][cerca[bien].argmax(1)], ransacReprojThreshold=5)
    return int(dentro.sum()) if dentro is not None else 0


def preparar(ruta: pathlib.Path) -> tuple:
    es_foto = ruta.suffix.lower() in FOTO
    imgs = foto(ruta) if es_foto else fotogramas(ruta, FPS_MATERIAL)
    sift = cv2.SIFT_create(500)
    return ruta.stem, es_foto, [puntos(i, sift) for i in imgs], (np.zeros(0, np.float32) if es_foto else sonido(ruta))


class Indice:
    """Qué fotogramas del material se parecen a uno, sin mirarlos todos:
    cada punto es una «palabra» y se comparan las palabras que salen."""

    PALABRAS = 512

    def __init__(self, banco: list[tuple]):
        self.banco = banco
        azar = np.random.default_rng(1)
        todos = np.concatenate([p[1][:120] for _, _, p in banco if len(p[1])])
        muestra = todos[azar.choice(len(todos), min(30000, len(todos)), replace=False)]
        cv2.setRNGSeed(1)
        fin = (cv2.TERM_CRITERIA_EPS + cv2.TERM_CRITERIA_MAX_ITER, 8, 1e-3)
        _, _, self.centros = cv2.kmeans(muestra, min(self.PALABRAS, len(muestra)), None, fin, 1, cv2.KMEANS_RANDOM_CENTERS)
        self.centros /= np.linalg.norm(self.centros, axis=1, keepdims=True) + 1e-9
        cuentas = np.stack([self.contar(p[1]) for _, _, p in banco])
        self.peso = np.log((1 + len(banco)) / (1 + (cuentas > 0).sum(0)))
        self.filas = self.unidad(cuentas)

    def contar(self, des: np.ndarray) -> np.ndarray:
        if not len(des):
            return np.zeros(len(self.centros), np.float32)
        return np.bincount((des @ self.centros.T).argmax(1), minlength=len(self.centros)).astype(np.float32)

    def unidad(self, cuentas: np.ndarray) -> np.ndarray:
        v = np.sqrt(cuentas) * self.peso
        return v / (np.linalg.norm(v, axis=-1, keepdims=True) + 1e-9)

    def reconocer(self, img: np.ndarray, candidatos: int = 50) -> tuple:
        """(puntos que casan, clip, segundo) del que más se parece."""
        mio = puntos(img, cv2.SIFT_create(500))
        cerca = self.filas @ self.unidad(self.contar(mio[1]))
        return max(((casan(mio, self.banco[k][2]), *self.banco[k][:2]) for k in np.argsort(-cerca)[:candidatos]),
                   key=lambda x: x[0])


def leer_material(material: pathlib.Path, cache: pathlib.Path, hilos) -> list[tuple]:
    rutas = sorted(p for p in material.iterdir() if p.suffix.lower() in VIDEO | FOTO)
    firma = [(p.name, p.stat().st_size) for p in rutas] + [ALTO, FPS_MATERIAL]
    if cache.exists():
        with cache.open("rb") as f:
            guardada, listos = pickle.load(f)
        if guardada == firma:
            return listos
    listos = list(hilos.map(preparar, rutas))
    with cache.open("wb") as f:
        pickle.dump((firma, listos), f, protocol=4)
    return listos


def cortes(video: pathlib.Path) -> tuple[list[int], int, float]:
    """Los fotogramas donde cambia el plano, a 30 por segundo."""
    f = fotogramas(video, 30, 96).astype(np.float32)
    f = (f - f.mean((1, 2), keepdims=True)) / (f.std((1, 2), keepdims=True) + 8)
    dif = np.abs(np.diff(f, axis=0)).mean((1, 2))
    fondo = np.array([np.median(dif[max(0, i - 8):i + 9]) for i in range(len(dif))])
    sitios: list[int] = []
    for i in np.where((dif > 0.32) & (dif > 3.5 * fondo + 0.05))[0]:
        if not sitios or i + 1 - sitios[-1] > 6:
            sitios.append(int(i) + 1)
    return sitios, len(f), 30.0


def oir(final: np.ndarray, ondas: dict[str, np.ndarray], hilos) -> list[tuple]:
    """Para cada ventana de la voz final: (centro, clip, desfase, parecido)."""
    n = int(VENTANA * HZ)
    inicios = np.arange(0, len(final) - n, int(SALTO * HZ))
    mejor = [(float((i + n / 2) / HZ), None, 0.0, 0.0) for i in inicios]

    def una(par):
        nombre, onda = par
        if len(onda) < n:
            return nombre, None
        largo = sfft.next_fast_len(len(onda) + n, real=True)
        F = sfft.rfft(onda, largo)
        suma = np.concatenate([[0], np.cumsum(onda.astype(np.float64) ** 2)])
        energia = np.sqrt(np.maximum(suma[n:] - suma[:-n], 1e-9))
        sale = []
        for i in inicios:
            v = final[i:i + n]
            norma = float(np.linalg.norm(v))
            if norma < 1e-3:
                sale.append((0.0, 0.0))
                continue
            c = sfft.irfft(F * np.conj(sfft.rfft(v, largo)), largo)[:len(energia)] / (energia * norma)
            k = int(c.argmax())
            sale.append((float(c[k]), (k - int(i)) / HZ))
        return nombre, sale

    for nombre, sale in hilos.map(una, ondas.items()):
        for j, (p, desfase) in enumerate(sale or []):
            if p > mejor[j][3]:
                mejor[j] = (mejor[j][0], nombre, desfase, p)
    return mejor


def tramos_de_voz(oido: list[tuple]) -> list[dict]:
    tramos: list[dict] = []
    for centro, clip, desfase, p in oido:
        if p < OIDO:
            continue
        u = tramos[-1] if tramos else None
        if u and u["clip"] == clip and abs(u["desfase"] - desfase) < 0.03 and centro - u["b"] < 1.6:
            u["b"] = centro
            u["p"].append(p)
        else:
            tramos.append({"clip": clip, "desfase": desfase, "a": centro, "b": centro, "p": [p]})
    tramos = [t for t in tramos if len(t["p"]) >= 2]
    sale = []
    for i, t in enumerate(tramos):
        # Una ventana se reconoce cuando la mayor parte es del tramo: el
        # borde está cerca del punto medio entre dos ventanas vecinas.
        a = (tramos[i - 1]["b"] + t["a"]) / 2 if i and t["a"] - tramos[i - 1]["b"] < VENTANA else max(0, t["a"] - VENTANA / 2)
        b = (t["b"] + tramos[i + 1]["a"]) / 2 if i + 1 < len(tramos) and tramos[i + 1]["a"] - t["b"] < VENTANA else t["b"] + VENTANA / 2
        sale.append({"t": round(a, 2), "fin": round(b, 2), "clip": t["clip"], "ini": round(max(0, a + t["desfase"]), 2),
                     "hasta": round(b + t["desfase"], 2), "parecido": round(float(np.median(t["p"])), 2)})
    return sale


def partir(vistos: list[tuple], bordes: list[float]) -> list[dict]:
    """Los planos: entre dos cortes, y donde cambia el clip reconocido."""
    planos = []
    for a, b in zip(bordes, bordes[1:]):
        dentro = [(t, clip if n >= CASAN else None, s, n) for t, n, clip, s in vistos if a <= t < b]
        grupos: list[list] = []
        for x in dentro:
            if grupos and grupos[-1][-1][1] == x[1]:
                grupos[-1].append(x)
            else:
                grupos.append([x])
        # Una muestra suelta, o sin reconocer entre reconocidas, no es un plano.
        # Un segundo entero sin reconocer sí lo es: una cortinilla, un rótulo.
        firmes = [g for g in grupos if len(g) >= (2 if g[0][1] else FPS_FINAL)]
        if not firmes and grupos:
            firmes = [max(grupos, key=lambda g: (len(g), sum(x[3] for x in g)))]
        if not firmes:
            planos.append({"t": a, "fin": b, "clip": None, "src": None, "parecido": 0})
            continue
        lindes = [a, *((x[-1][0] + y[0][0]) / 2 for x, y in zip(firmes, firmes[1:])), b]
        for g, ini, fin in zip(firmes, lindes, lindes[1:]):
            planos.append({"t": ini, "fin": fin, "clip": g[0][1], "src": g[0][2] if g[0][1] else None,
                           "parecido": max(x[3] for x in g) if g[0][1] else 0})
    return planos


def juntar(planos: list[dict]) -> list[dict]:
    """Un destello o un título a pantalla completa no parte el plano que sigue."""
    sale: list[dict] = []
    for p in planos:
        u = sale[-1] if sale else None
        if u and u["fin"] - u["t"] < 0.2:
            sale[-1] = {**p, "t": u["t"]}
        elif u and (p["clip"] == u["clip"] or p["fin"] - p["t"] < 0.2):
            u["fin"] = p["fin"]
            u["parecido"] = max(u["parecido"], p["parecido"])
        else:
            sale.append(dict(p))
    for p in sale:
        p["t"], p["fin"] = round(p["t"], 2), round(p["fin"], 2)
    return sale


def main() -> int:
    video, material, salida = map(pathlib.Path, sys.argv[1:4])
    cv2.setNumThreads(1)
    with cf.ThreadPoolExecutor(5) as hilos:
        tarea_cortes = hilos.submit(cortes, video)
        listos = leer_material(material, salida.with_suffix(".material"), hilos)
        ondas = {n: o for n, _, _, o in listos if len(o)}
        oido = oir(sonido(video), ondas, hilos)
        sitios, total, fps = tarea_cortes.result()
        indice = Indice([(n, k / FPS_MATERIAL, p) for n, _, ps, _ in listos for k, p in enumerate(ps)])
        muestras = fotogramas(video, FPS_FINAL)

        # Todas las muestras: un corte suave no lo ve la diferencia entre
        # fotogramas, pero sí que cambie lo que se reconoce.
        vistos = [(k / FPS_FINAL + 0.5 / FPS_FINAL, *r) for k, r in enumerate(hilos.map(indice.reconocer, muestras))]
        planos = juntar(partir(vistos, [0.0, *(s / fps for s in sitios), total / fps]))
    fotos = [n for n, es_foto, _, _ in listos if es_foto]
    datos = {"video": video.name, "duracion": round(total / fps, 2), "planos": planos, "voz": tramos_de_voz(oido), "fotos": fotos}
    salida.write_text(json.dumps(datos, ensure_ascii=False, indent=1), encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
