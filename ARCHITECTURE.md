# ARCHITECTURE.md: Portal de equipo Fintech (POC en Rust)

Fecha: 2026-12-19. Se basa en `/home/jebo/Documents/Personal/portal-equipo/PLAN.md` (aprobado) y `/home/jebo/Documents/Personal/portal-equipo/ROADMAP.md`.

Qué verifiqué en esta sesión, todo en el scratchpad y sin tocar la carpeta del proyecto:
- **Versiones.** Las consulté con `cargo search` y `cargo info`.
- **Compatibilidad.** Armé un crate de prueba con exactamente estas dependencias y features. Pasó `cargo check`, incluidos `SessionManagerLayer` con `PostgresStore`, `askama_web::WebTemplate` como respuesta de Axum, `sqlx::migrate!`, `#[sqlx::test]` y `tower::ServiceExt::oneshot`. También compilaron las llamadas de hash y verificación de argon2 0.6 y la contraseña aleatoria con rand 0.10.
- **Árbol de dependencias.** Queda una sola versión de `sqlx-core` (0.9.1) y una sola de `axum-core` (0.5.6). Con `tls-rustls-aws-lc-rs`, `ring` desaparece del árbol.
- **SQL.** Las migraciones 0001 a 0006 y las consultas de métricas y roadmap corrieron sin errores en un contenedor `postgres:17-alpine` desechable, que ya detuve. Probé a mano la guarda de fechas, el solo-inserción de `date_changes`, la protección del último `tl`, el incremento de `auth_version`, la exclusión de ausencias solapadas, la FK compuesta tipo-unidad, `business_days` y `absence_days`, y el parseo de la fecha de Jira con zona horaria.
- **Imágenes Docker.** Existen `rust:1.98-trixie`, `debian:trixie-slim` y `postgres:17-alpine`. `gcr.io/distroless/cc-debian13` no apareció.
- **Sin verificar.** El formato exacto de la API de Jira Cloud (sección 5.7) lo tomo de lo que conozco, no lo consulté en vivo. Hay que contrastarlo con la documentación vigente al empezar la fase 3. El mock de pruebas sigue el formato descrito aquí.

---

## 0. Decisiones del TL posteriores al diseño (2026-12-19)

Estas decisiones mandan sobre cualquier sección que las contradiga.

- **Diseño aprobado.** Se construye la POC por fases. Las cuentas de hosting llegan después: no hay despliegue ni push hasta que el TL las entregue; cada fase cierra con build, pruebas e imagen Docker funcionando en local.
- **Zona horaria.** `APP_TIMEZONE=America/Guatemala`.
- **Jornada.** 8 horas; un early se mide contra esa jornada.
- **Festivos: calendario por país que marca el TL cada inicio de mes.** Sustituye la pregunta abierta 1.
  - Tabla `countries (code char(2) primary key, name text not null)`, administrada por el TL. Semilla: `('GT', 'Guatemala')`.
  - `users.country_code char(2) not null default 'GT' references countries (code)`, editable en la gestión de usuarios. Entra en la migración de usuarios (fase 1), junto con `countries`.
  - Tabla `holidays (country_code char(2) not null references countries (code), day date not null, name text not null check (length(btrim(name)) between 1 and 120), primary key (country_code, day))`. Fase 2.
  - Tabla `holiday_reviews (country_code char(2) not null references countries (code), month_start date not null check (extract(day from month_start) = 1), reviewed_by bigint not null references users (id), reviewed_at timestamptz not null default now(), primary key (country_code, month_start))`. Fase 2. El TL marca un mes como revisado; si el mes en curso no está revisado para algún país con usuarios activos, su inicio muestra el aviso "Marca los festivos de este mes".
  - Rutas (fase 2): `GET /holidays?month=YYYY-MM` (tl, manager, dev): calendario mensual con una fila por país y los festivos marcados. `POST /admin/holidays` (tl): marca un día con nombre. `POST /admin/holidays/delete` (tl): quita un día. `POST /admin/holidays/review` (tl): marca el mes como revisado. `GET /admin/countries` y `POST /admin/countries` (tl): lista y alta de países.
  - El calendario de ausencias del equipo pinta los festivos del país de cada persona.
  - Métricas (fase 5): `business_days` recibe el país, `business_days(from_date date, to_date date, p_country char(2))`, y descuenta fines de semana y las filas de `holidays` de ese país. `absence_days` y la capacidad usan el país de cada usuario. Los valores esperados de las pruebas de 5.10 se mantienen si los datos de prueba no cargan festivos; agregar un caso con un festivo.
  - Los saldos de ausencias por día (fase 2) también descuentan fines de semana y festivos del país del usuario.
- **Interacción de la interfaz (2026-12-19).** La migración `0005_ui_interaction.sql` entra antes de la fase 4, así que la fase 4 usa `0006` (`milestones`) y la fase 5 `0007` (`metrics`). Cambios: se elimina `holiday_reviews` y la revisión mensual de festivos; `absence_types` gana `measure` (`days`, `hours`, `both`) y `color`, y la FK compuesta tipo-unidad se sustituye por el trigger `absences_unit_matches_type`; `absences` gana `start_time`, `end_time` y `color`; `holidays` y `deliverables` ganan `color`; `absence_usage` cuenta una ausencia por horas como horas/8 de día en cupos por días. El calendario único (`/`) reemplaza a `/absences/calendar` y `/holidays`, que redirigen con 303.
- **Sin integración con Jira (2026-12-19).** El TL registra a mano cada entregable con su clave de historia y sus fechas. Se elimina la sincronización (sección 5.7 queda sin efecto): módulo `src/jira`, dependencia `reqwest`, tablas `jira_config` y `jira_sync_runs`, columnas `jira_status`, `jira_due_date`, `jira_parent_key` y `jira_synced_at` de `deliverables`, `jira_version_id` de `releases`, el origen `jira` de `date_change_requests` y `date_changes`, rutas `/jira*`, variables `JIRA_*` y el disparo al entrar el TL. `deliverables.jira_key` se conserva como clave de historia escrita a mano, y todos los campos del entregable son editables. Migración `0006_remove_jira.sql`; también retira `users.jira_account_id`. La fase 4 usa `0008` (`milestones`, sin `jira_epic_key`) y la fase 5 `0009` (`metrics`), porque `0007` es la de medio día (ver abajo).
- **Earlys de medio día o día completo (2026-12-19).** Un early ya no se mide por horas. `absences.half_day boolean not null default false`, solo válido con `unit = 'day'` y `start_date = end_date`; una ausencia por días cuenta `business_days * 0.5` si es medio día. El tipo Early pasa a `unit = 'day'`, `measure = 'days'` y su cupo mensual de horas a días (horas/8). Los demás tipos conservan su medida (`days`, `hours` o `both`). Migración `0007_half_day.sql`: los earlys por horas pasan a medio día si duran hasta 4 h y a día completo si duran más; si en un mismo día había varios, queda uno con la suma de horas (tope 8) y los demás se cancelan, y se cancela el early que caiga dentro de otra ausencia por días de la misma persona. Los ejemplos de 5.10 con un early de 2 h se calculan con un early de medio día (0,5 d).
- **Visibilidad del desarrollador (2026-12-19).** En el calendario un `dev` ve solo las fechas internas de sus entregables, sus propias ausencias (aprobadas y pendientes) y los festivos de su país; el filtro Vencimientos no aparece. En entregables ve solo los suyos, sin fecha comprometida ni historial de la comprometida; en releases, solo sus entregables y solo sus conteos. Pedir por URL un entregable o una ausencia ajena responde 404. `tl` y `manager` no cambian. El `dev` conserva su derecho a proponer un cambio de fecha comprometida, sin ver el valor actual.
- **Dashboard solo por mes (2026-12-19).** El dashboard de métricas (fase 5) se filtra por un mes con flechas anterior y siguiente; trimestre y año quedan para el futuro. Las cifras comparan contra el mes anterior y las series muestran los últimos 6 meses. Maqueta aprobada: `.impeccable/mocks/dashboard.html`. El jefe ve también la sección por persona.
- **Roadmap y dashboard, fases 4 y 5 (2026-12-19).** Migración `0008_milestones.sql` (sin `jira_epic_key`, con `milestones.previous_dev_end_date` y la semilla de 14 hitos) y `0009_metrics.sql` (`absence_days`, que reutiliza `absence_usage`, y `team_business_days`).
  - El roadmap (`/roadmap`, `/roadmap/milestones/*`) es de `tl` (edita) y `manager` (lee); para `dev` toda ruta responde 404. Los hitos no llevan color: el estado se comunica con icono y texto.
  - Al cambiar el fin de desarrollo de un hito se guarda el valor anterior en `previous_dev_end_date` (una columna, sin historial) y se muestra tachado; la semilla trae 14 dic y 25 dic de F2026-250 y F2026-298.
  - Estado de un hito: Externo (`progress = external`), Completado (`done`), Se pasa (ver la regla del 2026-12-19 abajo), En riesgo (avance de entregables menor que la fracción de tiempo transcurrida entre inicio y fin de desarrollo) y A tiempo. Sustituye a En riesgo/Atrasado de 5.8, para coincidir con la maqueta.
  - Los cambios de fecha del dashboard cuentan solo la fecha comprometida; atribuibles: `estimation` y `bug`.
  - El dashboard (`/dashboard?month=YYYY-MM`) muestra series de 6 meses terminando en el mes elegido, salvo la capacidad, que sigue la maqueta (3 meses antes y 2 después). La disponibilidad del mes en curso se corta en hoy. Capacidad = días laborables por país de cada dev menos ausencias; "ausencias y festivos" = días de semana por dev menos disponibles.
  - El `dev` ve en `/dashboard` solo su resumen (fecha interna, desvío contra la interna, rendimiento contra su promedio, ausencias y cupos); `/dashboard/people/{id}` es solo `tl` y `manager`. Los tooltips leen `data-tip*` desde `static/app.js`.
- **Early 1 por mes, saldos por mes y "Se pasa" (2026-12-19).** Un early es de medio día o día completo, de un solo día, y cada persona puede tener a lo sumo uno por mes calendario entre los pendientes y aprobados; cancelados y rechazados no cuentan. Lo garantiza el trigger `absences_one_early_per_month` (migración `0010_early_per_month.sql`, solo escrituras nuevas) y lo valida la aplicación al crear y editar, con el mensaje "Ya hay un early en ese mes". El early ya no tiene cupo configurable (cuenta 1 por mes, fijo) ni el permiso tiene saldo: la migración borra sus filas de `absence_quotas` y la pantalla de cupos solo ofrece vacaciones y los tipos creados por el TL.
  - `/absences/balances?year=AAAA&month=M` (tl y manager, por defecto el mes en curso) tiene tres secciones: Early del mes (una fila por persona: fecha, duración y estado Aprobado, Pendiente o Disponible), Vacaciones del año (cupo, usado, pendiente y saldo) y Permisos sin saldo (aprobados del mes, aprobados del año y pendientes del mes). Los tipos personalizados aparecen en "Otros tipos" con su propio periodo de cupo. Maqueta aprobada: `.impeccable/mocks/saldos.html`.
  - Estado "Se pasa" de un hito, que corrige la regla anterior: la fecha comprometida del entregable es el límite y el fin de QA del hito (el fin de desarrollo si no hay QA) es el plan. Se pasa si el plan termina después de la fecha comprometida más cercana entre los entregables abiertos, si algún entregable se entregó después de su fecha comprometida, o si la comprometida de un entregable abierto ya venció. La tarjeta muestra "QA termina 20 ene 2027 · límite 27 ene 2027". Ejemplo A tiempo: fin de desarrollo 11 ene, fin de QA 20 ene, interna 21 ene, comprometida 27 ene.
