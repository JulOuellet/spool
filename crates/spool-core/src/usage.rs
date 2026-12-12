use chrono::{DateTime, Utc};
use sqlx::{FromRow, SqliteConnection, SqlitePool};

use crate::Result;

/// One limit of the user's Claude plan, as Claude Code last reported it.
#[derive(Debug, Clone, PartialEq, FromRow)]
pub struct Limit {
    /// Claude Code's name for the limit, such as `five_hour`. Not an enum: the plan
    /// decides which limits exist, and some are named after a model.
    pub name: String,
    /// Percent of the limit used. It can pass 100.
    pub used: Option<f64>,
    pub resets_at: Option<DateTime<Utc>>,
    pub reached: bool,
    pub read_at: DateTime<Utc>,
}

impl Limit {
    /// The limit as far as it is still known at `now`: once its reset time has passed,
    /// what was read describes a window that is over.
    fn at(self, now: DateTime<Utc>) -> Self {
        if self.resets_at.is_some_and(|resets_at| resets_at <= now) {
            Self {
                used: None,
                resets_at: None,
                reached: false,
                ..self
            }
        } else {
            self
        }
    }
}

#[derive(Clone)]
pub struct UsageService {
    pool: SqlitePool,
}

impl UsageService {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// The limits in the order Claude Code listed them. Core has no clock, so the caller
    /// says what time it is.
    pub async fn limits(&self, now: DateTime<Utc>) -> Result<Vec<Limit>> {
        let mut conn = self.pool.acquire().await?;
        let limits = list(&mut conn).await?;
        Ok(limits.into_iter().map(|limit| limit.at(now)).collect())
    }

    /// Keeps a reading of every limit of the plan: those it does not name are gone.
    pub async fn replace(&self, limits: &[Limit]) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        delete_all(&mut tx).await?;
        for limit in limits {
            upsert(&mut tx, limit).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Keeps a reading of some limits and leaves the others alone. A limit read without
    /// a figure keeps the one it had.
    pub async fn update(&self, limits: &[Limit]) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        for limit in limits {
            upsert(&mut tx, limit).await?;
        }
        tx.commit().await?;
        Ok(())
    }
}

async fn list(conn: &mut SqliteConnection) -> sqlx::Result<Vec<Limit>> {
    sqlx::query_as("SELECT name, used, resets_at, reached, read_at FROM plan_limits ORDER BY id")
        .fetch_all(conn)
        .await
}

async fn delete_all(conn: &mut SqliteConnection) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM plan_limits").execute(conn).await?;
    Ok(())
}

async fn upsert(conn: &mut SqliteConnection, limit: &Limit) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO plan_limits (name, used, resets_at, reached, read_at) VALUES (?, ?, ?, ?, ?) \
         ON CONFLICT (name) DO UPDATE SET used = coalesce(excluded.used, used), \
         resets_at = excluded.resets_at, reached = excluded.reached, read_at = excluded.read_at",
    )
    .bind(&limit.name)
    .bind(limit.used)
    .bind(limit.resets_at)
    .bind(limit.reached)
    .bind(limit.read_at)
    .execute(conn)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use chrono::TimeDelta;

    use super::*;

    fn noon() -> DateTime<Utc> {
        "2026-12-11T12:00:00Z".parse().unwrap()
    }

    fn limit(name: &str, used: f64, read_at: DateTime<Utc>) -> Limit {
        Limit {
            name: name.into(),
            used: Some(used),
            resets_at: Some(read_at + TimeDelta::hours(3)),
            reached: false,
            read_at,
        }
    }

    #[tokio::test]
    async fn nothing_is_known_at_first() {
        let usage = UsageService::new(crate::db::test_pool().await);

        assert_eq!(usage.limits(noon()).await.unwrap(), []);
    }

    #[tokio::test]
    async fn a_full_reading_replaces_what_was_known() {
        let usage = UsageService::new(crate::db::test_pool().await);
        let first = [
            limit("five_hour", 12.5, noon()),
            limit("seven_day_opus", 3.0, noon()),
        ];
        usage.replace(&first).await.unwrap();
        assert_eq!(usage.limits(noon()).await.unwrap(), first);

        let later = noon() + TimeDelta::minutes(5);
        let second = [
            limit("seven_day", 40.0, later),
            limit("five_hour", 14.0, later),
        ];
        usage.replace(&second).await.unwrap();

        assert_eq!(usage.limits(later).await.unwrap(), second);
    }

    #[tokio::test]
    async fn a_partial_reading_leaves_the_other_limits_alone() {
        let usage = UsageService::new(crate::db::test_pool().await);
        let session = limit("five_hour", 99.0, noon());
        let week = limit("seven_day", 40.0, noon());
        usage
            .replace(&[session.clone(), week.clone()])
            .await
            .unwrap();

        // Read without a figure, as when Claude Code only says that it is reached.
        let later = noon() + TimeDelta::minutes(5);
        let reached = Limit {
            used: None,
            reached: true,
            read_at: later,
            ..session
        };
        usage.update(std::slice::from_ref(&reached)).await.unwrap();

        let kept = Limit {
            used: Some(99.0),
            ..reached
        };
        assert_eq!(usage.limits(later).await.unwrap(), [kept, week]);
    }

    #[tokio::test]
    async fn a_limit_whose_reset_time_has_passed_is_no_longer_known() {
        let usage = UsageService::new(crate::db::test_pool().await);
        let read = Limit {
            reached: true,
            ..limit("five_hour", 100.0, noon())
        };
        usage.replace(std::slice::from_ref(&read)).await.unwrap();

        let limits = usage.limits(noon() + TimeDelta::hours(3)).await.unwrap();

        let unknown = Limit {
            used: None,
            resets_at: None,
            reached: false,
            ..read
        };
        assert_eq!(limits, [unknown]);
    }
}
