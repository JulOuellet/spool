use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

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
    fn create_task_needs_only_a_title() {
        let task: CreateTask = serde_json::from_str(r#"{"title": "Billing"}"#).unwrap();

        assert_eq!(task.title, "Billing");
        assert_eq!(task.reference, None);
        assert_eq!(task.start_date, None);
    }
}