- **Avance del entregable y regla de "En riesgo" (2026-12-19).** `deliverables.progress smallint not null default 0 check (progress between 0 and 100)`, migración `0011_deliverable_progress.sql`; el trigger `deliverables_delivered_is_complete` fuerza 100 cuando el estado es `delivered` (también en la inserción) y la migración rellena los ya entregados con 100. Cambiar el avance no es un cambio de fecha: no pasa por `date_changes`. El `tl` lo edita en el diálogo de edición ("Avance %", entero 0 a 100) y, con `POST /deliverables/{id}/progress` (diálogo pequeño desde la lista y el detalle), en cualquier entregable abierto; el `dev` solo en los suyos (ajeno: 404) y el `manager` no puede (403). Un entregable entregado o cancelado responde 409. El avance de un hito es el promedio de `progress` de sus entregables no cancelados y se muestra como "45 % · 1 de 3 entregados"; la tabla de entregables enlazados gana la columna Avance. "En riesgo" (hito abierto, después de las reglas de "Se pasa", que no cambian): (a) el avance promedio es menor que la fracción de tiempo transcurrida entre el inicio y el fin de desarrollo, o (b) algún entregable abierto tiene la fecha interna anterior a hoy. La nota dice cuál: "el avance (45 %) va por debajo del tiempo transcurrido (60 %)" o "la fecha interna de un entregable ya pasó".

## 1. Problema

El TL necesita un portal desplegado y gratuito que registre ausencias, entregables, roadmap, releases y PAP, sincronice las tareas de Jira en solo lectura y mida el cumplimiento por equipo y por persona. Hay tres perfiles y ninguna infraestructura de la empresa.

## 2. Decisión

Es un solo binario Axum con Askama y HTMX sobre Postgres. La lógica vive en un módulo por dominio, sin capas de repositorio. Las reglas críticas se garantizan en la base y no solo en el código:

- **Regla de fechas en la base.** Un trigger `BEFORE UPDATE` en `deliverables` solo deja cambiar `committed_date` o `internal_date` si en la misma transacción existe una fila de `date_changes` con `tx_id = pg_current_xact_id()`, el mismo `old_date` y el mismo `new_date`. `date_changes` tiene triggers que rechazan `UPDATE`, `DELETE` y `TRUNCATE`.
- **Cambios de fecha que vienen de Jira o de un dev.** No pueden ser filas de `date_changes` "con motivo pendiente", porque eso rompería la regla de solo inserción. Se guardan en `date_change_requests`. El TL las aprueba con motivo, y en ese momento se inserta en `date_changes` y se actualiza el entregable en la misma transacción.
- **Sesiones invalidadas al instante.** Las sesiones guardan `uid` y `auth_version`. En cada request se lee el usuario. Si está inactivo o su `auth_version` cambió, la sesión se borra. Un trigger sube `auth_version` cuando cambia `role`, `active` o `password_hash`. Así deshabilitar, cambiar el perfil o restablecer la contraseña cierra las sesiones en la siguiente petición. Las sesiones no se pueden borrar por usuario porque el store guarda `data` como `bytea` MessagePack.
- **Último `tl`.** Lo protege un trigger de sentencia: nunca puede quedar cero `tl` activos.
- **Perfiles como extractor.** El perfil permitido va en la firma de cada handler: `Auth<TlOnly>`, `Auth<TlOrManager>`, etc. No hace falta componer routers con capas y queda explícito.
- **CSRF.** Cookie `SameSite=Lax` más un middleware que rechaza métodos no seguros si `Sec-Fetch-Site` no es `same-origin`. Si el navegador no manda ese header, exige que `Origin` sea igual a `PUBLIC_URL`. No hay tokens por formulario y HTMX funciona sin cambios.
- **Consultas SQL.** Se escriben en tiempo de ejecución con `sqlx::query_as` y `#[derive(FromRow)]`, sin `query!`. Así el build de Docker no necesita base ni caché `.sqlx`, y las pruebas de integración cubren las consultas.
- **Zona horaria.** La sesión de Postgres usa `APP_TIMEZONE`, fijada en `after_connect`. Así `current_date` y `changed_at::date` usan la zona del equipo y Rust no necesita base de datos de zonas horarias.
- **Fecha de corte en métricas.** Las métricas reciben `today` como parámetro, que en producción sale de `select current_date`. Así las pruebas son deterministas.

## 3. Alternativas descartadas

- **Hacer cumplir la regla de fechas solo en Rust.** Cualquier `UPDATE` suelto la rompería. El trigger con `tx_id` cuesta 30 líneas de SQL y la garantiza.
- **Tokens CSRF sincronizados.** Obligan a meter el token en cada formulario y en cada request HTMX. Para una app de un solo origen basta con `Sec-Fetch-Site`/`Origin` más `SameSite=Lax`.
- **Macros `query!` de sqlx.** Exigen `DATABASE_URL` o `cargo sqlx prepare` con `.sqlx` versionado en cada build de Docker. Es fricción sin beneficio para una POC con pruebas de integración.

## 4. Impacto

- Repo personal nuevo en `/home/jebo/Documents/Personal/portal-equipo/`. No toca repos, contratos ni topics de la empresa. Por instrucción no consulté `repo-catalog`.
- Consumidor externo de solo lectura de la API REST de Jira Cloud: `POST /rest/api/3/search/jql`, `GET /rest/api/3/issue/{key}/changelog` y `GET /rest/api/3/myself`. No escribe en Jira.
- Servicios externos: Postgres gratuito (Neon propuesto) y hosting con Docker (Render propuesto). La elección la cierra el `buscador` en la fase 0.

---

## 5. Diseño detallado

### 5.1 Estructura del crate

El paquete es `portal-equipo` con lib y bin. `main.rs` es delgado y todo lo demás está en la lib, para que las pruebas de integración armen el `Router`.

```
portal-equipo/
  Cargo.toml  Cargo.lock  Dockerfile  .dockerignore  .env.example  .gitignore
  migrations/            0001..0006 (ver 5.3)
  static/                htmx-2.0.11.min.js, app.css   (embebidos con include_str!)
  templates/             Askama (ver abajo)
  src/
    main.rs              arranque: tracing, Config, pool, migraciones, store de sesiones, bootstrap tl, marcar corridas Jira interrumpidas, scheduler, serve con apagado ordenado
    lib.rs               pub mod de todo; pub async fn build_app(state: AppState) -> Router
    config.rs            Config::from_env(): variables (5.11), validación, fallo temprano
    state.rs             AppState { pool, config: Arc<Config>, jira: Option<JiraClient>, session_store: PostgresStore, sync_lock: Arc<tokio::sync::Mutex<()>> } (Clone)
    error.rs             AppError {Unauthenticated, Forbidden, NotFound, Validation(String), Conflict(String), Internal(String)} + IntoResponse + From<sqlx::Error> (mapea nombre de constraint a mensaje) + From<askama::Error>
    forms.rs             parse_date(&str) -> Result<Date>, opt_date, opt_text, trim; formato [year]-[month]-[day]
    routes.rs            build_router(): TODAS las rutas en un solo lugar (es la tabla 5.4)
    security.rs          middleware same_origin_only (CSRF) + capas de headers (CSP, X-Frame-Options, Referrer-Policy)
    assets.rs            GET /static/{file} con include_str!, Content-Type y Cache-Control
    health.rs            GET /health
    auth.rs              Role, CurrentUser, trait Allowed + marcadores, extractor Auth<A>, login/logout/cambio de contraseña, hash_password/verify_password/temp_password, bootstrap_tl
    users.rs             admin de usuarios (handlers + SQL + plantillas)
    absences.rs          tipos, cupos, solicitudes, aprobación, calendario, saldos
    deliverables.rs      CRUD de entregables, apply_date_change, date_change_requests
    releases.rs          releases y PAP
    roadmap.rs           hitos, línea de tiempo plan contra real
    metrics.rs           consultas de métricas (5.8) y handlers del tablero
    charts.rs            geometría de gráficas SVG (funciones puras con pruebas unitarias)
    home.rs              inicio por perfil y disparo de sync al entrar el TL
    jira/mod.rs          handlers /jira, spawn_scheduler, run_sync (orquestación)
    jira/client.rs       JiraClient (reqwest): search_page, changelog, myself; reintentos 429/5xx
    jira/mapping.rs      structs serde de Jira, map_issue() pura, StatusConfig
  tests/
    common/mod.rs        test_app(pool), seed_users, login(), get(), post_form() (agrega Origin y Sec-Fetch-Site), body_text()
    phase0_health.rs  auth.rs  users_admin.rs  absences.rs  date_changes.rs  jira_sync.rs  roadmap.rs  metrics.rs
    fixtures/jira/       search_page1.json, search_page2.json, changelog_DEV-3.json
    fixtures/metrics.sql
```

Plantillas, todas con extensión `.html` para que Askama escape el contenido:

```
templates/base.html (layout, nav según rol, <meta name="htmx-config" content='{"includeIndicatorStyles":false}'>)
templates/error.html  login.html  account_password.html
templates/home/{tl,manager,dev}.html
templates/absences/{mine,calendar,inbox,_inbox_row,balances}.html
templates/deliverables/{list,_table,detail,form,_date_form,_request_form}.html
templates/date_requests/{inbox,_row}.html
templates/releases/{list,detail}.html
templates/roadmap/{index,milestone,milestone_form}.html
templates/metrics/{team,person}.html
templates/charts/{columns,rows,diverging,gantt}.html
templates/admin/{users,user_form,temp_password,absence_types,quotas}.html
templates/jira/{index,_status}.html
```

Reglas para el ingeniero:
- Cada handler devuelve un struct `#[derive(Template, WebTemplate)]` o un `Redirect`.
- Si la request trae `HX-Request`, los handlers de listas y bandejas devuelven solo el parcial `_*.html`.
- Todo dato de tipo `numeric` se lee con `::float8` en el `SELECT`.
- Las fechas de formularios llegan como `String` y se parsean con `forms::parse_date`. No se usa serde de `time`.
- Código sin comentarios, como prefiere el usuario.

### 5.2 Dependencias (`Cargo.toml`)

Versiones vigentes el 19-dic-2026 según `cargo search`. La combinación compila (verificado con `cargo check`).

```toml
[package]
name = "portal-equipo"
version = "0.1.0"
edition = "2024"

[dependencies]
argon2 = "0.6"
askama = "0.16"
askama_web = { version = "0.16", features = ["axum-0.8"] }
axum = "0.8"
rand = "0.10"
reqwest = { version = "0.13", default-features = false, features = ["json", "rustls"] }
serde = { version = "1", features = ["derive"] }
sqlx = { version = "0.9", default-features = false, features = ["runtime-tokio", "tls-rustls-aws-lc-rs", "postgres", "macros", "migrate", "time"] }
time = { version = "0.3", features = ["macros", "formatting", "parsing"] }
tokio = { version = "1", features = ["macros", "rt-multi-thread", "signal"] }
tower-http = { version = "0.7", features = ["trace", "set-header"] }
tower-sessions = { version = "0.15", default-features = false, features = ["axum-core"] }
tower-sessions-sqlx-store = { version = "0.16", features = ["postgres"] }
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["env-filter"] }

[dev-dependencies]
serde_json = "1"
tower = { version = "0.5", features = ["util"] }

[profile.dev.package.argon2]
opt-level = 3

[profile.release]
strip = true
```

Versiones resueltas: axum 0.8.9, tokio 1.54.2, sqlx 0.9.1, tower-sessions 0.15.0, tower-sessions-sqlx-store 0.16.0, askama 0.16.1, askama_web 0.16.0, argon2 0.6.0, reqwest 0.13.5, tower-http 0.7.1, time 0.3.55, rand 0.10.5, tower 0.5.3.

