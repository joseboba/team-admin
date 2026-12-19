mod common;

use common::{PASSWORD, body_text, get_as, login};
use sqlx::PgPool;

#[sqlx::test(migrations = "./migrations")]
async fn list_tables_label_every_cell_for_the_stacked_layout(pool: PgPool) {
    common::seed_users(&pool).await;
    sqlx::query("insert into releases (name) values ('R1')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("insert into deliverables (title) values ('Algo')")
        .execute(&pool)
        .await
        .unwrap();
    let app = common::test_app(pool).await;
    let tl = login(app.clone(), "tl@test.local", PASSWORD).await;
    for path in [
        "/admin/users",
        "/admin/countries",
        "/admin/absence-types",
        "/deliverables",
        "/releases",
    ] {
        let page = body_text(get_as(app.clone(), path, &tl).await).await;
        assert!(page.contains("<table class=\"table stacked\">"), "{path}");
        let unlabeled = page
            .split("<td")
            .skip(1)
            .filter(|cell| {
                let tag = cell.split('>').next().unwrap_or_default();
                !tag.contains("data-label=") && !tag.contains("class=\"acts\"")
            })
            .count();
        assert_eq!(unlabeled, 0, "{path}");
    }
}
