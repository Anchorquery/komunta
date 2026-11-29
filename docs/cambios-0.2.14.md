# Komunta 0.2.14

Compilación local de Windows x86_64 preparada el 28 de noviembre de 2026. Se numera 0.2.14 para quedar por encima de Concat v0.2.13, la última release del proyecto del que viene Komunta (jub0t/Concat). El actualizador de Komunta lee las releases de Anchorquery/komunta y ofrece siempre la versión más alta.

- Al guardar el montaje o crear una versión, el trabajo pasa a `listo`, con proyecto, versión y formatos. Antes podía conservar `planificando` aunque el vídeo ya se hubiera exportado.
- Se limpian los errores de un intento anterior después de guardar correctamente.
- El guardado fallido no marca el trabajo como terminado; hay pruebas de regresión para ambos casos.
- El paquete de distribución incluye una guía de primer arranque, con la preparación de los modelos de castellano y euskera antes de montar.
- Whisper habilita la GPU registrada en ejecución también cuando Vulkan se distribuye como módulo dinámico, sin depender del valor predeterminado de las features de whisper-rs.
- La compilación local de distribución enlaza Whisper compartido y carga las variantes de CPU y Vulkan del runtime Windows incluido.
- Selector persistente Automático / CPU / GPU en Ajustes › Montaje e IA y en Armar montaje. Se aplica al análisis de voz y a los subtítulos automáticos.
- Recomendación a partir de la GPU compatible y una estimación de memoria para los modelos elegidos. CPU permanece disponible aunque exista GPU; pedir una GPU ausente muestra el motivo e impide iniciar ese trabajo.
- El progreso del análisis indica CPU o GPU, y cambiar de dispositivo recarga el contexto de transcripción que estuviera en caché.
- Siete regresiones de selección de dispositivo; 122 pruebas del motor de montaje aprobadas, incluida la persistencia de la preferencia y la compatibilidad con ajustes antiguos.
- «¿Qué quieres?» es opcional y lo dice: con el campo vacío, la IA sigue el guion y el material de la carpeta (guion y subtítulos reconocidos por el nombre del documento), sin que haya que nombrar archivos ni tomas.
- Subtítulos del documento: se usan tal cual, y la voz que el documento no cubre (una frase que no tiene o que se dijo de otra forma) se subtitula en el idioma del documento y queda anotada. Antes esas frases podían quedarse sin subtítulo.
- Nueva comprobación «Voz sin subtítulo» en la revisión: tres o más palabras seguidas sin línea en un vídeo subtitulado de principio a fin; la IA puede corregirla.
- La tarjeta de revisión muestra las notas que la IA deja en su plan («Nota de la IA: …»), como una parte del guion sin grabar o los subtítulos que escribió ella. Antes se perdían al leer el plan.
- **Plantillas de marca desde la app.** En Armar montaje, junto a Marca, «Nueva plantilla» y «Editar plantilla» abren un editor: nombre, imagen o vídeo de inicio y de final, segundos de una cortinilla de imagen y fundido desde negro, tipografía y tamaño de los cuatro tipos de subtítulo (con «Añadir tipografía»), colores de texto y borde, luz cálida y música. Los archivos se copian dentro de la plantilla y el `kit.yaml` conserva las claves que el editor no conoce.
- La cortinilla de inicio (`apertura`) va antes de la primera palabra y desplaza el resto del montaje; la de cierre admite imagen además de vídeo. Ambas se ajustan a cada formato y admiten variantes `_16x9` y `_1x1`.
- Armar montaje ofrece **Encuadre** cuando se pide 16:9 o 1:1: **Fondo borroso** (el vídeo vertical entero, con una copia borrosa a los lados; como hasta ahora) o **Llenar el cuadro** (se recorta arriba y abajo con la cara dentro). Las tarjetas de la plantilla se ven siempre enteras.
- El paso «Qué quieres» se desplaza cuando la ventana es baja; antes, en una pantalla de 768 px, los botones Atrás y Siguiente quedaban fuera.
- Armar montaje ofrece **Ritmo** (Natural / Ágil) y **Énfasis** (Destello / Sin destello) sin escribir nada en «¿Qué quieres?».
- Tarjeta de revisión: botón **Corregir con IA** cuando hay avisos que la IA puede corregir; crea la versión siguiente solo si el plan nuevo puntúa mejor. Lo que deja el vídeo incompleto (una sección del guion sin grabar) sale arriba en rojo. Las notas se pliegan, se marcan como revisadas y se copian. Las tomas con subtítulos escritos por la IA llevan la etiqueta «IA» y se pueden filtrar.
- Ajustes › Montaje e IA › **Revisar y corregir solo**: la segunda pasada automática se puede desactivar.
- **Exportar todos los formatos de una vez**: un archivo por formato de la versión abierta del montaje, con el nombre del formato, y opcionalmente un `.srt` junto a cada vídeo.
- La lista de marcas muestra el nombre de cada plantilla, no el de su carpeta.
- Al guardar una plantilla, queda elegida en Marca aunque antes se hubiera elegido otra a mano en la lista.
- Una plantilla nueva se guarda en una carpeta con su nombre (por ejemplo `ayuntamiento-de-andoain`), aunque se le pusieran las imágenes antes de escribirlo.
- El panel de guion y la revisión usan todo el ancho del panel desde que se abre; antes el texto se cortaba a 40 caracteres hasta cambiar el tamaño de la ventana.
- Los interruptores de la exportación muestran su texto completo.
- La puntuación de la corrección ya no muestra «-0,00».
- El resumen de Exportar («90 clips · 46 títulos») sale en el idioma de la interfaz; antes decía «titles» en inglés.
- El aviso «subtítulos escritos por la IA» y la etiqueta «IA» solo aparecen cuando el material trae un documento de subtítulos con el que compararlos.

Base del código: rama `panel-agente`, fusionada en `main`. El instalador de Windows se compila en local (perfil quick, sin firma) y se publica en la release v0.2.14 de GitHub con su `manifest.json`; no hay paquetes de macOS, Linux ni Android en esta release.