Notas que importan:
- `askama_axum` está deprecado. La integración es `askama_web` con la feature `axum-0.8`.
- Usar `tls-rustls-aws-lc-rs` en sqlx y no `tls-rustls`. Este último activa `ring`, que junto al `aws-lc-rs` que trae reqwest deja dos proveedores de cripto en rustls, con riesgo de pánico por falta de `CryptoProvider` en tiempo de ejecución.
- `reqwest` 0.13 tiene `.query()` detrás de una feature. Por eso la búsqueda de Jira usa `POST` con cuerpo JSON y no se agrega la feature.
- argon2 0.6: `use argon2::password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash}`. Se usa `Argon2::default().hash_password(p.as_bytes())?.to_string()`, y para verificar, `PasswordHash::new(&stored)` seguido de `verify_password`. Importar `password_hash::PasswordHash` está deprecado.
- rand 0.10: la contraseña temporal se genera con `use rand::RngExt; let mut r = rand::rng(); (0..14).map(|_| r.sample(rand::distr::Alphanumeric) as char).collect()`.
- No se usa `thiserror`, `anyhow`, `chrono` ni `uuid`. Los ids son `bigint identity`.
- htmx 2.0.11 es la última versión según npm. Se descarga una vez a `static/` con la versión en el nombre del archivo.

### 5.3 Migraciones SQL

Hay seis archivos en `migrations/`. Se embeben con `sqlx::migrate!("./migrations")` y corren al arrancar. Así las reparto por fase:

| Archivo | Fase |
|---|---|
| `0001_init.sql` | 0 |
| `0002_users.sql` | 1 |
| `0003_absences.sql` | 2 |
| `0004_deliverables.sql` | 3 |
| `0005_milestones.sql` | 4 (incluye la semilla del roadmap) |
| `0006_metrics.sql` | 5 |

Las tablas de sesiones las crea `PostgresStore::migrate()` en el esquema `tower_sessions`, fuera de sqlx.

**0001_init.sql** (fase 0)
```sql
create extension if not exists btree_gist;
```

**0002_users.sql** (fase 1)
```sql
create table users (
    id bigint generated always as identity primary key,
    name text not null check (length(btrim(name)) between 1 and 120),
    email text not null check (email = lower(btrim(email)) and email like '%_@_%'),
    password_hash text not null,
    role text not null check (role in ('tl', 'manager', 'dev')),
    specialty text check (length(specialty) <= 40),
    active boolean not null default true,
    must_change_password boolean not null default true,
    auth_version integer not null default 1,
    failed_logins integer not null default 0,
    locked_until timestamptz,
    created_at timestamptz not null default now(),
    updated_at timestamptz not null default now()
);

create unique index users_email_key on users (email);

create function users_before_update() returns trigger language plpgsql as $$
begin
    if (new.role, new.active, new.password_hash) is distinct from (old.role, old.active, old.password_hash) then
        new.auth_version := old.auth_version + 1;
    end if;
    new.updated_at := now();
    return new;
end
$$;

create trigger users_before_update before update on users
    for each row execute function users_before_update();

create function users_keep_one_tl() returns trigger language plpgsql as $$
begin
    if not exists (select 1 from users where role = 'tl' and active) then
        raise exception 'at least one active tl is required' using constraint = 'users_last_tl';
    end if;
    return null;
end
$$;

create trigger users_keep_one_tl after update of role, active or delete on users
    for each statement execute function users_keep_one_tl();
```

**0003_absences.sql** (fase 2)

Respecto del plan hay tres cambios:
- `quota_period` en `absence_types` define si el cupo es mensual o anual.
- `period_start` es el primer día del periodo.
- Se agrega el estado `cancelled`, para que un dev pueda cancelar su solicitud pendiente sin borrarla.

La FK compuesta `(absence_type_id, unit)` obliga a que la unidad de la ausencia coincida con la de su tipo. Además impide cambiar la unidad de un tipo que ya tiene ausencias.
```sql
create table absence_types (
    id bigint generated always as identity primary key,
    code text not null unique check (code ~ '^[a-z_]+$'),
    name text not null check (length(btrim(name)) between 1 and 60),
    unit text not null check (unit in ('day', 'hour')),
    quota_period text not null check (quota_period in ('month', 'year')),
    active boolean not null default true,
    unique (id, unit)
);

insert into absence_types (code, name, unit, quota_period) values
    ('vacation', 'Vacaciones', 'day', 'year'),
    ('permission', 'Permiso', 'day', 'year'),
    ('early', 'Early', 'hour', 'month');

create table absence_quotas (
    user_id bigint not null references users (id),
    absence_type_id bigint not null references absence_types (id),
    period_start date not null check (extract(day from period_start) = 1),
    amount numeric(6, 2) not null check (amount >= 0),
    primary key (user_id, absence_type_id, period_start)
);

create table absences (
    id bigint generated always as identity primary key,
    user_id bigint not null references users (id),
    absence_type_id bigint not null,
    unit text not null,
    start_date date not null,
    end_date date not null,
    hours numeric(4, 2),
    status text not null default 'pending' check (status in ('pending', 'approved', 'rejected', 'cancelled')),
    note text check (length(note) <= 500),
    decided_by bigint references users (id),
    decided_at timestamptz,
    created_at timestamptz not null default now(),
    foreign key (absence_type_id, unit) references absence_types (id, unit),
    check (end_date >= start_date),
    check ((unit = 'day' and hours is null) or (unit = 'hour' and start_date = end_date and hours > 0 and hours <= 8)),
    check ((status in ('approved', 'rejected')) = (decided_by is not null and decided_at is not null)),
    constraint absences_no_overlap exclude using gist (
        user_id with =,
        daterange(start_date, end_date, '[]') with &&
    ) where (status in ('pending', 'approved') and unit = 'day')
);

create index absences_user_idx on absences (user_id, start_date);
create index absences_approved_dates_idx on absences (start_date, end_date) where status = 'approved';
```
Para un cupo anual, `period_start` es el 1 de enero. La aplicación valida eso al guardar.

**0004_deliverables.sql** (fase 3)

Respecto del plan:
- `delivered_at` pasa a llamarse `delivered_on` y es de tipo `date`, porque las métricas trabajan por día.
- Se agregan `jira_due_date` y `jira_parent_key`, y `users.jira_account_id` para mapear al responsable de Jira.
- Se agregan las tablas `date_change_requests` y `jira_config`. Esta última guarda la consulta JQL y el mapeo de estados, que edita el TL.
```sql
alter table users add column jira_account_id text;
create unique index users_jira_account_id_key on users (jira_account_id) where jira_account_id is not null;

create table releases (
    id bigint generated always as identity primary key,
    name text not null check (length(btrim(name)) between 1 and 120),
    jira_version_id text unique,
    target_date date,
    released_at date,
    created_at timestamptz not null default now()
);

create table deliverables (
    id bigint generated always as identity primary key,
    title text not null check (length(btrim(title)) between 1 and 300),
    jira_key text unique check (jira_key ~ '^[A-Z][A-Z0-9]+-[0-9]+$'),
    jira_status text,
    jira_due_date date,
    jira_parent_key text,
    jira_synced_at timestamptz,
    pap_key text check (pap_key ~ '^[A-Z][A-Z0-9]+-[0-9]+$'),
    release_id bigint references releases (id),
    owner_id bigint references users (id),
    estimate_days numeric(5, 1) check (estimate_days > 0),
    committed_date date,
    internal_date date,
    delivered_on date,
    status text not null default 'todo' check (status in ('todo', 'in_progress', 'in_review', 'delivered', 'cancelled')),
    created_at timestamptz not null default now(),
    updated_at timestamptz not null default now(),
    check (internal_date is null or committed_date is null or internal_date <= committed_date),
    check ((status = 'delivered') = (delivered_on is not null))
);

create index deliverables_owner_idx on deliverables (owner_id, status);
create index deliverables_release_idx on deliverables (release_id);

create table date_changes (
    id bigint generated always as identity primary key,
    deliverable_id bigint not null references deliverables (id),
    field text not null check (field in ('committed', 'internal')),
    old_date date,
    new_date date not null,
    reason_category text not null check (reason_category in ('initial', 'scope', 'external_dependency', 'estimation', 'absence', 'bug')),
    reason_note text check (length(reason_note) <= 1000),
    source text not null check (source in ('portal', 'jira')),
    changed_by bigint references users (id),
    changed_at timestamptz not null default now(),
    tx_id xid8 not null default pg_current_xact_id(),
    check (old_date is distinct from new_date),
    check ((reason_category = 'initial') = (old_date is null)),
    check (reason_category = 'initial' or length(btrim(reason_note)) > 0),
    check (changed_by is not null or (source = 'jira' and reason_category = 'initial'))
);

create index date_changes_deliverable_idx on date_changes (deliverable_id, field, id);
create index date_changes_changed_at_idx on date_changes (changed_at);

create function date_changes_append_only() returns trigger language plpgsql as $$
begin
    raise exception 'date_changes is append-only' using constraint = 'date_changes_append_only';
end
$$;

create trigger date_changes_no_update_delete before update or delete on date_changes
    for each row execute function date_changes_append_only();

create trigger date_changes_no_truncate before truncate on date_changes
    for each statement execute function date_changes_append_only();

create function deliverables_before_update() returns trigger language plpgsql as $$
begin
    if new.committed_date is distinct from old.committed_date and not exists (
        select 1 from date_changes
        where deliverable_id = new.id and field = 'committed' and tx_id = pg_current_xact_id()
          and old_date is not distinct from old.committed_date and new_date = new.committed_date
    ) then
        raise exception 'committed_date changes only through date_changes' using constraint = 'deliverables_date_guard';
    end if;
    if new.internal_date is distinct from old.internal_date and not exists (
        select 1 from date_changes
        where deliverable_id = new.id and field = 'internal' and tx_id = pg_current_xact_id()
          and old_date is not distinct from old.internal_date and new_date = new.internal_date
    ) then
        raise exception 'internal_date changes only through date_changes' using constraint = 'deliverables_date_guard';
    end if;
    new.updated_at := now();
    return new;
end
$$;

create trigger deliverables_before_update before update on deliverables
    for each row execute function deliverables_before_update();

create table date_change_requests (
    id bigint generated always as identity primary key,
    deliverable_id bigint not null references deliverables (id),
    field text not null check (field in ('committed', 'internal')),
    old_date date,
    new_date date not null,
    source text not null check (source in ('dev', 'jira')),
    reason_category text check (reason_category in ('scope', 'external_dependency', 'estimation', 'absence', 'bug')),
    reason_note text check (length(reason_note) <= 1000),
    requested_by bigint references users (id),
    status text not null default 'pending' check (status in ('pending', 'approved', 'dismissed')),
    resolved_by bigint references users (id),
    resolved_at timestamptz,
    date_change_id bigint references date_changes (id),
    created_at timestamptz not null default now(),
    check ((source = 'dev') = (requested_by is not null and reason_category is not null and length(btrim(reason_note)) > 0)),
    check (source = 'dev' or field = 'committed'),
    check ((status = 'approved') = (date_change_id is not null)),
    check ((status = 'pending') = (resolved_at is null))
);

create unique index date_change_requests_one_pending on date_change_requests (deliverable_id, field, source) where status = 'pending';

create table jira_config (
    id boolean primary key default true check (id),
    jql text not null default '',
    enabled boolean not null default false,
    review_statuses text[] not null default '{}',
    delivered_statuses text[] not null default '{}',
    cancelled_statuses text[] not null default '{}',
    updated_by bigint references users (id),
    updated_at timestamptz not null default now()
);

insert into jira_config default values;

create table jira_sync_runs (
    id bigint generated always as identity primary key,
    trigger text not null check (trigger in ('schedule', 'manual', 'login')),
    started_at timestamptz not null default now(),
    finished_at timestamptz,
    issues_read integer not null default 0,
    issues_changed integer not null default 0,
    error text
);

create index jira_sync_runs_started_idx on jira_sync_runs (started_at desc);
```
Cómo queda garantizada la regla de fechas:
- Insertar un entregable con fechas está permitido: son sus fechas iniciales.
- Cualquier `UPDATE` que cambie una fecha falla si no hubo antes, en la misma transacción, un `INSERT` coherente en `date_changes`.
- `date_changes` no admite `UPDATE`, `DELETE` ni `TRUNCATE`.
- Los entregables no se borran: se pasan a `cancelled`. La FK de `date_changes` es `restrict` por defecto.

Las tres situaciones de un cambio de fecha:
- **De vacía a una fecha.** Usa `reason_category = 'initial'` y no pide motivo. No cuenta como replanificación.
- **De una fecha a otra.** Exige una categoría distinta de `initial` y una nota.
- **De una fecha a vacía.** No está permitido (`new_date not null`).

