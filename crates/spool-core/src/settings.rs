use sqlx::{SqliteConnection, SqlitePool};

use crate::Result;

// Must match the CHECK constraint on settings.key.
const DEFAULT_TASK_DIR: &str = "default_task_dir";

/// What the user has chosen for the whole board.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Settings {
    /// The folder the work of a task happens in when the task has none of its own.
    pub default_task_dir: Option<String>,
}

#[derive(Clone)]
pub struct SettingsService {
    pool: SqlitePool,
}

impl SettingsService {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn load(&self) -> Result<Settings> {
        let mut conn = self.pool.acquire().await?;
        Ok(Settings {
            default_task_dir: get(&mut conn, DEFAULT_TASK_DIR).await?,
        })
    }

    /// Replaces every setting. A blank value unsets it.
    pub async fn save(&self, settings: Settings) -> Result<Settings> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let dir = settings.default_task_dir.as_deref().map(str::trim);
        match dir.filter(|dir| !dir.is_empty()) {
            Some(dir) => upsert(&mut tx, DEFAULT_TASK_DIR, dir).await?,
            None => delete(&mut tx, DEFAULT_TASK_DIR).await?,
        }
        let saved = Settings {
            default_task_dir: get(&mut tx, DEFAULT_TASK_DIR).await?,
        };
        tx.commit().await?;
        Ok(saved)
    }
}

async fn get(conn: &mut SqliteConnection, key: &str) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(key)
        .fetch_optional(conn)
        .await
}

async fn upsert(conn: &mut SqliteConnection, key: &str, value: &str) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO settings (key, value) VALUES (?, ?) \
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
    )
    .bind(key)
    .bind(value)
    .execute(conn)
    .await?;
    Ok(())
}

async fn delete(conn: &mut SqliteConnection, key: &str) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM settings WHERE key = ?")
        .bind(key)
        .execute(conn)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_dir(dir: &str) -> Settings {
        Settings {
            default_task_dir: Some(dir.into()),
        }
    }

    #[tokio::test]
    async fn nothing_is_set_at_first() {
        let settings = SettingsService::new(crate::db::test_pool().await);

        assert_eq!(settings.load().await.unwrap(), Settings::default());
    }

    #[tokio::test]
    async fn a_saved_setting_is_trimmed_and_can_be_replaced() {
        let settings = SettingsService::new(crate::db::test_pool().await);

        settings.save(with_dir(" /code/one ")).await.unwrap();
        let saved = settings.save(with_dir("/code/two")).await.unwrap();

        assert_eq!(saved, with_dir("/code/two"));
        assert_eq!(settings.load().await.unwrap(), saved);
    }

    #[tokio::test]
    async fn a_blank_value_unsets_the_setting() {
        let settings = SettingsService::new(crate::db::test_pool().await);
        settings.save(with_dir("/code/one")).await.unwrap();

        let saved = settings.save(with_dir("  ")).await.unwrap();

        assert_eq!(saved, Settings::default());
    }
}
