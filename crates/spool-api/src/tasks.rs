use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CreateTask {
    pub title: String,
    #[serde(rename = "ref")]
    pub reference: Option<String>,
    pub link: Option<String>,
    pub start_date: Option<NaiveDate>,
    pub due_date: Option<NaiveDate>,
    /// The folder the task's work happens in. Must be an absolute path.
    pub dir: Option<String>,
}

/// A partial change: a field left out stays as it is, and `null` clears a field
/// that can be empty.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EditTask {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(
        rename = "ref",
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub reference: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub link: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_date: Option<NaiveDate>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub due_date: Option<Option<NaiveDate>>,
}

// Without this serde reads both a missing field and `null` as `None`.
fn present<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetDir {
    /// `null` clears the folder.
    pub dir: Option<String>,
}

/// Query parameters of the task list.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct ListTasks {
    #[serde(default)]
    pub archived: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct SetStatus {
    pub status: Status,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct SetDueDate {
    /// `null` clears the due date.
    pub due_date: Option<NaiveDate>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct MoveTask {
    /// Position counted from 1 among all tasks, archived ones included.
    pub position: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Open,
    Done,
    Archived,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskView {
    pub id: i64,
    #[serde(rename = "ref")]
    pub reference: Option<String>,
    pub title: String,
    pub link: Option<String>,
    pub status: Status,
    pub start_date: NaiveDate,
    pub due_date: Option<NaiveDate>,
    pub dir: Option<String>,
    /// Its place in the user's order of all tasks, counted from 1.
    pub position: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_view_json_shape() {
        let json = r#"{
            "id": 1,
            "ref": "DATA-123",
            "title": "Customer export pipeline",
            "link": null,
            "status": "open",
            "start_date": "2026-12-08",
            "due_date": "2026-12-21",
            "dir": null,
            "position": 3,
            "created_at": "2026-12-08T19:22:17.856Z",
            "updated_at": "2026-12-08T19:22:17.856Z"
        }"#;

        let task: TaskView = serde_json::from_str(json).unwrap();
        assert_eq!(task.status, Status::Open);

        let round_trip: serde_json::Value = serde_json::to_value(&task).unwrap();
        let original: serde_json::Value = serde_json::from_str(json).unwrap();
        assert_eq!(round_trip, original);
    }

    #[test]
    fn an_edit_tells_a_cleared_field_from_an_untouched_one() {
        let edit: EditTask =
            serde_json::from_str(r#"{"ref": null, "due_date": "2027-01-15"}"#).unwrap();

        assert_eq!(edit.reference, Some(None));
        assert_eq!(edit.link, None);
        assert_eq!(edit.due_date, Some(NaiveDate::from_ymd_opt(2027, 1, 15)));
        assert_eq!(
            serde_json::to_value(&edit).unwrap(),
            serde_json::json!({"ref": null, "due_date": "2027-01-15"})
        );
    }

    #[test]
    fn create_task_needs_only_a_title() {
        let task: CreateTask = serde_json::from_str(r#"{"title": "Billing"}"#).unwrap();

        assert_eq!(task.title, "Billing");
        assert_eq!(task.reference, None);
        assert_eq!(task.start_date, None);
    }
}