**0005_milestones.sql** (fase 4)

Respecto del plan se agregan cuatro columnas:
- `product`, para agrupar como en la imagen.
- `jira_epic_key`, para enlazar automáticamente con Jira.
- `progress`, para el avance de la imagen.
- `approximate`, porque las fechas del roadmap son aproximadas.
```sql
create table milestones (
    id bigint generated always as identity primary key,
    product text not null,
    title text not null check (length(btrim(title)) between 1 and 200),
    epic_code text,
    jira_epic_key text unique,
    start_date date,
    dev_end_date date,
    qa_end_date date,
    progress text not null default 'not_started' check (progress in ('not_started', 'in_progress', 'done', 'external')),
    description text,
    approximate boolean not null default true,
    check (dev_end_date is null or start_date is null or dev_end_date >= start_date),
    check (qa_end_date is null or dev_end_date is null or qa_end_date >= dev_end_date)
);

alter table deliverables add column milestone_id bigint references milestones (id);
create index deliverables_milestone_idx on deliverables (milestone_id);

insert into milestones (product, title, epic_code, start_date, dev_end_date, qa_end_date, progress, description) values
    ('Producto Claro', '[PEPSICHAT] Activación Tiempo de aire en Pepsi Chat', 'F2026-250', '2026-10-14', '2027-01-16', '2027-01-20', 'in_progress', 'Fin de desarrollo movido de ~2026-12-14 a ~2027-01-16 entre las imágenes de 2026 y 2027'),
    ('Producto Claro', '[PEPSICHAT] Venta paquetes y recargas', 'F2026-298', '2026-12-01', '2027-01-16', '2027-01-20', 'in_progress', 'Fin de desarrollo movido de ~2026-12-25 a ~2027-01-16 entre las imágenes de 2026 y 2027'),
    ('Producto Claro', '[SAP] Creación de nuevo producto en SAP', 'F2026-299', '2026-11-01', '2027-01-31', null, 'in_progress', 'Sin tramo de QA. Refinamiento hasta ~2027-01-11'),
    ('Producto Claro', '[ENTREGA] Cobro y conciliación', 'F2026-289', '2027-02-01', '2027-03-01', '2027-03-11', 'not_started', null),
    ('Producto Claro', 'Desarrollo de servicios CLARO', null, '2027-01-01', '2027-03-01', null, 'external', 'Lo desarrolla Claro. Dependencia externa'),
    ('Producto Claro', 'Integración a servicios CLARO', null, '2027-03-01', null, '2027-03-31', 'not_started', 'Barra solo de QA. Depende de los servicios de Claro'),
    ('Producto Claro', 'Correcciones y soporte inmediato a Piloto Huehuetenango', null, '2027-03-01', null, '2027-04-29', 'not_started', 'Barra solo de QA'),
    ('Producto de Pago', '[Delivery] Implementar pagos mixtos Perú', null, '2027-03-11', '2027-04-10', '2027-04-18', 'not_started', null),
    ('Producto de Pago', '[Delivery] Pago con envase', null, '2027-03-22', '2027-04-21', '2027-04-30', 'not_started', 'Barra amarilla en la imagen: significado por confirmar'),
    ('YAYO: Flujo de on-boarding digital', '[YAYO] Tracking de Landing GT y SV', null, '2026-09-01', '2026-09-23', '2026-09-30', 'done', null),
    ('Servicio', '[Delivery] PERÚ Pago con YAPE BCP', null, '2026-09-01', '2026-10-18', '2026-10-31', 'done', 'Código F2026-?18: un dígito por confirmar'),
    ('Expansión', 'YAPE Perú', null, '2026-11-01', '2026-12-30', null, 'done', 'Sin etapas: fin de barra como fin de desarrollo'),
    ('Expansión', 'Pago con tarjeta en Pepsi chat GT', null, '2026-11-22', '2026-12-30', null, 'done', 'Sin etapas: fin de barra como fin de desarrollo'),
    ('Expansión', 'Despliegue yayo SLV', null, '2026-09-12', '2026-12-30', null, 'done', 'Sin etapas: fin de barra como fin de desarrollo');
```

**0006_metrics.sql** (fase 5)
```sql
create function business_days(from_date date, to_date date) returns integer
language sql immutable as $$
    select count(*)::integer
    from generate_series(from_date, to_date, interval '1 day') as d
    where extract(isodow from d) < 6
$$;

create function absence_days(p_user_id bigint, from_date date, to_date date) returns numeric
language sql stable as $$
    select coalesce(sum(
        case when a.unit = 'day'
            then business_days(greatest(a.start_date, from_date), least(a.end_date, to_date))
            else a.hours / 8.0
        end), 0)
    from absences a
    where a.user_id = p_user_id
      and a.status = 'approved'
      and a.start_date <= to_date
      and a.end_date >= from_date
$$;
```
Una jornada son 8 horas y los festivos no se descuentan (pregunta abierta 1). Si se agregan festivos, `business_days` es el único lugar a cambiar.

### 5.4 Rutas

En la tabla, "dueño" significa que el entregable o la ausencia es del usuario de la sesión. Todas las rutas usan `{id}` al estilo de axum 0.8. Formularios con `GET` y `POST`, sin `PUT` ni `DELETE`.

| Fase | Método | Path | Perfil | Qué hace |
|---|---|---|---|---|
| 0 | GET | `/health` | público | `select now()` y número de migraciones aplicadas. Responde 200 con JSON o 503 |
| 0 | GET | `/static/{file}` | público | htmx y css embebidos; 404 para otros nombres |
| 1 | GET | `/login` | público | formulario; si ya hay sesión, redirige a `/` |
| 1 | POST | `/login` | público | autentica (5.5) |
| 1 | POST | `/logout` | cualquier sesión | `session.flush()` y 303 a `/login` |
| 1 | GET | `/` | tl, manager, dev | inicio por perfil; si es tl y la sync está vencida, la dispara (5.7) |
| 1 | GET, POST | `/account/password` | tl, manager, dev (también con contraseña temporal) | cambio de contraseña: actual, nueva de 10 o más caracteres, confirmación |
| 1 | GET | `/admin/users` | tl | lista con perfil, especialidad y estado |
| 1 | GET | `/admin/users/new` | tl | formulario |
| 1 | POST | `/admin/users` | tl | crea con contraseña temporal y la muestra una sola vez (`admin/temp_password.html`) |
| 1 | GET | `/admin/users/{id}` | tl | edición |
| 1 | POST | `/admin/users/{id}` | tl | nombre, correo, especialidad y, desde la fase 3, `jira_account_id` |
| 1 | POST | `/admin/users/{id}/role` | tl | cambia el perfil; el trigger impide quedarse sin tl |
| 1 | POST | `/admin/users/{id}/active` | tl | habilita o deshabilita; sube `auth_version` y cierra las sesiones |
| 1 | POST | `/admin/users/{id}/reset-password` | tl | genera temporal, `must_change_password = true` y la muestra una vez |
| 2 | GET | `/absences` | tl, dev | mis ausencias, saldos y formulario de solicitud |
| 2 | POST | `/absences` | tl, dev | solicitar; un solape responde 422 |
| 2 | POST | `/absences/{id}/cancel` | tl, dev (dueño) | solo si está `pending` |
| 2 | GET | `/absences/calendar?month=YYYY-MM` | tl, manager, dev | calendario mensual del equipo; notas según 5.6 |
| 2 | GET | `/absences/balances?year=YYYY` | tl, manager | saldos del equipo contra cupo |
| 2 | GET | `/absences/inbox` | tl | pendientes con el saldo de cada persona |
| 2 | POST | `/absences/{id}/approve` | tl | solo si está `pending`; responde con `_inbox_row` |
| 2 | POST | `/absences/{id}/reject` | tl | ídem |
| 2 | GET | `/admin/absence-types` | tl | lista y formulario |
| 2 | POST | `/admin/absence-types` | tl | crear |
| 2 | POST | `/admin/absence-types/{id}` | tl | nombre y estado activo; la unidad solo cambia si no hay ausencias (la FK lo impide) |
| 2 | GET | `/admin/quotas?period=YYYY-MM-DD` | tl | matriz persona por tipo |
| 2 | POST | `/admin/quotas` | tl | upsert de `(user, type, period_start, amount)` |
| 3 | GET | `/deliverables?owner=&release=&milestone=&status=` | tl, manager, dev | lista; con `HX-Request` devuelve solo `_table` |
| 3 | GET | `/deliverables/new` | tl | formulario (entregable manual sin Jira) |
| 3 | POST | `/deliverables` | tl | crear con fechas iniciales |
| 3 | GET | `/deliverables/{id}` | tl, manager, dev | detalle, historial de `date_changes` y solicitudes |
| 3 | GET | `/deliverables/{id}/edit` | tl | formulario |
| 3 | POST | `/deliverables/{id}` | tl | campos que no son fecha; si tiene `jira_key`, solo `pap_key`, `estimate_days` y `milestone_id` |
| 3 | POST | `/deliverables/{id}/status` | tl, dev (dueño) | solo sin `jira_key`; el dev no puede poner `cancelled`; `delivered` fija `delivered_on` |
| 3 | POST | `/deliverables/{id}/dates` | tl | cambio directo con categoría y nota obligatorias, vía `apply_date_change` |
| 3 | POST | `/deliverables/{id}/date-requests` | dev (dueño) | propone fecha con categoría y nota |
| 3 | GET | `/date-requests` | tl | bandeja de solicitudes pendientes (dev y Jira) |
| 3 | POST | `/date-requests/{id}/approve` | tl | categoría y nota (precargadas si vienen de un dev) y fecha interna nueva opcional; todo en una transacción |
| 3 | POST | `/date-requests/{id}/dismiss` | tl | descarta sin tocar fechas |
| 3 | GET | `/releases` | tl, manager, dev | lista |
| 3 | GET | `/releases/{id}` | tl, manager, dev | entregables con su PAP |
| 3 | POST | `/releases` | tl | crear manual |
| 3 | POST | `/releases/{id}` | tl | editar (si viene de Jira, solo lectura) |
| 3 | GET | `/jira` | tl | configuración y últimas 20 corridas |
| 3 | POST | `/jira/config` | tl | JQL, habilitado y listas de estados separadas por coma |
| 3 | POST | `/jira/test` | tl | `GET /myself`; muestra el nombre de la cuenta o el error |
| 3 | POST | `/jira/sync` | tl | lanza la sync con trigger `manual` y devuelve `_status` con polling |
| 3 | GET | `/jira/status` | tl | fragmento: en curso o resultado de la última corrida |
| 4 | GET | `/roadmap` | tl, manager, dev | Gantt plan contra real, agrupado por `product` |
| 4 | GET | `/roadmap/milestones/new` | tl | formulario |
| 4 | POST | `/roadmap/milestones` | tl | crear |
| 4 | GET | `/roadmap/milestones/{id}` | tl, manager, dev | detalle con entregables enlazados |
| 4 | GET | `/roadmap/milestones/{id}/edit` | tl | formulario |
| 4 | POST | `/roadmap/milestones/{id}` | tl | editar, incluido `jira_epic_key` |
| 5 | GET | `/metrics?from=&to=` | tl, manager, dev | tablero de equipo; por persona solo para tl y manager (5.6) |
| 5 | GET | `/metrics/me` | dev | redirige a `/metrics/people/{self}` |
| 5 | GET | `/metrics/people/{id}?from=&to=` | tl, manager; dev solo si es su propio id | vista por persona |

Un manager que pide una ruta que no le corresponde recibe 403. La navegación de `base.html` solo muestra los enlaces del perfil.

### 5.5 Autenticación y autorización

