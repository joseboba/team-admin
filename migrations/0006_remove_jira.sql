drop table jira_sync_runs;
drop table jira_config;

delete from date_change_requests where source = 'jira';
alter table date_change_requests
    drop constraint date_change_requests_source_check,
    add constraint date_change_requests_source_check check (source = 'dev');

alter table deliverables
    drop column jira_status,
    drop column jira_due_date,
    drop column jira_parent_key,
    drop column jira_synced_at;

alter table releases drop column jira_version_id;

drop index users_jira_account_id_key;
alter table users drop column jira_account_id;
