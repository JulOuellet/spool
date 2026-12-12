use std::fmt::Display;

use chrono::{DateTime, Local, TimeDelta, TimeZone};
use reqwest::blocking::Client;
use spool_api::usage::{LimitView, UsageView};

/// Runs `spool usage`.
pub fn run(client: &Client, addr: &str, json: bool) -> anyhow::Result<()> {
    let response = crate::send(client.get(format!("http://{addr}/usage")), addr)?;
    if json {
        println!("{}", response.text()?);
    } else {
        for line in lines(&response.json()?, Local::now()) {
            println!("{line}");
        }
    }
    Ok(())
}

/// What to print at `now`, whose time zone is the one times are shown in.
fn lines<Tz>(view: &UsageView, now: DateTime<Tz>) -> Vec<String>
where
    Tz: TimeZone,
    Tz::Offset: Display,
{
    if view.limits.is_empty() {
        return vec!["Claude Code has not reported any limit of the Claude plan.".into()];
    }
    let mut lines = vec!["Claude plan usage:".to_owned()];
    lines.extend(view.limits.iter().map(|limit| line(limit, &now)));
    lines
}

fn line<Tz>(limit: &LimitView, now: &DateTime<Tz>) -> String
where
    Tz: TimeZone,
    Tz::Offset: Display,
{
    let used = match limit.used {
        Some(used) => format!("{used:.0}% used"),
        None => "not known".into(),
    };
    let reached = if limit.reached { ", LIMIT REACHED" } else { "" };
    let resets = match limit.resets_at {
        Some(resets_at) => format!(
            ", resets {} (in {})",
            resets_at
                .with_timezone(&now.timezone())
                .format("%a %-d %b %H:%M"),
            span(resets_at.signed_duration_since(now)),
        ),
        None => String::new(),
    };
    let age = span(now.clone().signed_duration_since(limit.read_at));
    format!(
        "  {:<14} {used}{reached}{resets}; read {age} ago",
        limit.label
    )
}

/// A length of time in its two largest units.
fn span(length: TimeDelta) -> String {
    let minutes = length.num_minutes();
    match (minutes / (24 * 60), minutes / 60 % 24, minutes % 60) {
        (0, 0, 0) => "less than a minute".into(),
        (0, 0, minutes) => format!("{minutes} min"),
        (0, hours, minutes) => format!("{hours} h {minutes} min"),
        (days, hours, _) => format!("{days} d {hours} h"),
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;

    fn time(text: &str) -> DateTime<Utc> {
        text.parse().unwrap()
    }

    fn limit(label: &str, used: Option<f64>, resets_at: Option<&str>, read_at: &str) -> LimitView {
        LimitView {
            name: label.to_lowercase(),
            label: label.into(),
            used,
            resets_at: resets_at.map(time),
            reached: used.is_some_and(|used| used >= 100.0),
            read_at: time(read_at),
        }
    }

    #[test]
    fn each_limit_is_a_line_with_its_reset_time_and_its_age() {
        let view = UsageView {
            limits: vec![
                limit(
                    "Session",
                    Some(100.0),
                    Some("2026-12-11T17:30:00Z"),
                    "2026-12-11T13:59:40Z",
                ),
                limit(
                    "Week",
                    Some(41.4),
                    Some("2026-12-17T17:00:00Z"),
                    "2026-12-11T13:48:00Z",
                ),
                limit("Week (Test)", None, None, "2026-12-11T10:55:00Z"),
            ],
        };

        assert_eq!(
            lines(&view, time("2026-12-11T14:00:00Z")),
            [
                "Claude plan usage:",
                "  Session        100% used, LIMIT REACHED, resets Fri 11 Dec 17:30 (in 3 h 30 min); read less than a minute ago",
                "  Week           41% used, resets Thu 17 Dec 17:00 (in 6 d 3 h); read 12 min ago",
                "  Week (Test)    not known; read 3 h 5 min ago",
            ]
        );
    }

    #[test]
    fn having_no_figures_is_said() {
        let lines = lines(&UsageView::default(), time("2026-12-11T14:00:00Z"));

        assert_eq!(
            lines,
            ["Claude Code has not reported any limit of the Claude plan."]
        );
    }
}
