# Komunta 0.2.15

Compilación local de Windows x86_64 preparada el 5 de diciembre de 2026, sobre la 0.2.14. Las novedades son del asistente de la ventana y del montaje sin vigilar.

- **Dictado en el asistente.** Botón de micrófono junto a Enviar: lo que se dice se transcribe con Whisper en el propio equipo y queda escrito en el campo, listo para revisar antes de enviarlo.
- **Stickers.** Una biblioteca de imágenes con fondo transparente en la carpeta `stickers` de los datos de la app, donde el equipo puede dejar sus PNG. El asistente los lista, pone uno encima del vídeo con una entrada animada y genera uno nuevo con el modelo de imagen de Gemini; generar siempre pide permiso antes, porque gasta API.
- **Parallax por profundidad.** `parallax_foto` tiene un modo «profundidad»: Depth Anything V2 Small parte la foto en planos (de 2 a 4) y los cercanos se mueven y se acercan más que el fondo. El modelo es un paquete aparte, «vision:depth», que se descarga y se quita desde Ajustes, como los demás modelos de imagen.
- **Conversaciones largas.** Cuando la conversación con el asistente pasa de unos 48 000 tokens, lo anterior a los dos últimos pedidos se resume, para que el asistente no pierda el hilo ni se encarezca cada turno.
- **Buzón.** `concat --buzon <carpeta>` vigila una carpeta y monta cada trabajo que llega, sin ventana: deja el proyecto en «REVISAR» y exporta los vídeos con su `.srt` y un informe. Con `--una-vez` procesa lo que haya y termina. Sustituye al antiguo `vigilante.py`, sin Python.
- **Tareas doradas.** `concat --doradas <carpeta>` pasa por el asistente cada tarea de la carpeta, sobre una copia de su proyecto y sin ventana, y escribe `doradas-informe.md` con lo que falló y `doradas-trazas.jsonl` con lo que hizo la IA. `--doradas-desde-traza <trazas.jsonl> <carpeta>` crea tareas a partir de turnos reales. Las cuatro tareas de ejemplo salen bien con Gemini 3.8 Flash. Cada corrida usa la IA de verdad y gasta API.
- «Guardian Review» aparece traducido.

Base del código: rama `panel-agente`. El instalador de Windows se compila en local (perfil quick, sin firma); no hay paquetes de macOS, Linux ni Android.
