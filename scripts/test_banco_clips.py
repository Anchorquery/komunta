#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Komunikia
"""Las cuentas de `banco_clips.py`, sin clips ni programas compilados.

    python scripts/test_banco_clips.py
"""
import pathlib
import subprocess
import sys
import tempfile
import unittest

import banco_clips as banco

SCRIPT = pathlib.Path(banco.__file__)


def lanzar(*argumentos):
    return subprocess.run(
        [sys.executable, str(SCRIPT), *map(str, argumentos)], capture_output=True, text=True, encoding="utf-8"
    )


class Banco(unittest.TestCase):
    def test_words_ignore_case_and_punctuation_but_not_accents(self):
        self.assertEqual(banco.palabras("¿Qué tal, ETA zu?"), ["qué", "tal", "eta", "zu"])
        self.assertNotEqual(banco.palabras("esta"), banco.palabras("está"))
        self.assertEqual(banco.palabras("esta\u0301"), ["está"])

    def test_each_kind_of_error_is_told_apart(self):
        medida = banco.errores("el alcalde ha venido hoy".split(), "el alcalde venido hoy mismo ya".split())
        self.assertEqual((medida["cambiadas"], medida["perdidas"], medida["de_mas"]), (0, 1, 2))
        self.assertEqual(banco.errores(["uno", "dos"], ["uno", "tres"])["cambiadas"], 1)
        self.assertEqual(banco.errores(["uno", "dos"], [])["perdidas"], 2)
        self.assertEqual(banco.tasa([banco.errores(["a"] * 9, ["a"] * 9), banco.errores(["b"], ["c"])]), 0.1)
        self.assertIsNone(banco.tasa([]))

    def test_a_caption_over_another_counts_once_and_touching_ones_do_not(self):
        self.assertEqual(banco.solapes([(0, 1), (1, 2), (2, 3)]), 0)
        self.assertEqual(banco.solapes([(2, 3), (0, 5), (4, 6)]), 2)

    def test_the_montage_is_measured_from_the_project(self):
        clip = lambda kind, name, start, volume=1.0: {
            "kind": kind, "name": name, "start": start, "duration": 2.0, "volume": volume,
        }
        proyecto = {"timelines": [{"name": "Montaje · Vertical", "clips": [
            clip("video", "A", 0, 2.0), clip("video", "B", 2, 1.0), clip("video", "A", 4, 2.0),
            clip("text", "hola", 0), clip("text", "kaixo", 1.5),
        ]}]}
        analisis = {"clips": [
            {"id": "A", "nivel": {"lufs": -20.0, "pico_db": -9.0}},
            {"id": "B", "nivel": {"lufs": -14.0, "pico_db": -3.0}},
        ]}
        medida = banco.medir_montaje(proyecto, analisis)
        self.assertEqual((medida["duracion_s"], medida["subtitulos"], medida["solapes"]), (6.0, 2, 1))
        self.assertEqual([t["clip"] for t in medida["tomas"]], ["A", "B"])
        self.assertAlmostEqual(medida["diferencia_lufs"], 0.02)
        with self.assertRaises(banco.Fallo):
            banco.medir_montaje({"timelines": []}, analisis)

    def test_the_plan_takes_every_spoken_clip_whole(self):
        inventario = {"videos": [{"id": "B"}, {"id": "mudo"}, {"id": "A"}, {"id": "fallido"}]}
        habla = lambda n: {"palabras": [{"i": i} for i in range(n)]}
        analisis = {"clips": [{"id": "A", "transcripcion": habla(3)}, {"id": "mudo"}, {"id": "B", "transcripcion": habla(1)}]}
        self.assertEqual(
            banco.plan_fijo(inventario, analisis)["tomas"],
            [{"clip": "B", "desde": 0, "hasta": 0}, {"clip": "A", "desde": 0, "hasta": 2}],
        )

    def test_the_language_is_the_folder_s(self):
        self.assertEqual([banco.idioma_de(n) for n in ("es", "EU_plaza", "es-2", "estudio", "euskal")],
                         ["es", "eu", "es", None, None])

    def test_without_clips_it_says_so_and_fails(self):
        with tempfile.TemporaryDirectory() as raiz:
            raiz = pathlib.Path(raiz)
            (raiz / "clips" / "es").mkdir(parents=True)
            for clips in (raiz / "clips", raiz / "no-existe"):
                hecho = lanzar(clips, raiz / "salida")
                self.assertEqual(hecho.returncode, 2, hecho.stderr)
                self.assertFalse((raiz / "salida").exists())
            self.assertIn("No se ha medido nada", lanzar(raiz / "clips", raiz / "salida").stderr)


if __name__ == "__main__":
    unittest.main()
