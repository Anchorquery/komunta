#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Komunikia
"""Cuánto acierta desmontar.py con un vídeo cuyo montaje se conoce.

    control.py <lo que dio desmontar.py> <linea.txt del mismo montaje>
"""
import json
import pathlib
import sys

from medir import de_linea


def en(lista, t):
    return next((x[2] for x in lista if x[0] <= t < x[1]), None)


def main() -> int:
    d = json.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
    m = de_linea(pathlib.Path(sys.argv[2]).read_text(encoding="utf-8"))
    voz = [v[:3] for v in m["voz"]]
    visto, oido = [[(x["t"], x["fin"], x["clip"]) for x in d[k]] for k in ("planos", "voz")]
    # A menos de dos décimas de un borde no se juzga: ahí manda el redondeo.
    bordes = [t for x in [*m["apoyo"], *voz] for t in x[:2]]
    ts = [k / 10 for k in range(int(m["fin"] * 10)) if all(abs(k / 10 - b) > 0.2 for b in bordes)]
    imagen = [(t, en(m["apoyo"], t) or en(voz, t), en(visto, t)) for t in ts]
    sonido = [(t, en(voz, t), en(oido, t)) for t in ts]
    for nombre, pares in (("imagen", imagen), ("voz", sonido)):
        bien, nada = sum(a == b for _, a, b in pares), sum(b is None for _, _, b in pares)
        print(f"{nombre}: {100 * bien / len(pares):.0f} % bien, {100 * nada / len(pares):.0f} % sin reconocer, "
              f"{100 * (len(pares) - bien - nada) / len(pares):.0f} % equivocado")
    hallados = sum(any(c == e and min(b, f) - max(a, x) > 0.5 * (b - a) for x, f, e in visto) for a, b, c in m["apoyo"])
    print(f"planos de apoyo hallados: {hallados} de {len(m['apoyo'])}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
