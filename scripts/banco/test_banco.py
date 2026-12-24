# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Komunikia
"""python -m unittest discover -s scripts/banco"""
import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import desmontar
import medir


def palabras(texto):
    return [{"i": i, "ini": i * 0.5, "fin": i * 0.5 + 0.5, "txt": t} for i, t in enumerate(texto.split())]


MATERIAL = medir.Material({"clips": [
    {"id": "A", "transcripcion": {"palabras": palabras("Hola a todos. Vamos a la plaza. Adiós.")}},
    {"id": "R", "transcripcion": None}, {"id": "S", "transcripcion": None}]})
EDITOR = medir.del_editor({
    "voz": [{"t": 0, "fin": 4, "clip": "A", "ini": 0, "hasta": 4}],
    "planos": [{"t": 0, "fin": 2, "clip": "A"}, {"t": 2, "fin": 3, "clip": "R"}, {"t": 3, "fin": 4, "clip": "A"}]})


class Medir(unittest.TestCase):
    def test_el_editor_frente_a_si_mismo_coincide_en_todo(self):
        m = medir.medir(EDITOR, EDITOR, MATERIAL)
        self.assertEqual(m["voz del editor que conserva (%)"], 100)
        self.assertEqual(m["mismo plano en la misma frase"], 1)
        self.assertEqual(m["tramo más largo con la persona (s)"], 2)

    def test_otro_plano_y_otro_sitio_se_distinguen(self):
        linea = "duracion_voz 4.00\ntrozo toma  0 A src 0.00-4.00 t 0.00\nrecurso {} t {} dur 1.00 src 0.00\n"
        for clip, t, espera in (("R", 2, "igual"), ("S", 2, "otro"), ("R", 0, "persona")):
            m = medir.de_linea(linea.format(clip, f"{t:.2f}"))
            self.assertEqual(medir.donde(t, t + 1, clip, m, EDITOR), espera)

    def test_una_frase_cortada_se_ve_y_una_entera_no(self):
        self.assertFalse(MATERIAL.cortado("A", 0, 1.5))
        self.assertTrue(MATERIAL.cortado("A", 0, 2.5))
        self.assertTrue(MATERIAL.cortado("A", 2.0, 3.5))
        self.assertFalse(MATERIAL.cortado("A", 0, 1.2, margen=0.6))

    def test_un_plano_mudo_es_apoyo_aunque_en_el_se_hable(self):
        m = medir.de_linea("duracion_voz 5.00\ntrozo toma  0 A src 0.00-1.00 t 0.00 plano\ntrozo toma  1 A src 0.00-4.00 t 1.00\n")
        self.assertEqual((len(m["voz"]), m["apoyo"]), (1, [(0.0, 1.0, "A")]))


class Desmontar(unittest.TestCase):
    def test_un_cambio_de_clip_sin_corte_parte_el_plano(self):
        vistos = [(k / 4, 50, "R" if k < 6 else "S", k / 4) for k in range(12)]
        planos = desmontar.juntar(desmontar.partir(vistos, [0.0, 3.0]))
        self.assertEqual([(p["clip"], p["fin"]) for p in planos], [("R", 1.38), ("S", 3.0)])

    def test_una_muestra_suelta_no_es_un_plano_y_un_segundo_sin_reconocer_si(self):
        vistos = [(k / 4, 50 if k != 2 else 3, "R", 0.0) for k in range(8)] + [(2 + k / 4, 2, "S", 0.0) for k in range(4)]
        planos = desmontar.juntar(desmontar.partir(vistos, [0.0, 3.0]))
        self.assertEqual([p["clip"] for p in planos], ["R", None])

    def test_la_voz_se_parte_donde_salta_la_toma(self):
        oido = [(1 + k * 0.25, "A", 5.0 if k < 8 else 9.0, 0.9) for k in range(16)]
        tramos = desmontar.tramos_de_voz(oido)
        self.assertEqual(len(tramos), 2)
        self.assertAlmostEqual(tramos[1]["ini"] - tramos[0]["hasta"], 4.0, places=1)


if __name__ == "__main__":
    unittest.main()
