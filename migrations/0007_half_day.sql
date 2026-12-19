alter table absences
    add column half_day boolean not null default false,
    add constraint absences_half_day_check check (not half_day or (unit = 'day' and start_date = end_date));

update absence_types set unit = 'day', measure = 'both' where code = 'early' and unit = 'hour';

update absences a set status = 'cancelled'
where a.unit = 'hour'
  and a.status in ('pending', 'approved')
  and a.absence_type_id = (select id from absence_types where code = 'early')
  and exists (
      select 1 from absences d
      where d.user_id = a.user_id and d.unit = 'day' and d.status in ('pending', 'approved')
        and a.start_date between d.start_date and d.end_date
  );

update absences a set hours = least(8, (
    select sum(o.hours) from absences o
    where o.user_id = a.user_id and o.absence_type_id = a.absence_type_id
      and o.unit = 'hour' and o.start_date = a.start_date and o.status in ('pending', 'approved')
))
where a.unit = 'hour'
  and a.status in ('pending', 'approved')
  and a.absence_type_id = (select id from absence_types where code = 'early')
  and not exists (
      select 1 from absences o
      where o.user_id = a.user_id and o.absence_type_id = a.absence_type_id
        and o.unit = 'hour' and o.start_date = a.start_date and o.status in ('pending', 'approved')
        and o.id < a.id
  );

update absences a set status = 'cancelled'
where a.unit = 'hour'
  and a.status in ('pending', 'approved')
  and a.absence_type_id = (select id from absence_types where code = 'early')
  and exists (
      select 1 from absences o
      where o.user_id = a.user_id and o.absence_type_id = a.absence_type_id
        and o.unit = 'hour' and o.start_date = a.start_date and o.status in ('pending', 'approved')
        and o.id < a.id
  );

update absences
set unit = 'day', half_day = hours <= 4, hours = null, start_time = null, end_time = null
where unit = 'hour' and absence_type_id = (select id from absence_types where code = 'early');

update absence_quotas set amount = round(amount / 8, 2)
where absence_type_id = (select id from absence_types where code = 'early');

update absence_types set measure = 'days' where code = 'early' and unit = 'day';

create or replace function absence_usage(p_user_id bigint, p_type_id bigint, p_status text, from_date date, to_date date)
returns numeric
language sql stable as $$
    select coalesce(sum(
        case
            when a.unit = 'day'
                then business_days(greatest(a.start_date, from_date), least(a.end_date, to_date), u.country_code)
                    * case when a.half_day then 0.5 else 1 end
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
