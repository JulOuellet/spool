use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CreateItem {
    pub title: String,
    /// The ref or id of the task the item belongs to.
    pub task: String,
}

/// A partial change: a field left out stays as it is.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EditItem {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct AddDependency {
    /// The id of the item that must be finished first.
    pub depends_on: i64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct SetStatus {
    pub status: Status,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Todo,
    InProgress,
    Blocked,
    Done,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemView {
    pub id: i64,
    pub task_id: Option<i64>,
    pub title: String,
    pub status: Status,
    /// Ids of the items that must be finished before this one.
    pub depends_on: Vec<i64>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_view_json_shape() {
        let json = r#"{
            "id": 1,
            "task_id": 2,
            "title": "review PR",
            "status": "in_progress",
            "depends_on": [4, 5],
            "created_at": "2026-12-08T19:22:17.856Z",
            "updated_at": "2026-12-08T19:22:17.856Z"
        }"#;

        let item: ItemView = serde_json::from_str(json).unwrap();
        assert_eq!(item.status, Status::InProgress);

        let round_trip: serde_json::Value = serde_json::to_value(&item).unwrap();
        let original: serde_json::Value = serde_json::from_str(json).unwrap();
        assert_eq!(round_trip, original);
    }
}
