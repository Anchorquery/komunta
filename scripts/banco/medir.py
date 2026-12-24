#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Komunikia
"""Compara montajes con el que hizo el editor a partir del mismo material.

    medir.py <editor.json> <analisis.json> [nombre=<linea.txt> ...] [--detalle]

`editor.json` lo da desmontar.py; `linea.txt` es lo que imprime el ejemplo
`linea` del crate montaje con la carpeta de un trabajo. Mide; no aprueba.
"""
from __future__ import annotations

import json
import re
import statistics
import sys

FRASE = re.compile(r"[.!?…:;]$")


def cruce(a, b, c, d):
    return max(0.0, min(b, d) - max(a, c))


class Material:
    def __init__(self, analisis: dict):
        self.clips = {c["id"]: c for c in analisis["clips"]}
        self.fichas = {**self.clips, **{i["id"]: i for i in analisis.get("imagenes", [])}}

    def palabras(self, clip):
        return ((self.clips.get(clip) or {}).get("transcripcion") or {}).get("palabras") or []

    def dicho(self, clip, a, b):
        return " ".join(p["txt"].strip() for p in self.palabras(clip) if a <= (p["ini"] + p["fin"]) / 2 < b)

    def cortado(self, clip, a, b, margen=0.0):
        """Si el tramo de voz empieza o acaba a mitad de frase; `margen`,
        lo que puede fallar el borde de un tramo reconocido de oído."""
        ps = self.palabras(clip)
        fines = [p["fin"] for p in ps if FRASE.search(p["txt"].strip())]
        b = min((f for f in fines if abs(f - b) <= margen), key=lambda f: abs(f - b), default=b)
        dentro = [k for k, p in enumerate(ps) if a - 0.05 <= (p["ini"] + p["fin"]) / 2 < b + 0.05]
        if not dentro:
            return False
        i, j = dentro[0], dentro[-1]
        antes = i > 0 and not FRASE.search(ps[i - 1]["txt"].strip()) and ps[i]["ini"] - ps[i - 1]["fin"] < 0.35
        despues = j + 1 < len(ps) and not FRASE.search(ps[j]["txt"].strip()) and ps[j + 1]["ini"] - ps[j]["fin"] < 0.35
        return antes or despues

    def ficha(self, clip):
        return ((self.fichas.get(clip) or {}).get("descripcion") or {}).get("descripcion") or ""


def del_editor(d: dict) -> dict:
    voz = [(v["t"], v["fin"], v["clip"], v["ini"]) for v in d["voz"]]
    hablan = {v[2] for v in voz}
    fin = max(v[1] for v in voz)
    # Lo que no se reconoce no es la persona, pero tampoco se sabe qué es.
    apoyo = [(p["t"], min(p["fin"], fin), p["clip"]) for p in d["planos"] if p["clip"] not in hablan and p["t"] < fin - 0.3]
    return {"fin": fin, "voz": voz, "apoyo": apoyo, "margen": 0.6}


def de_linea(texto: str) -> dict:
    leidos = re.findall(r"^trozo toma +\d+ (\S+) src ([\d.]+)-([\d.]+) t ([\d.]+)( plano)?", texto, re.M)
    trozos = [(float(t), float(t) + float(b) - float(a), c, float(a)) for c, a, b, t, plano in leidos if not plano]
    mudos = [(float(t), float(t) + float(b) - float(a), c) for c, a, b, t, plano in leidos if plano]
    apoyo = [(float(t), float(t) + float(d), c) for c, t, d in re.findall(r"^recurso (\S+) t ([\d.]+) dur ([\d.]+)", texto, re.M)]
    return {"fin": float(re.search(r"^duracion_voz ([\d.]+)", texto, re.M)[1]), "voz": trozos, "apoyo": sorted(apoyo + mudos)}


