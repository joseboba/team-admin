insert into absences (user_id, absence_type_id, unit, start_date, end_date, status, decided_by, decided_at)
select dev.id, t.id, 'day', '2027-01-04', '2027-01-08', 'approved', tl.id, now()
from users dev, users tl, absence_types t
where dev.email = 'dev.a@test.local' and tl.email = 'tl@test.local' and t.code = 'vacation';

insert into absences (user_id, absence_type_id, unit, start_date, end_date, half_day, status, decided_by, decided_at)
select dev.id, t.id, 'day', '2027-01-12', '2027-01-12', true, 'approved', tl.id, now()
from users dev, users tl, absence_types t
where dev.email = 'dev.a@test.local' and tl.email = 'tl@test.local' and t.code = 'early';

insert into deliverables (title, owner_id, estimate_days, committed_date, internal_date, delivered_on, status)
select 'D1', id, 5, '2027-01-15', '2027-01-12', '2027-01-12', 'delivered' from users where email = 'dev.a@test.local';

insert into deliverables (title, owner_id, estimate_days, committed_date, internal_date, delivered_on, status)
select 'D2', id, 3, '2027-01-13', '2027-01-10', '2027-01-20', 'delivered' from users where email = 'dev.b@test.local';

insert into deliverables (title, owner_id, estimate_days, committed_date, internal_date, status)
select 'D3', id, 2, '2027-01-18', '2027-01-14', 'in_progress' from users where email = 'dev.b@test.local';

insert into date_changes (deliverable_id, field, old_date, new_date, reason_category, reason_note, source, changed_by, changed_at)
select d.id, 'committed', '2027-01-13', '2027-01-15', 'estimation', 'Subestimado', 'portal', tl.id, '2027-01-11 10:00:00+00'
from deliverables d, users tl where d.title = 'D2' and tl.email = 'tl@test.local';

update deliverables set committed_date = '2027-01-15' where title = 'D2';
