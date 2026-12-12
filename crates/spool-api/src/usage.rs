use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// How much of the user's Claude plan is used, as Claude Code last reported it. It
/// belongs to the account, so it is the same for every manager.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageView {
    /// Empty until Claude Code has reported, and for an account without plan limits.
    pub limits: Vec<LimitView>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LimitView {
    /// Claude Code's name for the limit, such as `five_hour` or `seven_day`.
    pub name: String,
    /// The name to show, such as `Session` or `Week`.
    pub label: String,
    /// Percent of the limit used. `null` when it is not known, as after the limit's
    /// reset time has passed without a new report.
    pub used: Option<f64>,
    pub resets_at: Option<DateTime<Utc>>,
    /// Whether the limit is used up.
    pub reached: bool,
    /// When Claude Code reported this.
    pub read_at: DateTime<Utc>,
}