**Extractor** (`src/auth.rs`):
```rust
pub enum Role { Tl, Manager, Dev }
pub struct CurrentUser { pub id: i64, pub name: String, pub role: Role }
pub trait Allowed { const ROLES: &'static [Role]; const ALLOW_PENDING_PASSWORD: bool = false; }
pub struct AnyRole; pub struct PasswordChange; pub struct TlOnly; pub struct TlOrManager; pub struct TlOrDev; pub struct DevOnly;
pub struct Auth<A: Allowed>(pub CurrentUser, PhantomData<A>);
impl<A: Allowed + Send + Sync, S: Send + Sync> FromRequestParts<S> for Auth<A> where AppState: FromRef<S>
```
`from_request_parts` hace esto, en orden:
1. Obtiene la `Session` y lee `uid: i64` y `av: i32`. Si falta alguno, devuelve `AppError::Unauthenticated`.
2. Ejecuta `select id, name, role, active, must_change_password, auth_version from users where id = $1`. Si no existe, si `!active` o si `auth_version != av`, hace `session.flush()` y devuelve `Unauthenticated`.
3. Si `must_change_password` y `!A::ALLOW_PENDING_PASSWORD`, redirige a `/account/password`.
4. Si el rol no está en `A::ROLES`, devuelve `Forbidden`, que muestra la página 403.

`Unauthenticated` responde 303 a `/login`. Si la request trae `HX-Request`, responde 200 con el header `HX-Redirect: /login`. La propiedad de un recurso (por ejemplo, el dev dueño de un entregable) se valida dentro del handler y devuelve `Forbidden`.

**Login** (`POST /login`):
1. Normaliza el correo con `lower(trim)` y busca al usuario.
2. Si no existe, verifica contra un hash señuelo (`OnceLock`, generado al arrancar) para igualar el tiempo de respuesta, y devuelve el error genérico "Correo o contraseña incorrectos".
3. Si `locked_until > now()` o `!active`, devuelve el mismo error genérico.
4. Verifica argon2 con `tokio::task::spawn_blocking`.
5. Si falla, ejecuta `failed_logins = failed_logins + 1` y, al llegar a 5, fija `locked_until = now() + 15 min` y pone el contador en 0.
6. Si acierta, pone `failed_logins = 0`, llama a `session.cycle_id()` para evitar fijación de sesión, inserta `uid` y `av` y redirige con 303 a `/account/password` si `must_change_password`, o a `/` si no.

**Cambio de contraseña.** Verifica la actual, actualiza `password_hash` y pone `must_change_password = false`, con `returning auth_version`. El trigger subió la versión, así que se escribe la nueva `av` en la sesión actual. El resto de sesiones de ese usuario quedan cerradas.

**Sesiones**:
```rust
SessionManagerLayer::new(store)
    .with_name("portal_sid")
    .with_secure(cfg.cookie_secure)
    .with_http_only(true)
    .with_same_site(SameSite::Lax)
    .with_expiry(Expiry::OnInactivity(time::Duration::hours(12)))
```
`store.migrate()` corre al arrancar. `store.delete_expired()` corre en cada ciclo del scheduler.

**Deshabilitar, cambiar perfil o restablecer contraseña.** Es un `UPDATE` simple. El trigger sube `auth_version` y la siguiente petición de cualquier sesión de ese usuario cae en el paso 2 del extractor. Esto es el cierre inmediato que pide el plan.

**Último `tl`.** Lo garantiza el trigger `users_keep_one_tl`. `From<sqlx::Error>` traduce `constraint() == Some("users_last_tl")` a `Validation("Debe quedar al menos un tl activo")`, que se muestra como 422.

Mapeo de otras constraints a mensajes:
- `users_email_key`: "Ya existe un usuario con ese correo".
- `absences_no_overlap`: "Se cruza con otra ausencia pendiente o aprobada".
- `date_change_requests_one_pending`: "Ya hay una propuesta pendiente".
- `deliverables_date_guard` y `date_changes_append_only`: `Internal`, porque indican un bug.

**Bootstrap del primer `tl`.** Si están definidas `BOOTSTRAP_TL_EMAIL`, `BOOTSTRAP_TL_NAME` y `BOOTSTRAP_TL_PASSWORD` (12 o más caracteres) y no existe ningún `tl` activo, se ejecuta lo siguiente al arrancar:
```sql
insert into users (name, email, password_hash, role, must_change_password)
values ($1, $2, $3, 'tl', true)
on conflict (email) do update set role = 'tl', active = true, password_hash = excluded.password_hash, must_change_password = true
```
Si ya hay un `tl` activo, no hace nada. Esto también sirve de recuperación si el TL queda bloqueado. Después del primer ingreso se recomienda quitar las variables del hosting.

**CSRF** (`security::same_origin_only`, middleware global):
- Pasan sin control `GET`, `HEAD` y `OPTIONS`.
- Si existe `Sec-Fetch-Site`, solo se acepta `same-origin`.
- Si no existe, `Origin` debe ser igual al origen de `PUBLIC_URL` (esquema, host y puerto).
- Sin ninguno de los dos headers, responde 403.

Esto, junto con `SameSite=Lax`, cubre los formularios normales y los de HTMX, porque HTMX hace fetch desde el mismo origen.

**Headers de seguridad.** Van con `SetResponseHeaderLayer::if_not_present`:
- `Content-Security-Policy: default-src 'self'; img-src 'self' data:; style-src 'self'; script-src 'self'; frame-ancestors 'none'`
- `X-Frame-Options: DENY`
- `Referrer-Policy: same-origin`

Con esa CSP hay que desactivar los estilos inline de htmx (`includeIndicatorStyles: false` en el meta de `base.html`). Las gráficas SVG usan clases, no `style=`.

### 5.6 Reglas de visibilidad y dónde se aplican

| Regla | Dónde se aplica |
|---|---|
| El manager no ve notas de ausencias | En SQL, no en la plantilla. Toda consulta que lista ausencias para otros usa `case when $viewer_role = 'tl' or a.user_id = $viewer_id then a.note end as note`. Esto aplica a `absences::calendar_rows`, `absences::inbox_rows` (solo tl) y `home::week_absences`. La plantilla solo pinta `note` si es `Some` |
| El dev ve el calendario del equipo sin notas de otros | La misma expresión anterior |
| El dev solo ve sus métricas y el agregado del equipo | `metrics::team_page`: el struct de plantilla tiene `per_person: Option<Vec<PersonRow>>` y `deviation_chart: Option<..>`, que solo se llenan si el rol es tl o manager. `metrics::person_page`: si el rol es dev y `id != user.id`, devuelve `Forbidden` |
| Un dev solo modifica sus entregables | `deliverables::update_status` y `deliverables::create_request` comparan `owner_id == Some(user.id)` |
| El manager es de solo lectura | Ningún handler de `POST` acepta `TlOrManager`; todos los `POST` usan `TlOnly`, `TlOrDev` o `DevOnly` |

### 5.7 Integración Jira de solo lectura

**Variables de entorno.** `JIRA_BASE_URL`, `JIRA_EMAIL` y `JIRA_API_TOKEN` van todas juntas o ninguna. Sin ellas, `state.jira = None` y `/jira` muestra "no configurado".
- Con un token clásico, `JIRA_BASE_URL=https://<sitio>.atlassian.net`.
- Con un token con alcances (scoped), que es lo recomendable para solo lectura, la base suele ser `https://api.atlassian.com/ex/jira/<cloudId>` con alcances `read:jira-work` y `read:jira-user`. Hay que verificarlo al crear el token.

El cliente solo concatena rutas sobre `JIRA_BASE_URL`, así que sirve para ambos casos. `JIRA_SYNC_INTERVAL_MINUTES` vale 30 por defecto.

**Cliente** (`jira/client.rs`):
- `reqwest::Client` con timeout de 20 s y `basic_auth(email, Some(token))`.
- `search_page(jql, next_page_token) -> SearchPage` usa `POST {base}/rest/api/3/search/jql` con cuerpo `{"jql": jql, "fields": ["summary","status","assignee","duedate","fixVersions","parent","resolutiondate"], "maxResults": 100, "nextPageToken": token|null}`. La respuesta es `{ issues: [...], nextPageToken?: string, isLast?: bool }`. Es el endpoint actual. El antiguo `/rest/api/3/search` fue retirado; hay que confirmarlo en la documentación al empezar la fase 3.
- `changelog(key, start_at)` usa `GET {base}/rest/api/3/issue/{key}/changelog?startAt={n}&maxResults=100`. La respuesta es `{ values: [{created, items: [{field, toString}]}], isLast }`. `key` ya pasó por la regex, así que no hace falta codificarla.
- `myself()` usa `GET {base}/rest/api/3/myself` y lee `displayName`.

Manejo de errores HTTP:

| Respuesta | Acción |
|---|---|
| 401 o 403 | `JiraError::Auth("credencial inválida o sin permisos")`, sin reintento |
| 429 | Espera `Retry-After` (máximo 60 s) y reintenta una vez |
| 5xx o error de red | Espera 5 s y reintenta una vez |
| Otro no-2xx | `JiraError::Http(status, cuerpo truncado a 500 caracteres)` |

**Paginación.** Se repite mientras haya `nextPageToken` y `isLast != Some(true)`. El tope es de 20 páginas (2.000 issues); si se supera, la corrida termina con error "la consulta JQL trae demasiadas tareas".

**Mapeo** (`jira/mapping.rs`, función pura `map_issue(&Issue, &StatusConfig) -> IssueRecord`):

| Jira | deliverables |
|---|---|
| `key` | `jira_key` |
| `fields.summary` | `title` |
| `fields.status.name` | `jira_status` |
| `status.name` y `status.statusCategory.key` | `status`, por este orden: `cancelled_statuses` da `cancelled`; `delivered_statuses` o categoría `done` da `delivered`; `review_statuses` da `in_review`; categoría `indeterminate` da `in_progress`; cualquier otro caso, `todo` |
| `fields.duedate` (`YYYY-MM-DD`) | `jira_due_date`; `committed_date` según la regla de abajo |
| `fields.assignee.accountId` | `owner_id = (select id from users where jira_account_id = $1)`; null si no hay mapeo |
| `fields.parent.key` | `jira_parent_key`; desde la fase 4, `milestone_id = coalesce(milestone_id actual, milestone con ese jira_epic_key)` |
| `fields.fixVersions[0]` | upsert de `releases` por `jira_version_id` (`name`, `target_date = releaseDate`, `released_at = releaseDate si released`); `release_id = coalesce(nuevo, actual)` |
| primera transición del changelog a un estado de `delivered_statuses` o al estado actual; si no aparece, `resolutiondate` | `delivered_on`, convertido en SQL con `$1::timestamptz::date` (la sesión ya está en `APP_TIMEZONE`) |

Se recomienda que la JQL excluya subtareas (`AND issuetype not in subTaskIssueTypes()`), para que `parent` sea siempre una épica.

**`run_sync(state, trigger)`** (`jira/mod.rs`):
1. Si `state.sync_lock.try_lock()` falla, devuelve `AlreadyRunning`.
2. Lee `jira_config`. Si `!enabled`, si `jql` está vacía o si `state.jira` es `None`, devuelve `Disabled` sin registrar corrida.
3. `insert into jira_sync_runs (trigger) values ($1) returning id`.
4. Por cada issue de cada página:
   1. Mapea la issue.
   2. Lee la fila previa: `select id, jira_due_date, committed_date, delivered_on from deliverables where jira_key = $1`.
   3. Si el estado mapeado es `delivered` y la fila previa no tiene `delivered_on`, pide el changelog (fuera de la transacción).
   4. Abre una transacción. Hace el upsert del release y luego el upsert del entregable con `on conflict (jira_key) do update set ... where (title, jira_status, jira_due_date, jira_parent_key, owner_id, release_id, status, delivered_on) is distinct from (excluded...)`, con `returning id`. Solo devuelve fila si hubo cambio, y eso suma a `issues_changed`. `jira_synced_at = now()` solo se escribe cuando hay cambio. El upsert nunca toca `committed_date` ni `internal_date`; en un `INSERT` nuevo, `committed_date = duedate`.
   5. Si la issue es nueva o `jira_due_date` cambió respecto de la fila previa, aplica la regla de fecha de vencimiento:
      - `duedate` vacía: no hace nada. El detalle muestra "Jira sin fecha".
      - `committed_date` vacía: `apply_date_change(Committed, due, Initial, source jira, changed_by None)`.
      - `committed_date != due`: `insert into date_change_requests (deliverable_id, field, old_date, new_date, source) values ($1, 'committed', $2, $3, 'jira') on conflict (deliverable_id, field, source) where status = 'pending' do update set old_date = excluded.old_date, new_date = excluded.new_date`.
      - `committed_date = due`: `delete from date_change_requests where deliverable_id = $1 and source = 'jira' and status = 'pending'`. Esa fila es una propuesta, no auditoría.
   6. Cierra la transacción con commit.
