//! How much of the user's Claude plan is used. Claude Code knows; spoold keeps what it
//! last said, for the whole board, since the plan belongs to the account.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use chrono::{DateTime, DurationRound, TimeDelta, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use spool_api::usage::{LimitView, UsageView};
use spool_core::usage::{Limit, UsageService};
use tokio::time::Instant;
use tracing::{error, warn};

use crate::events::Events;

/// How long after asking Claude Code it is not asked again.
const FRESH: Duration = Duration::from_secs(60);

const SESSION: &str = "five_hour";
const WEEK: &str = "seven_day";
/// Starts spoold's name for a week's limit on one model, of which Claude Code only gives
/// the name to show.
const WEEK_OF_MODEL: &str = "seven_day:";
const REJECTED: &str = "rejected";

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

    /// What to ask Claude Code. It answers from claude.ai without reaching a model, also
    /// during a turn (`detached`), and leaves out its slow scan of local transcripts.
    pub fn request() -> Value {
        json!({ "subtype": "get_usage", "skip_behaviors": true, "detached": true })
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

    /// Keeps Claude Code's answer to `request`, which names every limit of the plan.
    pub async fn answered(&self, answer: Value) {
        let answer = match serde_json::from_value::<UsageAnswer>(answer) {
            Ok(answer) => answer,
            Err(err) => return warn!(%err, "unreadable plan usage from Claude Code"),
        };
        let limits = match answer.rate_limits {
            Some(rate_limits) => limits_of(rate_limits, Utc::now()),
            // An account without a plan, such as one paying by API key, has no limits.
            None if !answer.rate_limits_available => Vec::new(),
            // Claude Code could not read them this time; what is kept still stands.
            None => return,
        };
        match self.limits.replace(&limits).await {
            Ok(()) => self.events.usage_changed(),
            Err(err) => error!(%err, "could not save the plan usage"),
        }
    }

    /// Keeps what a `rate_limit_event` line says, which Claude Code writes during a turn
    /// when the figures changed.
    pub async fn noticed(&self, info: RateLimitInfo) {
        let limits = limits_in(info, Utc::now());
        if limits.is_empty() {
            return;
        }
        match self.limits.update(&limits).await {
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

fn label(name: &str) -> String {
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

/// Claude Code's answer to `get_usage`, of which this is the part spoold uses.
#[derive(Deserialize)]
struct UsageAnswer {
    #[serde(default)]
    rate_limits_available: bool,
    rate_limits: Option<RateLimits>,
}

#[derive(Deserialize)]
struct RateLimits {
    five_hour: Option<Window>,
    seven_day: Option<Window>,
    seven_day_opus: Option<Window>,
    seven_day_sonnet: Option<Window>,
    seven_day_oauth_apps: Option<Window>,
    #[serde(default)]
    model_scoped: Vec<ModelWindow>,
}

#[derive(Deserialize)]
struct Window {
    /// Percent used, a whole number. Claude Code says to tell a reached limit by this
    /// one: the precise figure of a blocked account can read just under 100.
    utilization: Option<f64>,
    /// The same to one decimal.
    utilization_precise: Option<f64>,
    resets_at: Option<DateTime<Utc>>,
}

#[derive(Deserialize)]
struct ModelWindow {
    display_name: String,
    #[serde(flatten)]
    window: Window,
}

fn limits_of(rate_limits: RateLimits, now: DateTime<Utc>) -> Vec<Limit> {
    let named = [
        (SESSION, rate_limits.five_hour),
        (WEEK, rate_limits.seven_day),
        ("seven_day_opus", rate_limits.seven_day_opus),
        ("seven_day_sonnet", rate_limits.seven_day_sonnet),
        ("seven_day_oauth_apps", rate_limits.seven_day_oauth_apps),
    ];
    let named = named
        .into_iter()
        .filter_map(|(name, window)| Some((name.to_owned(), window?)));
    let of_models = rate_limits.model_scoped.into_iter().map(|model| {
        (
            format!("{WEEK_OF_MODEL}{}", model.display_name),
            model.window,
        )
    });

    named
        .chain(of_models)
        .map(|(name, window)| Limit {
            name,
            used: window.utilization_precise.or(window.utilization),
            resets_at: window.resets_at.map(to_the_minute),
            reached: window.utilization.is_some_and(|used| used >= 100.0),
            read_at: now,
        })
        .collect()
}

/// The `rate_limit_info` of a `rate_limit_event` line, of which this is the part spoold
/// uses. Unlike in the answer to `get_usage`, figures are fractions and times are
/// seconds since 1970.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RateLimitInfo {
    /// Whether requests go through. `rejected` when they do not, because of the limit
    /// that `rate_limit_type` names.
    #[serde(default)]
    status: String,
    rate_limit_type: Option<String>,
    resets_at: Option<i64>,
    utilization: Option<f64>,
    #[serde(default)]
    unified_windows: UnifiedWindows,
}

// Claude Code also lists `seven_day_overage_included` here, which is left out: nothing
// says which limit of the `get_usage` answer it is.
#[derive(Deserialize, Default)]
struct UnifiedWindows {
    five_hour: Option<EventWindow>,
    seven_day: Option<EventWindow>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EventWindow {
    utilization: f64,
    resets_at: i64,
    status: Option<String>,
}

fn limits_in(info: RateLimitInfo, now: DateTime<Utc>) -> Vec<Limit> {
    let windows = [
        (SESSION, info.unified_windows.five_hour),
        (WEEK, info.unified_windows.seven_day),
    ];
    let mut limits: Vec<Limit> = windows
        .into_iter()
        .filter_map(|(name, window)| {
            let window = window?;
            Some(Limit {
                name: name.to_owned(),
                used: Some(percent(window.utilization)),
                resets_at: DateTime::from_timestamp(window.resets_at, 0),
                reached: window.status.as_deref() == Some(REJECTED),
                read_at: now,
            })
        })
        .collect();

    if info.status == REJECTED
        && let Some(name) = info.rate_limit_type
    {
        match limits.iter_mut().find(|limit| limit.name == name) {
            Some(limit) => limit.reached = true,
            None => limits.push(Limit {
                name,
                used: info.utilization.map(percent),
                resets_at: info
                    .resets_at
                    .and_then(|seconds| DateTime::from_timestamp(seconds, 0)),
                reached: true,
                read_at: now,
            }),
        }
    }
    limits
}

/// A fraction as a percentage to one decimal.
fn percent(fraction: f64) -> f64 {
    (fraction * 1000.0).round() / 10.0
}

/// Claude Code's reset times differ by a fraction of a second from one answer to the next.
fn to_the_minute(time: DateTime<Utc>) -> DateTime<Utc> {
    time.duration_round(TimeDelta::minutes(1)).unwrap_or(time)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Both documents have the shape Claude Code 2.1.337 wrote, cut down to a few of the
    // fields spoold does not read, with invented figures.
    const ANSWER: &str = r#"{
        "session": {"total_cost_usd": 0, "model_usage": {}},
        "subscription_type": "max",
        "rate_limits_available": true,
        "rate_limits": {
            "five_hour": {"utilization": 13, "utilization_precise": 12.5, "resets_at": "2099-01-01T04:59:59.800747+00:00", "limit_dollars": null, "locked_reason": null},
            "seven_day": {"utilization": 100, "utilization_precise": 99.8, "resets_at": "2099-01-05T17:00:00.180098+00:00", "limit_dollars": null, "locked_reason": null},
            "seven_day_oauth_apps": null,
            "seven_day_opus": null,
            "seven_day_sonnet": {"utilization": 0, "resets_at": null},
            "tangelo": null,
            "extra_usage": {"is_enabled": false, "monthly_limit": null, "used_credits": null, "utilization": null, "currency": "USD"},
            "limits": [{"kind": "session", "group": "session", "percent": 13, "severity": "normal", "is_active": true}],
            "model_scoped": [{"display_name": "Test", "utilization": 3, "utilization_precise": 2.5, "resets_at": "2099-01-05T17:00:00.180281+00:00"}]
        },
        "behaviors": null
    }"#;

    const EVENT: &str = r#"{"status":"allowed","resetsAt":4070926800,"rateLimitType":"five_hour","overageStatus":"rejected","overageDisabledReason":"org_level_disabled_until","isUsingOverage":false,"unifiedWindows":{"five_hour":{"utilization":0.14,"resetsAt":4070926800,"status":"allowed"},"seven_day":{"utilization":0.41,"resetsAt":4071315600,"status":"allowed"},"seven_day_overage_included":{"utilization":0.42,"resetsAt":4071315600,"status":"allowed"}}}"#;

    fn now() -> DateTime<Utc> {
        "2098-12-31T23:30:00Z".parse().unwrap()
    }

    fn limit(name: &str, used: Option<f64>, resets_at: Option<&str>, reached: bool) -> Limit {
        Limit {
            name: name.into(),
            used,
            resets_at: resets_at.map(|time| time.parse().unwrap()),
            reached,
            read_at: now(),
        }
    }

    fn limits_in_event(event: &str) -> Vec<Limit> {
        limits_in(serde_json::from_str(event).unwrap(), now())
    }

    #[test]
    fn an_answer_names_every_limit_of_the_plan() {
        let answer: UsageAnswer = serde_json::from_str(ANSWER).unwrap();

        let limits = limits_of(answer.rate_limits.unwrap(), now());

        assert_eq!(
            limits,
            [
                limit("five_hour", Some(12.5), Some("2099-01-01T05:00:00Z"), false),
                // Reached by the whole figure, though the precise one is under 100.
                limit("seven_day", Some(99.8), Some("2099-01-05T17:00:00Z"), true),
                limit("seven_day_sonnet", Some(0.0), None, false),
                limit(
                    "seven_day:Test",
                    Some(2.5),
                    Some("2099-01-05T17:00:00Z"),
                    false
                ),
            ]
        );
        let labels: Vec<String> = limits.iter().map(|limit| label(&limit.name)).collect();
        assert_eq!(labels, ["Session", "Week", "Week (Sonnet)", "Week (Test)"]);
    }

    #[test]
    fn a_rate_limit_line_updates_the_session_and_the_week() {
        assert_eq!(
            limits_in_event(EVENT),
            [
                limit("five_hour", Some(14.0), Some("2099-01-01T05:00:00Z"), false),
                limit("seven_day", Some(41.0), Some("2099-01-05T17:00:00Z"), false),
            ]
        );
    }

    // Shapes taken from Claude Code's schema: no refused request was seen.
    #[test]
    fn a_rate_limit_line_says_when_a_limit_is_reached() {
        let refused = r#"{"status":"rejected","resetsAt":4070926800,"rateLimitType":"five_hour","unifiedWindows":{"five_hour":{"utilization":1.02,"resetsAt":4070926800,"status":"rejected","surpassedThreshold":1},"seven_day":{"utilization":0.41,"resetsAt":4071315600,"status":"allowed"}}}"#;
        assert_eq!(
            limits_in_event(refused),
            [
                limit("five_hour", Some(102.0), Some("2099-01-01T05:00:00Z"), true),
                limit("seven_day", Some(41.0), Some("2099-01-05T17:00:00Z"), false),
            ]
        );

        // Without the windows, which Claude Code marks as internal.
        let bare =
            r#"{"status":"rejected","resetsAt":4071315600,"rateLimitType":"seven_day_opus"}"#;
        assert_eq!(
            limits_in_event(bare),
            [limit(
                "seven_day_opus",
                None,
                Some("2099-01-05T17:00:00Z"),
                true
            )]
        );

        assert_eq!(limits_in_event(r#"{"status":"allowed"}"#), []);
    }

    async fn plan_usage() -> PlanUsage {
        let dir = std::env::temp_dir().join(format!("spool-test-{}", uuid::Uuid::new_v4()));
        let pool = spool_core::db::open(&dir.join("spool.db")).await.unwrap();
        PlanUsage::new(UsageService::new(pool), Events::new())
    }

    fn shown(view: &UsageView) -> Vec<(&str, Option<f64>, bool)> {
        let limits = view.limits.iter();
        limits
            .map(|limit| (limit.label.as_str(), limit.used, limit.reached))
            .collect()
    }

    #[tokio::test]
    async fn what_claude_code_says_is_kept_and_announced() {
        let usage = plan_usage().await;
        let mut announced = usage.events.counter();
        assert_eq!(usage.view().await.unwrap(), UsageView::default());

        usage.answered(serde_json::from_str(ANSWER).unwrap()).await;
        usage.noticed(serde_json::from_str(EVENT).unwrap()).await;

        assert_eq!(
            shown(&usage.view().await.unwrap()),
            [
                ("Session", Some(14.0), false),
                ("Week", Some(41.0), false),
                ("Week (Sonnet)", Some(0.0), false),
                ("Week (Test)", Some(2.5), false),
            ]
        );
        assert_eq!(announced(), 2);
    }

    #[tokio::test]
    async fn an_answer_without_figures_keeps_those_of_a_plan_and_clears_the_others() {
        let usage = plan_usage().await;
        usage.answered(serde_json::from_str(ANSWER).unwrap()).await;

        // Claude Code could not reach claude.ai.
        let unread = json!({ "rate_limits_available": true, "rate_limits": null });
        usage.answered(unread).await;
        assert_eq!(usage.view().await.unwrap().limits.len(), 4);

        let no_plan = json!({ "rate_limits_available": false, "rate_limits": null });
        usage.answered(no_plan).await;
        assert_eq!(usage.view().await.unwrap(), UsageView::default());
    }

    #[tokio::test]
    async fn claude_code_is_not_asked_again_at_once() {
        let usage = plan_usage().await;

        assert!(usage.due());
        assert!(!usage.clone().due());
    }
}
