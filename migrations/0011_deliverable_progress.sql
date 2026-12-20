alter table deliverables add column progress smallint not null default 0 check (progress between 0 and 100);

update deliverables set progress = 100 where status = 'delivered';

create function deliverables_delivered_is_complete() returns trigger language plpgsql as $$
begin
    if new.status = 'delivered' then
        new.progress := 100;
    end if;
    return new;
end
$$;

create trigger deliverables_delivered_is_complete before insert or update on deliverables
    for each row execute function deliverables_delivered_is_complete();
