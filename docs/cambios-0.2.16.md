# Komunta 0.2.16

Sobre la 0.2.15 (todo lo suyo sigue: dictado, stickers, parallax por profundidad, buzón y tareas doradas). Lo nuevo es la **IA local**: generar y mejorar material con modelos open-source en el propio ordenador, con Google solo como respaldo. Detalle en [docs/ia-local.md](ia-local.md).

- **Vídeo e imagen con IA local.** El asistente tiene la familia de herramientas «generativa»: `generar_video` (1 a 5 s, desde un texto, una imagen, un clip o el fotograma de un segundo del proyecto), `generar_imagen`, `ampliar_resolucion` (2× o 4×), `interpolar_fotogramas` (más fluidez o cámara lenta), `quitar_fondo_imagen` e `ia_local_estado`. Funcionan con ComfyUI y Wan 2.2, Z-Image Turbo, Real-ESRGAN, FILM y BiRefNet. Si lo local no puede, usa Gemini Omni / Nano Banana, siempre preguntando antes.
- **Instalador de la IA local.** `scripts/ia-local/instalar.ps1` (Windows) e `instalar.sh` (Linux) instalan ComfyUI con PyTorch para la tarjeta, los modelos del perfil (8, 12, 16 o 24 GB, o CPU), Ollama con Qwen 3.5, y dejan `ia-local.json` configurado.
- **Agente en local.** Con Ollama, el panel del asistente puede pensar en el propio ordenador, sin API ni cuota.
- **Ajustes › Montaje e IA › IA local.** Estado de la instalación, con qué piensa el agente, si se recurre a Google y botones para arrancar/abrir ComfyUI y abrir la carpeta de flujos propios.
- **Voz en off en euskera, «Maider».** Una voz de HiTZ para el lector, que instala `instalar.ps1 -VocesEuskera`.

Sin probar todavía en una tarjeta gráfica real ni con la voz real; el instalador de Windows no está firmado.
