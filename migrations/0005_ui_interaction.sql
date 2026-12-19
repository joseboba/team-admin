drop table holiday_reviews;

alter table absence_types
    add column measure text,
    add column color text not null default 'teal';

update absence_types set measure = case unit when 'hour' then 'hours' else 'days' end;
update absence_types set color = case code
    when 'vacation' then 'teal'
    when 'permission' then 'amber'
    when 'early' then 'green'
    else 'slate'
end;

alter table absence_types
    alter column measure set not null,
    add constraint absence_types_measure_check check (measure in ('days', 'hours', 'both')),
    add constraint absence_types_color_check check (color in ('teal', 'amber', 'coral', 'green', 'violet', 'slate')),
    add constraint absence_types_unit_matches_measure check ((measure = 'hours') = (unit = 'hour'));

alter table absences drop constraint absences_absence_type_id_unit_fkey;
alter table absence_types drop constraint absence_types_id_unit_key;

alter table absences drop constraint absences_check2;

alter table absences
    add constraint absences_decision_check check (
        case status
            when 'pending' then decided_by is null and decided_at is null
            when 'cancelled' then (decided_by is null) = (decided_at is null)
            else decided_by is not null and decided_at is not null
        end
    ),
    add constraint absences_absence_type_id_fkey foreign key (absence_type_id) references absence_types (id),
    add column start_time time,
    add column end_time time,
    add column color text,
    add constraint absences_color_check check (color in ('teal', 'amber', 'coral', 'green', 'violet', 'slate')),
    add constraint absences_times_check check (
        (start_time is null and end_time is null)
        or (unit = 'hour' and start_time is not null and end_time is not null and end_time > start_time)
    );

alter table holidays
    add column color text,
    add constraint holidays_color_check check (color in ('teal', 'amber', 'coral', 'green', 'violet', 'slate'));

alter table deliverables
    add column color text,
    add constraint deliverables_color_check check (color in ('teal', 'amber', 'coral', 'green', 'violet', 'slate'));

create function absences_unit_matches_type() returns trigger language plpgsql as $$
declare
    type_measure text;
begin
    select measure into type_measure from absence_types where id = new.absence_type_id;
    if (new.unit = 'day' and type_measure = 'hours') or (new.unit = 'hour' and type_measure = 'days') then
        raise exception 'absence unit does not match the type measure' using constraint = 'absences_unit_matches_type';
    end if;
    return new;
end
$$;

create trigger absences_unit_matches_type before insert or update of absence_type_id, unit on absences
    for each row execute function absences_unit_matches_type();

create function absence_types_keep_measure() returns trigger language plpgsql as $$
begin
    if new.measure is distinct from old.measure and exists (
        select 1 from absences a
        where a.absence_type_id = new.id
          and ((a.unit = 'day' and new.measure = 'hours') or (a.unit = 'hour' and new.measure = 'days'))
    ) then
        raise exception 'type has absences that need its current measure' using constraint = 'absence_types_keep_measure';
    end if;
    return new;
end
$$;

create trigger absence_types_keep_measure before update of measure on absence_types
    for each row execute function absence_types_keep_measure();

create or replace function absence_usage(p_user_id bigint, p_type_id bigint, p_status text, from_date date, to_date date)
returns numeric
language sql stable as $$
    select coalesce(sum(
        case
            when a.unit = 'day'
                then business_days(greatest(a.start_date, from_date), least(a.end_date, to_date), u.country_code)
            when t.unit = 'day'
                then a.hours / 8
            else a.hours
        end), 0)
    from absences a
    join users u on u.id = a.user_id
    join absence_types t on t.id = a.absence_type_id
    where a.user_id = p_user_id
      and a.absence_type_id = p_type_id
      and a.status = p_status
      and a.start_date <= to_date
      and a.end_date >= from_date
$$;