5. Termina con `update jira_sync_runs set finished_at = now(), issues_read, issues_changed, error = $err where id = $id`.

Si hay error a mitad de la corrida, las issues ya procesadas quedan confirmadas y el error queda en `error`, truncado a 1.000 caracteres. Como solo se reacciona cuando el dato de Jira cambia, una solicitud descartada por el TL no reaparece en cada sync.

**`apply_date_change`** (`deliverables.rs`), usado por la sync, por `POST /dates` y por `/date-requests/{id}/approve`:
```rust
pub async fn apply_date_change(conn: &mut PgConnection, deliverable_id: i64, field: DateField, new_date: Date,
    reason: Reason, source: ChangeSource, changed_by: Option<i64>) -> Result<i64, AppError>
```
1. `select committed_date, internal_date from deliverables where id = $1 for update`.
2. Si la fecha no cambia, devuelve `Validation`. Si la anterior es `None`, exige `Reason::Initial`; si no, exige `Reason::Categorized{category, note}` con la nota no vacía.
3. `insert into date_changes ... returning id`.
4. `update deliverables set committed_date = $2 where id = $1`, o `internal_date`. Son dos SQL estáticos elegidos con `match`, sin `format!`.

Todo ocurre dentro de la transacción del llamador.

**Disparadores de la sync:**
- **Scheduler.** `spawn_scheduler(state)` usa `tokio::time::interval(intervalo)` con `MissedTickBehavior::Skip`. El primer tick es inmediato, así que cada vez que el servicio despierta, sincroniza. En cada tick corre `store.delete_expired()` y después `run_sync(Schedule)`, y registra los errores con `tracing::warn`.
- **Al entrar el TL.** En `GET /`, si el rol es tl y `select coalesce(max(started_at) < now() - make_interval(mins => $1), true) from jira_sync_runs` es verdadero, lanza `tokio::spawn(run_sync(state.clone(), Login))`. La página muestra `_status` con `hx-get="/jira/status" hx-trigger="load delay:3s" hx-swap="outerHTML"` mientras `sync_lock` esté tomado.
- **Botón manual.** `POST /jira/sync` con trigger `Manual`, que reutiliza el mismo fragmento.
- **Corridas interrumpidas.** Al arrancar se ejecuta `update jira_sync_runs set finished_at = now(), error = 'interrupted' where finished_at is null`, porque el hosting gratuito puede matar el proceso a mitad de una corrida.

### 5.8 Consultas de métricas

Parámetros: `$1 = from`, `$2 = to`, `$3 = today`. Los porcentajes se calculan en Rust; si el denominador es 0 se muestran como "sin datos". Todas las consultas que siguen corrieron contra Postgres 17.

**Base común**, la CTE `base` de `metrics.rs`. Incluye los entregables vencidos en el periodo: los entregados en el periodo y los no entregados cuyo `committed_date` ya pasó.
```sql
with base as (
    select d.id, d.owner_id, d.delivered_on, d.committed_date, d.internal_date, d.estimate_days,
        coalesce((select coalesce(dc.old_date, dc.new_date) from date_changes dc
                  where dc.deliverable_id = d.id and dc.field = 'committed'
                  order by dc.id limit 1), d.committed_date) as original_committed
    from deliverables d
    where d.status <> 'cancelled'
      and d.committed_date is not null
      and coalesce(d.delivered_on, d.committed_date) between $1 and $2
      and (d.delivered_on is not null or d.committed_date < $3)
)
```

**Equipo: cumplimiento, desvío y holgura.** Cumplimiento comprometido = `on_time_committed / due`. Cumplimiento interno = `on_time_internal / with_internal`. Holgura: 0 o menos significa entregado antes de la fecha interna; entre 0 y 1, se consumió holgura; más de 1, se pasó de la fecha comprometida.
```sql
select count(*) as due,
    count(*) filter (where delivered_on is not null) as delivered,
    count(*) filter (where delivered_on <= committed_date) as on_time_committed,
    count(*) filter (where internal_date is not null) as with_internal,
    count(*) filter (where delivered_on <= internal_date) as on_time_internal,
    (avg(delivered_on - original_committed) filter (where delivered_on is not null))::float8 as avg_deviation_days,
    (avg((delivered_on - internal_date)::float8 / (committed_date - internal_date))
        filter (where delivered_on is not null and committed_date > internal_date))::float8 as avg_slack_consumption
from base
```

**Equipo: serie mensual de cumplimiento** (últimos 6 meses, para la gráfica). Usa la misma `base` con `$1 = primer día de hace 5 meses`.
```sql
select date_trunc('month', coalesce(delivered_on, committed_date))::date as month,
    count(*) as due,
    count(*) filter (where delivered_on <= committed_date) as on_time_committed,
    count(*) filter (where internal_date is not null) as with_internal,
    count(*) filter (where delivered_on <= internal_date) as on_time_internal
from base group by 1 order by 1
```

**Equipo: replanificaciones por categoría.**
```sql
select dc.reason_category, count(*)::bigint as total
from date_changes dc
where dc.reason_category <> 'initial' and dc.changed_at::date between $1 and $2
group by 1 order by 2 desc
```

**Equipo: desvío por entregable** (solo tl y manager, los 20 mayores en valor absoluto).
```sql
select d.id, d.title, (b.delivered_on - b.original_committed) as deviation_days
from base b join deliverables d on d.id = b.id
where b.delivered_on is not null
order by abs(b.delivered_on - b.original_committed) desc limit 20
```

**Equipo: disponibilidad por mes contra hitos.**
```sql
with bounds as (
    select m::date as month_start, (m + interval '1 month - 1 day')::date as month_end
    from generate_series(date_trunc('month', $1::date), date_trunc('month', $2::date), interval '1 month') as m
)
select b.month_start,
    business_days(b.month_start, b.month_end) * (select count(*) from users where role = 'dev' and active) as capacity_days,
    (select coalesce(sum(absence_days(u.id, b.month_start, b.month_end)), 0) from users u where u.role = 'dev' and u.active)::float8 as absence_days,
    (select count(*) from milestones ms where ms.dev_end_date between b.month_start and b.month_end and ms.progress <> 'external') as milestones_due
from bounds b order by 1
```

**Por persona: cumplimiento interno, desvío y rendimiento.** Se usa la misma `base`. En la vista del dev se agrega `and u.id = $4`. Cumplimiento interno = `on_time_internal / with_internal`. Rendimiento = `delivered_estimate_days / available_days`, o "sin datos" si `available_days <= 0`.
```sql
select u.id, u.name, u.specialty,
    count(b.id) filter (where b.internal_date is not null) as with_internal,
    count(b.id) filter (where b.delivered_on <= b.internal_date) as on_time_internal,
    (avg(b.delivered_on - b.original_committed) filter (where b.delivered_on is not null))::float8 as avg_deviation_days,
    coalesce(sum(b.estimate_days) filter (where b.delivered_on is not null), 0)::float8 as delivered_estimate_days,
    (business_days($1, least($2, $3)) - absence_days(u.id, $1, least($2, $3)))::float8 as available_days
from users u
left join base b on b.owner_id = u.id
where u.role = 'dev' and u.active
group by u.id order by u.name
```

**Por persona: replanificaciones atribuibles y no atribuibles.** `absence` cuenta como no atribuible.
```sql
select d.owner_id,
    count(*) filter (where dc.reason_category in ('estimation', 'bug')) as attributable,
    count(*) filter (where dc.reason_category in ('scope', 'external_dependency', 'absence')) as not_attributable
from date_changes dc join deliverables d on d.id = dc.deliverable_id
where dc.reason_category <> 'initial' and dc.changed_at::date between $1 and $2
group by d.owner_id
```

**Por persona: serie mensual de rendimiento contra su propio historial** (6 meses).
```sql
with bounds as (
    select m::date as month_start, least((m + interval '1 month - 1 day')::date, $2::date) as month_end
    from generate_series(date_trunc('month', $2::date) - interval '5 months', date_trunc('month', $2::date), interval '1 month') as m
)
select b.month_start,
    (select coalesce(sum(d.estimate_days), 0) from deliverables d
     where d.owner_id = $1 and d.delivered_on between b.month_start and b.month_end)::float8 as delivered_estimate_days,
    (business_days(b.month_start, b.month_end) - absence_days($1, b.month_start, b.month_end))::float8 as available_days
from bounds b order by 1
```
Aquí `$2 = today`. La línea de referencia del equipo es la suma de lo entregado entre la suma de lo disponible de todos los devs, con la misma consulta agregada sobre `users where role = 'dev' and active`. La línea propia es el promedio de su serie.

**Por persona: ausencias, usado contra cupo en el periodo vigente de cada tipo.**
```sql
select t.id, t.name, t.unit, q.amount::float8 as quota,
    coalesce(sum(case when t.unit = 'day'
        then business_days(greatest(a.start_date, p.period_start), least(a.end_date, p.period_end))
        else a.hours end) filter (where a.status = 'approved'), 0)::float8 as used,
    coalesce(sum(case when t.unit = 'day'
        then business_days(greatest(a.start_date, p.period_start), least(a.end_date, p.period_end))
        else a.hours end) filter (where a.status = 'pending'), 0)::float8 as pending
from absence_types t
cross join lateral (
    select ps::date as period_start,
        (ps + case t.quota_period when 'month' then interval '1 month' else interval '1 year' end - interval '1 day')::date as period_end
    from (select date_trunc(t.quota_period, $2::date) as ps) x
) p
left join absence_quotas q on q.user_id = $1 and q.absence_type_id = t.id and q.period_start = p.period_start
left join absences a on a.user_id = $1 and a.absence_type_id = t.id and a.start_date <= p.period_end and a.end_date >= p.period_start
where t.active
group by t.id, t.name, t.unit, q.amount
order by t.id
```
Saldo = `quota - used`.

**Roadmap: plan contra real.**
```sql
select m.id, m.product, m.title, m.epic_code, m.start_date, m.dev_end_date, m.qa_end_date, m.progress,
    count(d.id) filter (where d.status <> 'cancelled') as total,
    count(d.id) filter (where d.status = 'delivered') as delivered,
    max(d.committed_date) filter (where d.status not in ('delivered', 'cancelled')) as latest_open_committed,
    case when count(d.id) filter (where d.status not in ('delivered', 'cancelled')) = 0
         then max(d.delivered_on) end as actual_dev_end
from milestones m left join deliverables d on d.milestone_id = m.id
group by m.id order by m.product, m.start_date nulls last, m.id
```
Estado mostrado para cada hito:
- **"En riesgo"** si `latest_open_committed > dev_end_date`.
- **"Atrasado"** si `actual_dev_end > dev_end_date`.
- **"A tiempo"** en el resto de casos.

**Inicio: entregables en riesgo.** No entregados, sin cancelar, con fecha interna dentro de 5 días hábiles o ya vencida. En la vista del dev se agrega `and owner_id = $2`.
```sql
select id, title, owner_id, internal_date, committed_date
from deliverables
where status not in ('delivered', 'cancelled') and internal_date is not null
  and business_days($1, internal_date) <= 5
order by internal_date
```
Si `internal_date < today`, `business_days` devuelve 0, así que los vencidos también entran.

### 5.9 Gráficas SVG en servidor

