use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Who raised a request, and so who is told once the user has handled it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Raiser {
    /// Nobody is told.
    #[default]
    User,
    RootManager,
    TaskManager {
        task_id: i64,
    },
    /// A standalone chat, which is told like a manager.
    StandaloneChat {
        chat_id: i64,
    },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CreateRequest {
    /// What is needed from the user.
    pub body: String,
    #[serde(default)]
    pub raised_by: Raiser,
    /// The ref or id of the task it is about. When absent: the item's task, else the task
    /// of the manager who raises it.
    pub task: Option<String>,
    /// The id of the item it is about.
    pub item: Option<i64>,
    /// Position counted from 1; the end of the queue when absent.
    pub position: Option<usize>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HandleRequest {
    /// The user's answer, passed on to the manager who raised the request.
    pub reply: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct MoveRequest {
    /// Position counted from 1.
    pub position: usize,
}

/// One entry of the queue.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RequestView {
    pub id: i64,
    pub body: String,
    pub raised_by: Raiser,
    pub task_id: Option<i64>,
    pub item_id: Option<i64>,
    /// Counted from 1.
    pub position: i64,
    pub created_at: DateTime<Utc>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_view_json_shape() {
        let json = r#"{
            "id": 7,
            "body": "merge PR #12",
            "raised_by": { "kind": "task_manager", "task_id": 2 },
            "task_id": 2,
            "item_id": null,
            "position": 1,
            "created_at": "2026-12-11T19:22:17.856Z"
        }"#;

        let request: RequestView = serde_json::from_str(json).unwrap();
        assert_eq!(request.raised_by, Raiser::TaskManager { task_id: 2 });

        let round_trip: serde_json::Value = serde_json::to_value(&request).unwrap();
        let original: serde_json::Value = serde_json::from_str(json).unwrap();
        assert_eq!(round_trip, original);
    }

    #[test]
    fn a_request_is_the_users_unless_it_says_otherwise() {
        let plain: CreateRequest = serde_json::from_str(r#"{ "body": "call the bank" }"#).unwrap();
        let root: CreateRequest =
            serde_json::from_str(r#"{ "body": "x", "raised_by": { "kind": "root_manager" } }"#)
                .unwrap();

        assert_eq!(plain.raised_by, Raiser::User);
        assert_eq!(root.raised_by, Raiser::RootManager);
    }
}
