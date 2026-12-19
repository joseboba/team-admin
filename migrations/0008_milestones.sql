create table milestones (
    id bigint generated always as identity primary key,
    product text not null check (length(btrim(product)) between 1 and 120),
    title text not null check (length(btrim(title)) between 1 and 200),
    epic_code text,
    start_date date,
    dev_end_date date,
    previous_dev_end_date date,
    qa_end_date date,
    progress text not null default 'not_started' check (progress in ('not_started', 'in_progress', 'done', 'external')),
    description text check (length(description) <= 1000),
    approximate boolean not null default true,
    check (dev_end_date is null or start_date is null or dev_end_date >= start_date),
    check (qa_end_date is null or dev_end_date is null or qa_end_date >= dev_end_date)
);

alter table deliverables add column milestone_id bigint references milestones (id);
create index deliverables_milestone_idx on deliverables (milestone_id);

insert into milestones (product, title, epic_code, start_date, dev_end_date, previous_dev_end_date, qa_end_date, progress, description) values
    ('Producto Claro', '[PEPSICHAT] Activación Tiempo de aire en Pepsi Chat', 'F2026-250', '2026-10-14', '2027-01-16', '2026-12-14', '2027-01-20', 'in_progress', 'Fin de desarrollo movido de ~2026-12-14 a ~2027-01-16 entre las imágenes de 2026 y 2027'),
    ('Producto Claro', '[PEPSICHAT] Venta paquetes y recargas', 'F2026-298', '2026-12-01', '2027-01-16', '2026-12-25', '2027-01-20', 'in_progress', 'Fin de desarrollo movido de ~2026-12-25 a ~2027-01-16 entre las imágenes de 2026 y 2027'),
    ('Producto Claro', '[SAP] Creación de nuevo producto en SAP', 'F2026-299', '2026-11-01', '2027-01-31', null, null, 'in_progress', 'Sin tramo de QA. Refinamiento hasta ~2027-01-11'),
    ('Producto Claro', '[ENTREGA] Cobro y conciliación', 'F2026-289', '2027-02-01', '2027-03-01', null, '2027-03-11', 'not_started', null),
    ('Producto Claro', 'Desarrollo de servicios CLARO', null, '2027-01-01', '2027-03-01', null, null, 'external', 'Lo desarrolla Claro. Dependencia externa'),
    ('Producto Claro', 'Integración a servicios CLARO', null, '2027-03-01', null, null, '2027-03-31', 'not_started', 'Barra solo de QA. Depende de los servicios de Claro'),
    ('Producto Claro', 'Correcciones y soporte inmediato a Piloto Huehuetenango', null, '2027-03-01', null, null, '2027-04-29', 'not_started', 'Barra solo de QA'),
    ('Producto de Pago', '[Delivery] Implementar pagos mixtos Perú', null, '2027-03-11', '2027-04-10', null, '2027-04-18', 'not_started', null),
    ('Producto de Pago', '[Delivery] Pago con envase', null, '2027-03-22', '2027-04-21', null, '2027-04-30', 'not_started', 'Barra amarilla en la imagen: significado por confirmar'),
    ('YAYO: Flujo de on-boarding digital', '[YAYO] Tracking de Landing GT y SV', null, '2026-09-01', '2026-09-23', null, '2026-09-30', 'done', null),
    ('Servicio', '[Delivery] PERÚ Pago con YAPE BCP', null, '2026-09-01', '2026-10-18', null, '2026-10-31', 'done', 'Código F2026-?18: un dígito por confirmar'),
    ('Expansión', 'YAPE Perú', null, '2026-11-01', '2026-12-30', null, null, 'done', 'Sin etapas: fin de barra como fin de desarrollo'),
    ('Expansión', 'Pago con tarjeta en Pepsi chat GT', null, '2026-11-22', '2026-12-30', null, null, 'done', 'Sin etapas: fin de barra como fin de desarrollo'),
    ('Expansión', 'Despliegue yayo SLV', null, '2026-09-12', '2026-12-30', null, null, 'done', 'Sin etapas: fin de barra como fin de desarrollo');