def medir(m: dict, ed: dict, mat: Material) -> dict:
    con_voz, apoyo = m["voz"], m["apoyo"]
    tapado = sum(b - a for a, b, _ in apoyo)
    persona, t = [], 0.0
    for a, b, _ in [*apoyo, (m["fin"], m["fin"], None)]:
        if a - t > 0.05:
            persona.append(a - t)
        t = max(t, b)
    comun = sum(cruce(i, i + b - a, j, j + d - c) for a, b, x, i in con_voz for c, d, y, j in ed["voz"] if x == y)
    suyo, mio = sum(b - a for a, b, _, _ in ed["voz"]), sum(b - a for a, b, _, _ in con_voz)
    en_el_editor = {c for _, _, c in ed["apoyo"] if c}
    usados = [c for _, _, c in apoyo if c]
    sitio = [donde(a, b, c, m, ed) for a, b, c in m["apoyo"] if c]
    sitio = [s for s in sitio if s]
    return {
        "duración (s)": round(m["fin"], 1),
        "planos de apoyo": len(apoyo),
        "por minuto": round(len(apoyo) / m["fin"] * 60, 1),
        "tiempo tapado (%)": round(100 * tapado / m["fin"]),
        "dura cada plano, mediana (s)": round(statistics.median(b - a for a, b, _ in apoyo), 1) if apoyo else 0,
        "tramo más largo con la persona (s)": round(max(persona, default=0), 1),
        "trozos de voz a mitad de frase": sum(mat.cortado(c, i, i + b - a, m.get("margen", 0)) for a, b, c, i in unir(con_voz)),
        "voz del editor que conserva (%)": round(100 * comun / suyo),
        "voz que el editor no usó (%)": round(100 * (1 - comun / mio)) if mio else 0,
        "planos que el editor también usó (%)": round(100 * sum(c in en_el_editor for c in usados) / len(usados)) if usados else 0,
        "tapa donde el editor tapa (%)": round(100 * sum(s != "persona" for s in sitio) / len(sitio)) if sitio else 0,
        "mismo plano en la misma frase": sum(s == "igual" for s in sitio),
    }


def unir(voz):
    """Los silencios recortados dentro de una toma no parten la frase."""
    sale = []
    for a, b, c, i in voz:
        if sale and sale[-1][2] == c and 0 <= i - (sale[-1][3] + sale[-1][1] - sale[-1][0]) < 1.5:
            u = sale[-1]
            sale[-1] = (u[0], u[0] + (i + b - a - u[3]), c, u[3])
        else:
            sale.append((a, b, c, i))
    return sale


def donde(a, b, clip, m, ed):
    """Qué enseñaba el editor en las palabras que tapa este plano."""
    cuenta = {"persona": 0.0, "otro": 0.0, "igual": 0.0}
    for x, y, c, i in m["voz"]:
        ini, fin = max(a, x), min(b, y)
        if fin <= ini:
            continue
        s0, s1 = i + ini - x, i + fin - x
        for p, q, d, j in ed["voz"]:
            if d != c:
                continue
            u, v = max(s0, j), min(s1, j + q - p)
            if v <= u:
                continue
            u, v = p + u - j, p + v - j
            tapa = 0.0
            for k, l, e in ed["apoyo"]:
                w = cruce(u, v, k, l)
                tapa += w
                cuenta["igual" if e == clip else "otro"] += w
            cuenta["persona"] += max(0.0, v - u - tapa)
    if sum(cuenta.values()) < 0.3:
        return None
    return "igual" if cuenta["igual"] > 0.2 else max(cuenta, key=cuenta.get)


def main() -> int:
    args = [a for a in sys.argv[1:] if a != "--detalle"]
    sys.stdout.reconfigure(encoding="utf-8")
    ed = del_editor(json.load(open(args[0], encoding="utf-8")))
    mat = Material(json.load(open(args[1], encoding="utf-8")))
    columnas = {"editor": medir(ed, ed, mat)}
    for par in args[2:]:
        nombre, ruta = par.split("=", 1)
        columnas[nombre] = medir(de_linea(open(ruta, encoding="utf-8").read()), ed, mat)
    print("| Medida | " + " | ".join(columnas) + " |\n|---" + "|---" * len(columnas) + "|")
    for clave in columnas["editor"]:
        print(f"| {clave} | " + " | ".join(str(c[clave]) for c in columnas.values()) + " |")
    if "--detalle" in sys.argv:
        print()
        for a, b, c in ed["apoyo"]:
            frase = " / ".join(filter(None, (mat.dicho(d, j + max(a, p) - p, j + min(b, q) - p) for p, q, d, j in ed["voz"] if cruce(a, b, p, q) > 0.1)))
            print(f"{a:5.1f}-{b:5.1f} {c}: «{frase}» -> {mat.ficha(c)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
