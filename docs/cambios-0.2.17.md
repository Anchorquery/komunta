# Komunta 0.2.17

Sobre la 0.2.16. Lo nuevo está sobre todo en cómo se arma un montaje y en el asistente.

## Montaje

- **La voz se elige primero, y por frases enteras.** Ninguna toma empieza ni acaba a media frase, y lo mismo no se dice dos veces.
- **Las imágenes se eligen aparte.** La IA dice qué imagen va con cada tramo de lo que se dice y el programa las reparte: deja ver a la persona al empezar y evita los tramos largos sin imágenes y los planos repetidos.
- **El montaje se revisa mirándolo.** Antes de entregarlo, Komunta saca fotogramas de cada plano tal y como saldrá y busca fallos concretos: imagen movida, en negro, repetida, de otro asunto, textos encima de una cara o que se salen. Si falla una imagen, prueba la siguiente que tenía pensada o deja a la persona; los textos no los mueve, los señala en las notas. Tres vueltas como mucho. Suma entre uno y dos minutos por vídeo y se quita con la segunda pasada, en Ajustes › Montaje e IA.
- **Las fotos verticales del móvil salen derechas.** Las que el teléfono guarda tumbadas, con la marca de girarlas, se veían de lado en el visor y en el vídeo.
- El revisor avisa de frases cortadas, textos repetidos y recursos sin motivo.
- Los modelos de transcripción que faltan se instalan desde el propio asistente de montaje.

## Asistente

- **Parar** detiene de verdad la respuesta, y la conversación se guarda con el proyecto.
- Exporta el vídeo desde el chat y pone voz en off.
- **Permisos desactivados de serie.** El candado bajo el campo del chat (y Ajustes › Montaje e IA) los vuelve a pedir.
- Panel para generar imágenes y vídeos.

## IA

- DeepSeek y Ollama como planificadores, y selector de razonamiento por proveedor.
- IA local: se instala, se reanuda y se desinstala desde Ajustes; imágenes con FLUX.2 klein 4B y vídeo por tramos.
