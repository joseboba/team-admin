create function absence_days(p_user_id bigint, from_date date, to_date date) returns numeric
language sql stable as $$
    select coalesce(sum(
        absence_usage(p_user_id, t.id, 'approved', from_date, to_date)
            / case t.unit when 'hour' then 8 else 1 end
    ), 0)
    from absence_types t
$$;

create function team_business_days(from_date date, to_date date) returns numeric
language sql stable as $$
    select coalesce(sum(business_days(from_date, to_date, u.country_code)), 0)
    from users u
    where u.role = 'dev' and u.active
$$;
