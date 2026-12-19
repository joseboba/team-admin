# Portal de equipo Fintech: plan de la POC

Fecha: 2026-12-19. Estado: plan y diseño (`ARCHITECTURE.md`) aprobados por el TL; construcción por fases en curso, sin despliegue hasta tener las cuentas de hosting.

## Objetivo

Portal administrativo interno para un equipo de 4 personas (TL, backend, Flutter, Android) más un jefe con acceso de lectura. Registra ausencias, entregables con sus fechas, roadmap, release y PAP, y calcula métricas por entregable y por persona.

Fuera de la infraestructura de la empresa. Todo el desarrollo en Rust. Hosting y Postgres gratuitos.

## Decisiones tomadas

| Tema | Decisión |
|---|---|
| Medición | Por entregable y por persona |
| Infraestructura | Personal, servicios gratuitos |
| Lenguaje | Rust en todo el desarrollo |
| Base de datos | Postgres |
| Jira | Con integración, solo lectura (decisión del TL, 19-dic). Ver sección "Integración con Jira" |
| Datos sensibles | Mínimos: nombre, correo, fechas. Sin motivos médicos ni documentos adjuntos |

## Supuestos a confirmar

1. "Early" = salida temprana como beneficio, medida en horas, con cupo mensual configurable por persona.
2. Un entregable tiene un solo responsable. Si trabajan varios, se parte en un entregable por persona.
3. El jefe ve métricas individuales, pero no las notas de las ausencias.
4. Un desarrollador ve sus métricas y el agregado del equipo, no los números individuales de los demás.

## Stack

- **Servidor**: Axum + Tokio.
- **Datos**: SQLx con Postgres, migraciones con `sqlx migrate`.
- **Vistas**: Askama (plantillas compiladas) + HTMX para interacción. Sin build de JavaScript; un solo binario.
- **Gráficas**: SVG generado en el servidor desde las plantillas.
- **Sesiones**: `tower-sessions` con almacenamiento en Postgres. Contraseñas con `argon2`.
- **Despliegue**: imagen Docker multi-etapa.

Alternativa descartada: Leptos (Rust también en el navegador). Más tiempo de compilación y complejidad para un portal de formularios y tablas.

## Hosting gratuito

Propuesta: **Neon** (Postgres) + **Render** (servicio web gratuito con Docker).

- Costo conocido de Render gratuito: el servicio se duerme sin tráfico y la primera carga tarda cerca de un minuto.
- Alternativa: Cloud Run (arranque en frío rápido con binario Rust), pero exige cuenta de facturación con tarjeta.

Verificado el 2026-12-19:

| Servicio | Condición gratuita | Veredicto |
|---|---|---|
| Render (web) | Se duerme tras 15 min sin tráfico, despierta en ~1 min; 750 horas de instancia al mes por workspace; sin workers gratuitos; el disco local se pierde en cada reinicio | Elegido para la aplicación |
| Neon (Postgres) | 1 GB por proyecto, 100 CU-hora al mes, se suspende tras 5 min sin uso, sin tarjeta, sin cobro por exceso | Elegido para la base |
| Render Postgres | La base gratuita expira a los 30 días | Descartado |
| Koyeb | Fuentes contradictorias sobre si aún hay plan gratuito para cuentas nuevas tras su compra en 2026 | Descartado |
| Cloud Run | Capa gratuita ligada a cuenta de facturación; cifras sin confirmar | Alternativa si el minuto de espera de Render molesta |

Consecuencias de diseño: nada se guarda en disco local; la sincronización con Jira no puede depender solo de una tarea periódica porque el servicio se duerme.

## Integración con Jira

Jira es la fuente de las tareas; el portal no las duplica.

- **Dirección**: solo lectura. El portal nunca escribe en Jira.
- **Qué trae**: clave, resumen, estado, responsable, épica, versión de entrega (`fixVersion`), fecha de vencimiento y fechas de cambio de estado.
- **Qué agrega el portal**: fecha interna, historial de cambios de fecha con motivo, estimación en días, enlace a hito del roadmap.
- **Alcance**: una consulta JQL configurable por el TL (proyecto y épicas de Fintech). Nada fuera de esa consulta se guarda.
- **Sincronización**: tarea periódica cada 30 minutos y botón "sincronizar ahora" para el TL.
- **Cambios de fecha en Jira**: si cambia la fecha de vencimiento, el portal crea la fila en `date_changes` y pide el motivo al TL.
- **Credencial**: token de API de Atlassian del TL, con permisos de solo lectura si el sitio lo permite. Vive como secreto del hosting, nunca en el repo ni en la base de datos.
- **Cliente**: `reqwest` contra la API REST de Jira Cloud.

Riesgo que queda a decisión del TL: un token corporativo y datos de tareas de la empresa quedan en un servicio personal. Mitigación: token de solo lectura, alcance acotado por JQL, rotación del token, y revisar si la política de la empresa lo permite.

## Perfiles

| Perfil | Puede |
|---|---|
| `tl` | Todo: usuarios, aprobar ausencias, crear y editar entregables, roadmap, releases, ver todas las métricas |
| `manager` | Solo lectura: roadmap, entregables, métricas de equipo e individuales, calendario de ausencias sin notas |
| `dev` | Solicitar ausencias, actualizar estado de sus entregables, proponer cambio de fecha con motivo, ver sus métricas y el agregado del equipo |

Sin registro abierto: el TL crea los usuarios.

### Gestión de usuarios (solo `tl`)

- Crear usuario con nombre, correo, especialidad y perfil.
- Cambiar el perfil de un usuario existente.
- Habilitar y deshabilitar. Un usuario deshabilitado no puede entrar y sus sesiones abiertas se cierran al instante; su historial (ausencias, entregables, métricas) se conserva.
- Restablecer contraseña: el TL genera una temporal y el usuario la cambia al entrar.
- Protección: el TL no puede deshabilitarse ni quitarse el perfil `tl` a sí mismo si es el único.

