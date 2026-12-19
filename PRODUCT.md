# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

- **TL (administrador).** Líder técnico de un equipo Fintech de 3 desarrolladores (backend, Flutter, Android). Usa el portal a diario para aprobar ausencias, seguir entregables y fechas, y marcar festivos cada inicio de mes.
- **Jefe (lectura).** Entra de forma ocasional a monitorear cumplimiento, roadmap y disponibilidad. No edita nada.
- **Desarrolladores.** Solicitan ausencias, actualizan el estado de sus entregables, proponen cambios de fecha y consultan sus propias métricas.

## Product Purpose

Portal administrativo interno que da al equipo un marco de trabajo medible: registra ausencias (vacaciones, permisos, earlys), entregables con fecha comprometida, fecha interna y fecha real, el roadmap, la release y el PAP de cada tarea, y calcula métricas por equipo y por persona. Éxito: el TL sabe en un vistazo qué vence, qué se movió y por qué, y quién está disponible; el jefe puede comprobarlo sin preguntar.

## Positioning

Cada cambio de fecha queda registrado con motivo y origen, y no se puede editar ni borrar. La holgura entre fecha interna y fecha comprometida es un dato de primera clase, no una convención verbal.

## Operating Context

- Equipo de 4 personas más un jefe; zona horaria America/Guatemala; jornada de 8 horas.
- Las tareas viven en Jira; el portal las lee en solo lectura y agrega fechas internas, historial y métricas.
- Festivos por país, marcados por el TL en un calendario mensual.
- Revisión semanal del TL sobre entregables de las próximas dos semanas.
- Desplegado en infraestructura personal gratuita; el servicio puede tardar cerca de un minuto en despertar.

## Capabilities and Constraints

- Perfiles: `tl` (todo), `manager` (solo lectura, sin notas de ausencias), `dev` (lo suyo y el agregado del equipo).
- Rust (Axum), plantillas Askama renderizadas en servidor, HTMX, CSS propio. Sin framework de JavaScript ni paso de build de frontend.
- Política de seguridad de contenido estricta: sin estilos ni scripts en línea, sin recursos de terceros; fuentes y estáticos servidos desde el propio binario.
- Gráficas como SVG generado en servidor.
- Interfaz en español.
- Solo texto y fechas: sin adjuntos ni imágenes subidas por usuarios.

## Brand Commitments

- Tono pedido por el TL: ejecutivo y sobrio, con una experiencia de uso agradable. No debe parecer una plantilla genérica de administración.

## Evidence on Hand

- Roadmap real del equipo transcrito en `ROADMAP.md` (14 hitos, fechas aproximadas).
- Sin logotipo ni identidad gráfica propia todavía.
- Los nombres y datos de personas en maquetas son sintéticos.

## Product Principles

1. El historial de fechas es la verdad: nada se sobrescribe.
2. Se mide para conversar, no para castigar: los cambios por alcance o dependencia externa no cuentan en contra de la persona.
3. Jira es la fuente de las tareas; el portal no pide registrar dos veces.
4. Cada perfil ve solo lo que le corresponde.
5. Lo que vence pronto va primero.