`src/charts.rs` contiene funciones puras que devuelven geometría ya calculada, redondeada a un decimal. Las plantillas `templates/charts/*.html` solo pintan `<svg viewBox="0 0 {{ c.width }} {{ c.height }}" role="img" aria-label="{{ c.title }}">`, con `<rect>`, `<line>` y `<text>` sobre clases CSS. Cada barra lleva `<title>` como tooltip. No hay JavaScript.

```rust
pub struct Point { pub label: String, pub value: f64, pub class: &'static str }
pub struct Bar { pub x: f64, pub y: f64, pub w: f64, pub h: f64, pub class: &'static str, pub title: String }
pub struct AxisLabel { pub x: f64, pub y: f64, pub text: String }
pub struct Chart { pub title: String, pub width: f64, pub height: f64, pub bars: Vec<Bar>, pub labels: Vec<AxisLabel>, pub baseline_y: f64, pub reference_lines: Vec<(f64, &'static str)> }
pub fn columns(title: &str, points: &[Point], max: Option<f64>, references: &[(f64, &'static str)]) -> Chart
pub fn rows(title: &str, points: &[Point]) -> Chart
pub fn diverging(title: &str, points: &[Point]) -> Chart
pub struct GanttRow { pub label: String, pub group: String, pub start: Option<Date>, pub dev_end: Option<Date>, pub qa_end: Option<Date>, pub actual: Option<Date>, pub projected: Option<Date>, pub status_class: &'static str }
pub struct Gantt { pub width: f64, pub height: f64, pub months: Vec<AxisLabel>, pub today_x: Option<f64>, pub rows: Vec<GanttLine> }
pub fn gantt(rows: &[GanttRow], from: Date, to: Date, today: Date) -> Gantt
```
El lienzo es fijo, de 640 × 240 (en el Gantt el alto es 28 por fila más el eje), con márgenes constantes. El responsive sale de `width: 100%` en CSS sobre el `viewBox`.

| Pantalla | Gráfica | Función | Visible para |
|---|---|---|---|
| Métricas del equipo | Cumplimiento mensual, interno y comprometido | `columns` (dos clases por mes) | todos |
| Métricas del equipo | Replanificaciones por categoría (atribuibles en otro color) | `rows` | todos |
| Métricas del equipo | Disponibilidad mensual: capacidad contra ausencias, con número de hitos como etiqueta | `columns` | todos |
| Métricas del equipo | Desvío por entregable | `diverging` | tl, manager |
| Persona | Rendimiento mensual, con líneas de su promedio y del promedio del equipo | `columns` + `references` | tl, manager, el propio dev |
| Persona | Ausencias usadas contra cupo | `rows` | tl, manager, el propio dev |
| Roadmap | Gantt: barra de desarrollo (inicio a fin de desarrollo), barra de QA más clara, rombo en la fecha real o proyectada y línea de hoy | `gantt` | todos |

El calendario de ausencias es una tabla HTML (personas por días), no SVG.

### 5.10 Estrategia de pruebas

**Postgres local para pruebas:**
```
docker run -d --name portal-test-pg -e POSTGRES_PASSWORD=postgres -p 55432:5432 postgres:17-alpine
export DATABASE_URL=postgres://postgres:postgres@localhost:55432/postgres
cargo test
```
`#[sqlx::test(migrations = "./migrations")]` crea una base nueva por prueba y aplica las migraciones. La versión mayor de Postgres debe coincidir con la del servicio elegido; Neon la define al crear el proyecto. La imagen alpine incluye `btree_gist`.

**Arnés** (`tests/common/mod.rs`):
- `test_config()` fija `PUBLIC_URL=http://localhost`, `cookie_secure=false`, `APP_TIMEZONE=America/Guatemala` (provisional) y Jira en `None` o apuntando al mock.
- `test_app(pool)` llama a `build_app`.
- `seed_users(pool)` crea un tl, un manager y dos devs con contraseña conocida y `must_change_password = false`.
- `login(app, email, pwd) -> cookie`.
- `post_form(app, path, form, cookie)` agrega siempre `Origin: http://localhost` y `Sec-Fetch-Site: same-origin`.
- Las peticiones se hacen con `tower::ServiceExt::oneshot`.

**Por fase:**
- **Fase 0.** `/health` responde 200 y el JSON trae `migrations >= 1`.
- **Fase 1** (`auth.rs`, `users_admin.rs`):
  1. **Matriz de autorización.** Una tabla `const ROUTES: &[(Method, &str, &[Role])]` con todas las rutas existentes en la fase. Para cada rol y para anónimo: si el rol está permitido, la respuesta no es 403 ni 303 a `/login`; si no lo está, es 403. Un anónimo recibe 303 a `/login`, o `HX-Redirect` si manda `HX-Request`. La tabla crece en cada fase.
  2. Login correcto e incorrecto; 5 fallos bloquean la cuenta 15 minutos.
  3. `must_change_password` redirige cualquier ruta a `/account/password`; después del cambio, `/` responde 200.
  4. Deshabilitar a un dev hace que su cookie vigente reciba 303 a `/login` en la siguiente petición. Restablecer la contraseña, ídem. Cambiar el perfil cierra la sesión, y al volver a entrar ve lo del nuevo perfil.
  5. Si el tl es el único, deshabilitarse o pasarse a dev responde 422 y no cambia nada. Con dos tl, funciona.
  6. Un `POST` sin `Origin` ni `Sec-Fetch-Site` responde 403; con `Sec-Fetch-Site: cross-site`, 403.
  7. Bootstrap: con la base vacía y las variables definidas, crea el tl; al ejecutarlo de nuevo no hace nada.
- **Fase 2** (`absences.rs`):
  1. El dev solicita 5 días; el tl aprueba; el saldo de vacaciones baja en 5.
  2. El manager hace `GET /absences/calendar` y el HTML no contiene el texto de la nota; el dev ve su nota pero no la de otro dev.
  3. Un solape responde 422; cancelar una pendiente funciona; cancelar una aprobada responde 409.
  4. El manager hace `POST /absences` y recibe 403.
  5. SQL directo, con los valores verificados: `business_days('2027-01-01','2027-01-31') = 21`; con vacaciones aprobadas del 4 al 8 de enero y un early de 2 h el 12, `absence_days(..., enero) = 5.25` y `absence_days(u,'2027-01-06','2027-01-31') = 3.25`. Esta función llega en la fase 5, así que en la fase 2 se prueba el saldo en sí y estas aserciones SQL se agregan en la fase 5.
- **Fase 3** (`date_changes.rs`, `jira_sync.rs`):
  1. SQL directo: `update deliverables set committed_date = ...` sin `date_changes` falla con `deliverables_date_guard`. `update` y `delete` sobre `date_changes` fallan. Un `insert` en `date_changes` seguido de un `update` con otra fecha falla.
  2. `POST /deliverables/{id}/dates` sin motivo responde 422 y la fecha no cambia; con motivo responde 303, el historial muestra la fila y la fecha cambió.
  3. Pasar de vacía a una fecha no pide motivo y queda como `initial`.
  4. El dev propone, el tl aprueba: hay una fila en `date_changes` con la categoría del dev, la solicitud queda `approved` con `date_change_id` y el entregable queda actualizado. Si el dev hace `POST /dates`, recibe 403; si propone sobre el entregable de otro, 403.
  5. **Jira con mock.** Un `axum::Router` levantado en `127.0.0.1:0` dentro de la prueba sirve `tests/fixtures/jira/*.json`, y `JiraClient::new(mock_url, ...)` lo consume. No hace falta `wiremock`. Casos:
     - Dos páginas con `nextPageToken`: `issues_read` es igual al total.
     - Mapeo de los estados `todo`, `in_progress`, `in_review`, `delivered` y `cancelled` según `jira_config`.
     - Un assignee sin mapear deja `owner_id` en null.
     - `fixVersions` crea el release.
     - Repetir la sync da `issues_changed = 0`.
     - Si cambia `duedate`, se crea un `date_change_requests` de origen jira y `committed_date` no cambia; si vuelve a la fecha original, la solicitud se borra.
     - Una issue nueva con `duedate` fija `committed_date`.
     - `delivered_on` se toma del changelog.
     - Un 401 deja `error` registrado y `finished_at` con valor.
     - Un 429 con `Retry-After: 1` se reintenta y termina bien.
     - Pruebas unitarias de `map_issue` sin red.
- **Fase 4** (`roadmap.rs`):
  1. Después de las migraciones hay 14 hitos, y F2026-250 tiene `dev_end_date = 2027-01-16`.
  2. Al enlazar entregables, `actual_dev_end` y `latest_open_committed` dan lo esperado.
  3. Una sync con `parent.key` igual a `jira_epic_key` enlaza `milestone_id`.
  4. Pruebas unitarias de `gantt()`: la x de una fecha, `today_x` y una fila sin fechas.
- **Fase 5** (`metrics.rs` con `fixtures/metrics.sql`). Datos conocidos, con periodo del 1 al 31 de enero de 2027 y `today = 2027-01-25`:

  | Elemento | Datos |
  |---|---|
  | Usuarios | tl, dev A y dev B (activos) |
  | Ausencias de A | vacaciones del 4 al 8 de enero aprobadas; early de 2 h el 12, aprobado |
  | D1 (A) | estimación 5, comprometida 01-15, interna 01-12, entregado 01-12 |
  | D2 (B) | estimación 3, comprometida original 01-13, cambiada a 01-15 por `estimation` (insert más update en una transacción), interna 01-10, entregado 01-20 |
  | D3 (B) | estimación 2, comprometida 01-18, interna 01-14, `in_progress` |

  Valores esperados, calculados a mano y coherentes con la ejecución en Postgres:

  | Métrica | Esperado |
  |---|---|
  | Equipo: `due` | 3 |
  | Equipo: entregados | 2 |
  | Equipo: a tiempo sobre comprometida | 1/3 |
  | Equipo: a tiempo sobre interna | 1/3 |
  | Equipo: desvío promedio | 2,0 días (D1 −3, D2 +7) |
  | Equipo: holgura promedio | 1,0 (D1 0, D2 2) |
  | Equipo: replanificaciones | `estimation` = 1 |
  | A: cumplimiento interno | 1/1 |
  | A: desvío | −3 |
  | A: días hábiles disponibles | 17 − 5,25 = 11,75 |
  | A: rendimiento | 5 / 11,75 = 0,4255 |
  | B: cumplimiento interno | 0/2 |
  | B: desvío | 7 |
  | B: días hábiles disponibles | 17 |
  | B: rendimiento | 3/17 = 0,1765 |
  | B: atribuibles | 1 |
  | B: no atribuibles | 0 |
  | Disponibilidad de enero | capacidad 21 × 2 = 42; ausencias 5,25; hitos con fin de desarrollo en enero (sin contar `external`) = 3 |

  Pruebas de visibilidad:
  - Si el dev A pide `/metrics/people/{B}`, recibe 403.
  - El HTML de `/metrics` para el dev A no contiene el nombre de B.
  - El manager ve a ambos.

  Pruebas unitarias de `columns`, `rows` y `diverging`: alturas proporcionales, negativos bajo el eje y serie vacía.
- **Fase 6.** No agrega lógica. Toda la suite debe seguir pasando, más una lista manual: ancho de 375 px, estados vacíos en cada lista y gráfica, navegación por teclado.

En el cierre de cada fase se corren `cargo build`, `cargo test` y `cargo clippy --all-targets -- -D warnings`.

### 5.11 Dockerfile y arranque

```dockerfile
FROM rust:1.98-trixie AS build
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs && touch src/lib.rs && cargo build --release && rm -rf src
COPY migrations migrations
COPY templates templates
COPY static static
COPY src src
RUN touch src/main.rs src/lib.rs && cargo build --release

FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
RUN useradd --system --uid 10001 app
COPY --from=build /app/target/release/portal-equipo /usr/local/bin/portal-equipo
USER app
ENV PORT=8080
EXPOSE 8080
CMD ["portal-equipo"]
```
- Se usa el builder completo (`rust:1.98-trixie`) y no `slim`, porque `aws-lc-sys` compila C.
- `ca-certificates` es necesario porque reqwest verifica con los certificados del sistema.
- Plantillas, migraciones y estáticos quedan dentro del binario.
- `.dockerignore`: `target`, `.git`, `.env*`, `*.md`, `roadmap/`.

