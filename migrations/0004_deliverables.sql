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

create function committed_original(p_deliverable bigint) returns date language sql stable as $$
    select coalesce(old_date, new_date)
    from date_changes
    where deliverable_id = p_deliverable and field = 'committed'
    order by id
    limit 1
$$;
