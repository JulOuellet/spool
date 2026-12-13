//! How much of the user's Claude plan is used. Claude Code knows; spoold keeps what it
//! last said, for the whole board, since the plan belongs to the account.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use chrono::Utc;
use spool_api::usage::{LimitView, UsageView};
use spool_core::usage::{Limit, UsageService};
use tokio::time::Instant;
use tracing::error;

use crate::events::Events;

/// How long after asking Claude Code it is not asked again.
const FRESH: Duration = Duration::from_secs(60);

pub const SESSION: &str = "five_hour";
pub const WEEK: &str = "seven_day";
/// Starts spoold's name for a week's limit on one model, of which Claude Code only gives
/// the name to show.
pub const WEEK_OF_MODEL: &str = "seven_day:";

#[derive(Clone)]
pub struct PlanUsage {
    limits: UsageService,
    events: Events,
    /// When Claude Code was last asked, by whichever manager.
    asked: Arc<Mutex<Option<Instant>>>,
}

impl PlanUsage {
    pub fn new(limits: UsageService, events: Events) -> Self {
        Self {
            limits,
            events,
            asked: Arc::default(),
        }
    }

    /// Whether it is time to ask Claude Code again. Saying yes counts as asking, so of
    /// several managers at once only one asks.
    pub fn due(&self) -> bool {
        let mut asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        if asked.is_some_and(|asked| now.duration_since(asked) < FRESH) {
            return false;
        }
        *asked = Some(now);
        true
    }

    /// Keeps every limit of the plan as it was just read, in place of those kept before.
    pub async fn answered(&self, limits: &[Limit]) {
        match self.limits.replace(limits).await {
            Ok(()) => self.events.usage_changed(),
            Err(err) => error!(%err, "could not save the plan usage"),
        }
    }

    /// Keeps the limits whose figures moved during a turn, and leaves the others.
    pub async fn noticed(&self, limits: &[Limit]) {
        if limits.is_empty() {
            return;
        }
        match self.limits.update(limits).await {
            Ok(()) => self.events.usage_changed(),
            Err(err) => error!(%err, "could not save the plan usage"),
        }
    }

    pub async fn view(&self) -> spool_core::Result<UsageView> {
        let limits = self.limits.limits(Utc::now()).await?;
        Ok(UsageView {
            limits: limits.into_iter().map(limit_view).collect(),
        })
    }
}

fn limit_view(limit: Limit) -> LimitView {
    LimitView {
        label: label(&limit.name),
        name: limit.name,
        used: limit.used,
        resets_at: limit.resets_at,
        reached: limit.reached,
        read_at: limit.read_at,
    }
}

pub fn label(name: &str) -> String {
    match name {
        SESSION => "Session".into(),
        WEEK => "Week".into(),
        "seven_day_opus" => "Week (Opus)".into(),
        "seven_day_sonnet" => "Week (Sonnet)".into(),
        "seven_day_oauth_apps" => "Week (apps)".into(),
        _ => match name.strip_prefix(WEEK_OF_MODEL) {
            Some(model) => format!("Week ({model})"),
            None => name.replace('_', " "),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn plan_usage() -> PlanUsage {
        let dir = std::env::temp_dir().join(format!("spool-test-{}", uuid::Uuid::new_v4()));
        let pool = spool_core::db::open(&dir.join("spool.db")).await.unwrap();
        PlanUsage::new(UsageService::new(pool), Events::new())
    }

    #[tokio::test]
    async fn claude_code_is_not_asked_again_at_once() {
        let usage = plan_usage().await;

        assert!(usage.due());
        assert!(!usage.clone().due());
    }
}
