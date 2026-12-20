delete from absence_quotas
where absence_type_id in (select id from absence_types where code in ('early', 'permission'));

create function absences_one_early_per_month() returns trigger language plpgsql as $$
begin
    if new.status in ('pending', 'approved')
       and exists (select 1 from absence_types where id = new.absence_type_id and code = 'early') then
        perform pg_advisory_xact_lock(10, new.user_id::int);
        if exists (
            select 1
            from absences a
            join absence_types t on t.id = a.absence_type_id
            where t.code = 'early'
              and a.user_id = new.user_id
              and a.status in ('pending', 'approved')
              and a.id is distinct from new.id
              and date_trunc('month', a.start_date) = date_trunc('month', new.start_date)
        ) then
            raise exception 'only one early per month' using constraint = 'absences_one_early_per_month';
        end if;
    end if;
    return new;
end
$$;

create trigger absences_one_early_per_month before insert or update of user_id, absence_type_id, start_date, status on absences
    for each row execute function absences_one_early_per_month();