## Modelo de datos

- `users`: id, name, email, password_hash, role (`tl`, `manager`, `dev`), specialty, active.
- `absence_types`: id, name (`vacation`, `permission`, `early`), unit (`day`, `hour`).
- `absence_quotas`: user_id, absence_type_id, period, amount.
- `absences`: id, user_id, absence_type_id, start_date, end_date, hours, status (`pending`, `approved`, `rejected`), note, decided_by, decided_at.
- `releases`: id, name, target_date, released_at.
- `milestones`: id, title, epic_code, start_date, dev_end_date, qa_end_date, description. Es la copia del roadmap; `dev_end_date` es la fecha que compromete al equipo de desarrollo.
- `deliverables`: id, title, pap_key, jira_key, jira_status, jira_synced_at, milestone_id, release_id, owner_id, estimate_days, committed_date, internal_date, delivered_at, status (`todo`, `in_progress`, `in_review`, `delivered`, `cancelled`).
- `jira_sync_runs`: id, started_at, finished_at, issues_read, issues_changed, error.
- `date_changes`: id, deliverable_id, field (`committed`, `internal`), old_date, new_date, reason_category (`scope`, `external_dependency`, `estimation`, `absence`, `bug`), reason_note, changed_by, changed_at. Solo inserción, nunca se edita ni borra.

Regla: `committed_date` e `internal_date` solo cambian a través de una operación que inserta en `date_changes` en la misma transacción.

## Métricas

### Por entregable y equipo

- Cumplimiento: % entregado en o antes de `committed_date`, y en o antes de `internal_date`.
- Desvío: días entre `delivered_at` y la `committed_date` original (la primera, no la última).
- Replanificaciones: cantidad de filas en `date_changes`, agrupadas por `reason_category`.
- Consumo de holgura: (`delivered_at` − `internal_date`) / (`committed_date` − `internal_date`).
- Disponibilidad: días de ausencia aprobada por mes contra hitos del roadmap.

### Por persona

- Cumplimiento sobre fecha interna: % de sus entregables a tiempo.
- Desvío promedio en días.
- Replanificaciones atribuibles: solo las de categoría `estimation` y `bug`. Las de `scope` y `external_dependency` se muestran aparte y no cuentan en contra.
- Rendimiento: suma de `estimate_days` entregados / días hábiles disponibles (hábiles menos ausencias aprobadas). Es el número que muestra el desbalance 150 % contra 50 %.
- Ausencias: días y horas por tipo, saldo contra cupo.

Límite a tener presente: backend, Flutter y Android no son comparables en bruto. El rendimiento depende de quién estima. La vista compara a cada persona contra su propio historial y contra sus propias estimaciones, además del promedio del equipo.

## Pantallas

1. Login.
2. Inicio por perfil: próximos vencimientos, ausencias de la semana, alertas de fecha interna en riesgo.
3. Ausencias: solicitud, bandeja de aprobación (TL), calendario mensual del equipo, saldos.
4. Entregables: lista con filtros (persona, release, hito, estado), detalle con historial de fechas, formulario de cambio de fecha con motivo obligatorio.
5. Roadmap: línea de tiempo de hitos con plan contra real.
6. Releases: lista y entregables de cada una con su PAP.
7. Métricas: tablero de equipo y vista por persona.
8. Administración (TL): usuarios, cupos, tipos de ausencia.

## Fases

Cada fase termina desplegada y verificable en la URL pública.

| Fase | Contenido | Criterio de aceptación |
|---|---|---|
| 0 | Verificar planes gratuitos, crear repo, esqueleto Axum, Dockerfile, despliegue con página de salud y conexión a Postgres | URL pública responde y lee de la base |
| 1 | Migraciones de `users`, login, sesiones, guardas por perfil, administración de usuarios | Los 3 perfiles entran y ven solo lo permitido; pruebas de autorización pasan |
| 2 | Ausencias: tipos, cupos, solicitud, aprobación, calendario, saldos | Un `dev` solicita, el `tl` aprueba, el saldo baja, el `manager` no ve la nota |
| 3 | Entregables, releases, PAP, historial de fechas, sincronización de solo lectura con Jira | Cambiar una fecha sin motivo falla; el historial muestra todos los cambios; las tareas de la consulta JQL aparecen con su estado y versión |
| 4 | Roadmap: carga de hitos desde `ROADMAP.md`, línea de tiempo plan contra real | Los hitos de la imagen están cargados y enlazados a entregables |
| 5 | Métricas de equipo y por persona, con gráficas SVG | Los números coinciden con un cálculo manual sobre datos de prueba |
| 6 | Pulido visual con los skills de diseño (`impeccable`, `frontend-design`), responsive, estados vacíos | Revisión visual aprobada por el TL |

## Ejecución con los agentes

1. `buscador`: fase 0, verificación de planes gratuitos vigentes.
2. `arquitecto`: detalla rutas, migraciones SQL y estructura de módulos a partir de este plan.
3. Aprobación del TL.
4. `ingeniero`: una fase por vez, con `cargo build`, `cargo test` y `cargo clippy` en cada cierre.
5. `gerente`: revisa cada fase contra su criterio de aceptación.

## Insumos pendientes

- Roadmap: transcrito en `ROADMAP.md` con fechas aproximadas; falta confirmarlas.
- Jira: proyecto y consulta JQL del espacio Fintech, y token de API de solo lectura (lo crea el TL).
- Confirmación de los 4 supuestos.
- Cuentas en el hosting elegido: las crea el TL; las credenciales no pasan por los agentes.
