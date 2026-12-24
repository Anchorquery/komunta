# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Komunikia
"""Fotogramas de un proyecto tal y como saldría el vídeo, sin exportarlo.

    fotogramas.py <komunta.exe> <carpeta del proyecto> <carpeta de salida> <ancho>x<alto> <segundo>...

Se los pide a Komunta sin ventana (`--mcp headless`). Escribe `f000.png`,
`f001.png`... en el orden pedido.
"""
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile


def main():
    exe, proyecto, salida, tamano, *segundos = sys.argv[1:]
    ancho, alto = (int(n) for n in tamano.split("x"))
    salida = pathlib.Path(salida)
    salida.mkdir(parents=True, exist_ok=True)
    # Con otra configuración: abrir un proyecto lo apunta en «recientes», y
    # los del banco no pintan nada en los de la persona.
    aparte = tempfile.mkdtemp(prefix="komunta-banco-")
    proceso = subprocess.Popen(
        [exe, "--mcp", "headless"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL, encoding="utf-8", env={**os.environ, "APPDATA": aparte})
    cuenta = 0

    def enviar(metodo, parametros, espera=True):
        nonlocal cuenta
        mensaje = {"jsonrpc": "2.0", "method": metodo, "params": parametros}
        if espera:
            cuenta += 1
            mensaje["id"] = cuenta
        proceso.stdin.write(json.dumps(mensaje) + "\n")
        proceso.stdin.flush()
        while espera:
            linea = proceso.stdout.readline()
            if not linea:
                sys.exit("Komunta se cerró sin contestar")
            respuesta = json.loads(linea)
            if respuesta.get("id") == cuenta:
                if "error" in respuesta or respuesta["result"].get("isError"):
                    sys.exit(json.dumps(respuesta, ensure_ascii=False)[:600])
                return respuesta["result"]

    try:
        enviar("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                              "clientInfo": {"name": "banco", "version": "1"}})
        enviar("notifications/initialized", {}, espera=False)
        enviar("tools/call", {"name": "project_open", "arguments": {"path": proyecto}})
        for n, segundo in enumerate(segundos):
            enviar("tools/call", {"name": "preview_frame", "arguments": {
                "path": proyecto, "time": float(segundo), "width": ancho, "height": alto,
                "output": str(salida / f"f{n:03}.png")}})
    finally:
        proceso.stdin.close()
        try:
            proceso.wait(10)
        except subprocess.TimeoutExpired:
            proceso.kill()
        shutil.rmtree(aparte, ignore_errors=True)


if __name__ == "__main__":
    main()
