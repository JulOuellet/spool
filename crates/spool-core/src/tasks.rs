use chrono::{DateTime, NaiveDate, Utc};
use sqlx::SqliteConnection;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, sqlx::Type)]
#[sqlx(transparent)]
pub struct TaskId(pub i64);

// Must match the CHECK constraint on tasks.status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(rename_all = "snake_case")]
pub enum Status {
    Open,
    Done,
    Archived,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Task {
    pub id: TaskId,
    // `ref` is a Rust keyword, so the field cannot share the column's name.
    #[sqlx(rename = "ref")]
    pub reference: Option<String>,
    pub title: String,
    pub link: Option<String>,
    pub status: Status,
    pub start_date: NaiveDate,
    pub due_date: Option<NaiveDate>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

async fn insert(
    conn: &mut SqliteConnection,
    reference: Option<&str>,
    title: &str,
    link: Option<&str>,
    start_date: NaiveDate,
    due_date: Option<NaiveDate>,
) -> sqlx::Result<Task> {
    sqlx::query_as(
        "INSERT INTO tasks (ref, title, link, start_date, due_date) VALUES (?, ?, ?, ?, ?) RETURNING *",
    )
    .bind(reference)
    .bind(title)
    .bind(link)
    .bind(start_date)
    .bind(due_date)
    .fetch_one(conn)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    #[tokio::test]
    async fn insert_returns_the_stored_task() {
        let pool = crate::db::test_pool().await;
        let mut conn = pool.acquire().await.unwrap();

        let task = insert(
            &mut conn,
            Some("DATA-123"),
            "Customer export pipeline",
            None,
            day(2026, 12, 8),
            Some(day(2026, 12, 21)),
        )
        .await
        .unwrap();

        assert_eq!(task.id, TaskId(1));
        assert_eq!(task.reference.as_deref(), Some("DATA-123"));
        assert_eq!(task.title, "Customer export pipeline");
        assert_eq!(task.link, None);
        assert_eq!(task.status, Status::Open);
        assert_eq!(task.start_date, day(2026, 12, 8));
        assert_eq!(task.due_date, Some(day(2026, 12, 21)));
    }

    #[tokio::test]
    async fn insert_rejects_a_duplicate_ref_but_allows_several_without_one() {
        let pool = crate::db::test_pool().await;
        let mut conn = pool.acquire().await.unwrap();
        let start = day(2026, 12, 8);

        insert(&mut conn, Some("DATA-123"), "first", None, start, None)
            .await
            .unwrap();
        insert(&mut conn, None, "no ref", None, start, None)
            .await
            .unwrap();
        insert(&mut conn, None, "no ref either", None, start, None)
            .await
            .unwrap();

        let duplicate = insert(&mut conn, Some("DATA-123"), "second", None, start, None).await;

        assert!(duplicate.is_err());
    }
}
