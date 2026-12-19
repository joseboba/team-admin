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

create table holidays (
    country_code char(2) not null references countries (code),
    day date not null,
    name text not null check (length(btrim(name)) between 1 and 120),
    primary key (country_code, day)
);

create table holiday_reviews (
    country_code char(2) not null references countries (code),
    month_start date not null check (extract(day from month_start) = 1),
    reviewed_by bigint not null references users (id),
    reviewed_at timestamptz not null default now(),
    primary key (country_code, month_start)
);

create function business_days(from_date date, to_date date, p_country char(2)) returns integer
language sql stable as $$
    select count(*)::integer
    from generate_series(from_date::timestamp, to_date::timestamp, interval '1 day') as g(d)
    where extract(isodow from g.d) < 6
      and not exists (
          select 1 from holidays h
          where h.country_code = p_country and h.day = g.d::date
      )
$$;

create function absence_usage(p_user_id bigint, p_type_id bigint, p_status text, from_date date, to_date date)
returns numeric
language sql stable as $$
    select coalesce(sum(
        case when a.unit = 'day'
            then business_days(greatest(a.start_date, from_date), least(a.end_date, to_date), u.country_code)
            else a.hours
        end), 0)
    from absences a
    join users u on u.id = a.user_id
    where a.user_id = p_user_id
      and a.absence_type_id = p_type_id
      and a.status = p_status
      and a.start_date <= to_date
      and a.end_date >= from_date
$$;
