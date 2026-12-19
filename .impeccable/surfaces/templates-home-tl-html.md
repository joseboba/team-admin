---
version: 1
slug: "templates-home-tl-html"
primary_target: "templates/home/tl.html"
related_targets: ["templates/base.html","templates/home/manager.html","templates/home/dev.html"]
---

# Inicio y shell del portal

Scope: shell de la aplicación y pantalla de inicio por perfil. Mode: operate.

Audience and job: el TL revisa cada mañana qué vence, quién falta y qué debe aprobar; el jefe consulta de forma ocasional; los desarrolladores piden ausencias y miran sus fechas. Escritorio y móvil pesan igual.

Constraints: plantillas Askama, HTMX, CSS propio sin build; CSP sin estilos ni scripts en línea; fuente autoalojada. No debe parecer plantilla de administración, ni colorido o juguetón, ni vacío.

## Direction contract

THESIS: el mes completo es la pieza central del inicio; el portal se lee como un planificador, no como un tablero de tarjetas. Rechaza la fila de tarjetas de resumen sobre una tabla.

OWN-WORLD: fondo azul noche (#111a2c) con riel y panel lateral más profundos (#0c1422); superficies planas redondeadas sin sombras ni bordes; Albert Sans con cifras tabulares; tres tonos apagados que cargan significado (turquesa ausencias y acción, ámbar fecha interna y avisos, rojo vencimiento), verde para lo cumplido.

STORY: quien entra ve el mes, sabe qué pasa esta semana y qué vence, y actúa desde el panel lateral.

FIRST VIEWPORT: riel de navegación de 212 px a la izquierda; al centro, título del mes con navegación y la retícula de siete columnas con celdas redondeadas y marcas por día; a la derecha, panel de 400 px con próximos vencimientos (o ausencias de la semana mientras no haya entregables) y cuatro cifras de la quincena.

FORM: Planificador nocturno, candidato propio elegido por el usuario en la ronda de decisión; seed:bd60b7fdc6dfd6a4.

SIGNATURE: la fecha anterior queda tachada junto a la nueva en toda lista de fechas; el día de hoy lleva un contorno turquesa en el calendario.

FINISH: unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance

Unresolved: nombre propio del portal; panel de vencimientos real llega con la fase 3.
