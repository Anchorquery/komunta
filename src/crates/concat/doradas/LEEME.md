# Tareas doradas del asistente

Cada `*.json` es una tarea: lo que pide la persona, el proyecto de partida
(`"proyecto"`, una carpeta junto a la tarea; sin él, un proyecto vacío) y
lo que tiene que quedar en la línea de tiempo. El formato y las
comprobaciones están en `src/doradas/tarea.rs`.

    concat --doradas crates/concat/doradas

corre todas con la IA que usa el asistente de la ventana (gasta API) y deja
`doradas-informe.md` aquí al lado. Para sacar tareas de turnos reales:

    concat --doradas-desde-traza <datos>/asistente/trazas.jsonl <carpeta>

Esas salen solo con las herramientas que funcionaron; falta añadirles lo
que debe quedar en la línea de tiempo.