**Variables de entorno** (`.env.example` sin valores):

| Variable | Obligatoria | Uso |
|---|---|---|
| `DATABASE_URL` | sí | Postgres; en Neon, la cadena directa (sin `-pooler`) con `sslmode=require` |
| `PORT` | no (8080) | Render la inyecta |
| `PUBLIC_URL` | sí | origen público para CSRF, por ejemplo `https://portal-equipo.onrender.com` |
| `APP_TIMEZONE` | sí | zona IANA del equipo; se valida al arrancar |
| `COOKIE_SECURE` | no (`true`) | `false` solo en local |
| `BOOTSTRAP_TL_EMAIL`, `BOOTSTRAP_TL_NAME`, `BOOTSTRAP_TL_PASSWORD` | no | primer tl o recuperación |
| `JIRA_BASE_URL`, `JIRA_EMAIL`, `JIRA_API_TOKEN` | no (las tres juntas) | integración Jira |
| `JIRA_SYNC_INTERVAL_MINUTES` | no (30) | intervalo del scheduler |
| `RUST_LOG` | no (`info,portal_equipo=info`) | logs |

**Secuencia de `main`:**
1. `tracing_subscriber` con `EnvFilter`.
2. `Config::from_env()?`.
3. Abre el pool con `PgPoolOptions::new().max_connections(5).acquire_timeout(30s).after_connect(...)`. `after_connect` ejecuta `select set_config('TimeZone', $1, false)` con `APP_TIMEZONE` en cada conexión nueva, y falla si la zona no es válida. El timeout de 30 s cubre el despertar de Neon.
4. `sqlx::migrate!("./migrations").run(&pool)`. Usa un lock consultivo, por eso la conexión debe ser directa.
5. `PostgresStore::new(pool.clone())` y `.migrate()`.
6. `auth::bootstrap_tl`.
7. `jira::mark_interrupted_runs`.
8. `jira::spawn_scheduler(state.clone())`.
9. `axum::serve(TcpListener::bind(("0.0.0.0", port)), build_app(state)).with_graceful_shutdown(ctrl_c o SIGTERM)`.

Si falla cualquier paso anterior a `serve`, el proceso termina con un error legible, que el hosting muestra en los logs.

---

## 6. Plan para el ingeniero, por fase

Repo: `git init` en `/home/jebo/Documents/Personal/portal-equipo/`, con rama `main`. Cada fase va en su rama (`feature/phase-0-skeleton`, `feature/phase-1-auth`, `feature/phase-2-absences`, `feature/phase-3-deliverables-jira`, `feature/phase-4-roadmap`, `feature/phase-5-metrics`, `feature/phase-6-polish`). Commits con Conventional Commits en inglés y sin atribución a Claude, según la preferencia del usuario. El push al remoto, el merge a `main` y el despliegue los autoriza el TL; el hosting despliega desde `main`.

### Fase 0: esqueleto y despliegue
1. El `buscador` cierra la verificación de planes gratuitos (Neon, Render, Koyeb, Cloud Run): límites de build, memoria, minutos y si construyen Dockerfile. El TL crea las cuentas.
2. `cargo init --name portal-equipo`. Copiar el `Cargo.toml` de 5.2; en esta fase basta con axum, tokio, sqlx, serde, tracing y tracing-subscriber. Las demás dependencias entran en la fase que las usa.
3. `src/config.rs` con `DATABASE_URL`, `PORT`, `PUBLIC_URL` y `APP_TIMEZONE`; `src/state.rs` con el pool; `src/error.rs` con lo mínimo; `src/health.rs`; `src/lib.rs::build_app`; `src/main.rs` con la secuencia de 5.11 (pasos 1 a 4 y 9).
4. `migrations/0001_init.sql`.
5. `Dockerfile`, `.dockerignore`, `.env.example` y `.gitignore` (`target`, `.env*`).
6. `tests/phase0_health.rs`.
7. Construir la imagen localmente (`docker build`) y probarla contra el Postgres de pruebas.
8. Crear la base en el proveedor, el servicio web y las variables de entorno, y desplegar.

**Aceptación:** `curl https://<url>/health` devuelve 200 con `db_time` y `migrations: 1`; `cargo test` pasa.

### Fase 1: usuarios, login, sesiones, perfiles y administración
1. Agregar argon2, askama, askama_web, rand, time, tower-http, tower-sessions y tower-sessions-sqlx-store.
2. `migrations/0002_users.sql`.
3. `src/auth.rs`: `Role`, `CurrentUser`, `Allowed` y sus marcadores, `Auth<A>`, hash, verificación y contraseña temporal, `bootstrap_tl`, handlers de login, logout y cambio de contraseña.
4. `src/security.rs`: `same_origin_only` y headers de seguridad. `src/assets.rs` con htmx 2.0.11 y `app.css`.
5. `src/routes.rs` con las rutas de la fase 1 y las capas de sesión, CSRF, traza y headers.
6. `src/users.rs` con las rutas `/admin/users*`. `From<sqlx::Error>` mapea `users_last_tl` y `users_email_key`.
7. Plantillas `base.html`, `login.html`, `account_password.html`, `home/*.html` (contenido mínimo) y `admin/users*.html`.
8. `tests/common/mod.rs`, `tests/auth.rs` y `tests/users_admin.rs` según 5.10.
9. Desplegar con las variables `BOOTSTRAP_*`, entrar, cambiar la contraseña, crear al manager y a los devs y quitar las variables `BOOTSTRAP_*`.

**Aceptación:**
- La matriz de autorización pasa.
- En la URL pública, los tres perfiles entran y cada uno ve solo su navegación.
- Deshabilitar a un dev con sesión abierta lo saca en su siguiente clic.
- El tl único no puede deshabilitarse.

### Fase 2: ausencias
1. `migrations/0003_absences.sql`.
2. `src/absences.rs`: solicitar, cancelar, bandeja, aprobar y rechazar con fila HTMX, calendario con la regla de notas en SQL, saldos y admin de tipos y cupos.
3. Plantillas `absences/*` y `admin/{absence_types,quotas}.html`.
4. Inicio: bloque "ausencias de la semana" y contador de pendientes para el tl.
5. `tests/absences.rs` y rutas nuevas en la matriz.

**Aceptación:** en la URL pública, un dev solicita, el tl aprueba, el saldo baja y el manager ve la ausencia en el calendario sin la nota. Las pruebas pasan.

### Fase 3: entregables, releases, PAP, historial de fechas y Jira
1. Agregar reqwest. `migrations/0004_deliverables.sql`.
2. `src/deliverables.rs`: lista con filtros, alta, edición, estado, `apply_date_change`, `POST /dates`, solicitudes y su bandeja.
3. `src/releases.rs`.
4. `src/jira/{client,mapping,mod}.rs` según 5.7. `users.rs` suma `jira_account_id` al formulario. `main.rs` suma los pasos 7 y 8.
5. Inicio del tl: contador de solicitudes de fecha pendientes, estado de la última sync y disparo al entrar.
6. Plantillas `deliverables/*`, `date_requests/*`, `releases/*` y `jira/*`.
7. `tests/date_changes.rs`, `tests/jira_sync.rs` con sus fixtures, y matriz ampliada.
8. Antes de desplegar con Jira: el TL crea el token y define la JQL y el mapeo de estados (preguntas 2 y 3).

**Aceptación:**
- Cambiar una fecha sin motivo responde 422 y no cambia nada.
- El historial muestra todos los cambios.
- Tras "Sincronizar ahora", las tareas de la JQL aparecen con su estado, versión y responsable, y la corrida queda en `/jira` con sus contadores.
- Un cambio de `duedate` en Jira genera una solicitud pendiente en `/date-requests`.

### Fase 4: roadmap
1. `migrations/0005_milestones.sql`, que incluye la semilla.
2. `src/roadmap.rs`, `charts::gantt` y plantillas `roadmap/*`.
3. Formulario de entregable: selector de hito. Sync: enlace por `jira_epic_key`.
4. `tests/roadmap.rs` y pruebas unitarias del Gantt.
5. El TL carga los `jira_epic_key` de las épicas F2026-250, -298, -299 y -289 y enlaza los entregables.

**Aceptación:** `/roadmap` muestra los 14 hitos agrupados por producto, con la línea de hoy, y los hitos de enero muestran los entregables enlazados con su estado plan contra real.

### Fase 5: métricas
1. `migrations/0006_metrics.sql`.
2. `src/metrics.rs` con las consultas de 5.8, que reciben `today: Date` obtenido con `select current_date`.
3. `src/charts.rs` con `columns`, `rows` y `diverging`, y las plantillas `charts/*` y `metrics/*`.
4. Selector de periodo con `from` y `to`; por defecto, el trimestre en curso.
5. `tests/metrics.rs` con `fixtures/metrics.sql` y los valores esperados de 5.10.

**Aceptación:** las pruebas de métricas pasan con los números calculados a mano, y en la URL pública el tablero y la vista por persona respetan la visibilidad por perfil.

### Fase 6: pulido visual
1. Aplicar los skills `impeccable` y `frontend-design` solo sobre `templates/` y `static/app.css`, sin cambiar handlers ni SQL.
2. Diseño responsive a partir de 375 px, estados vacíos en cada lista y gráfica, foco visible y contraste suficiente.
3. Toda la suite pasa.

**Aceptación:** el TL revisa en la URL pública desde escritorio y móvil y lo aprueba.

---

## 7. Riesgos y preguntas abiertas

1. **Festivos.** `business_days` solo descuenta fines de semana; por ejemplo, cuenta el 1 de enero. ¿Se agrega una tabla `holidays` administrada por el TL? Es un cambio pequeño y solo toca esa función. Propuesta: sí, en la fase 5.
2. **Qué estado de Jira significa "desarrollo entregado".** El compromiso del equipo es el fin de desarrollo, no el fin de QA. Antes de la fase 3 hacen falta los nombres de estado para `delivered_statuses` (por ejemplo, "Ready for QA"), `review_statuses` y `cancelled_statuses`.
3. **`duedate` de Jira contra `committed_date`.** ¿La fecha de vencimiento en Jira es la fecha comprometida con negocio? Si el equipo no la usa, `committed_date` se carga a mano y la detección de cambios desde Jira queda inactiva.
4. **Zona horaria del equipo.** Necesito el valor de `APP_TIMEZONE` (por ejemplo `America/Guatemala` o `America/Bogota`).
5. **Perímetro de la medición por persona.** Propuesta: solo el perfil `dev` aparece en las métricas individuales y en la capacidad. El TL no se mide. Otros supuestos de diseño que el TL debe confirmar: el dev ve el calendario del equipo sin notas, y una jornada para earlies son 8 horas.
6. **Build en el hosting gratuito.** La compilación release de Rust con `aws-lc-sys` puede ser lenta o pasarse de los límites del builder gratuito. Si el `buscador` lo confirma, el plan B es construir la imagen en GitHub Actions, publicarla en GHCR y hacer que el hosting despliegue la imagen.
7. **Política de la empresa.** Sigue abierto lo del plan: un token corporativo y datos de Jira en un servicio personal. La mitigación es token con alcances de solo lectura, JQL acotada y rotación. El TL debe confirmar que la política lo permite antes de cargar el token.
8. **Historial de fechas del roadmap.** Los movimientos de F2026-250 y F2026-298 (de diciembre a ~16-ene) quedan como texto en `milestones.description`, porque `date_changes` es por entregable. Si se quiere historial estructurado por hito, sería otra tabla. Propuesta: no hacerla en la POC.

Archivos de referencia: `/home/jebo/Documents/Personal/portal-equipo/PLAN.md`, `/home/jebo/Documents/Personal/portal-equipo/ROADMAP.md`. Los archivos de verificación (crate de prueba y SQL) están en `/tmp/claude-1000/s/154097091588/scratchpad/vcheck/` y `/tmp/claude-1000/s/154097091588/scratchpad/sql/`. Son temporales y no forman parte del proyecto.
