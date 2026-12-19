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
