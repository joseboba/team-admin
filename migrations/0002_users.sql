create table countries (
    code char(2) primary key,
    name text not null check (length(btrim(name)) between 1 and 80)
);

insert into countries (code, name) values ('GT', 'Guatemala');

create table users (
    id bigint generated always as identity primary key,
    name text not null check (length(btrim(name)) between 1 and 120),
    email text not null check (email = lower(btrim(email)) and email like '%_@_%'),
    password_hash text not null,
    role text not null check (role in ('tl', 'manager', 'dev')),
    specialty text check (length(specialty) <= 40),
    country_code char(2) not null default 'GT' references countries (code),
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
