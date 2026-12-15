use axum::extract::{FromRequestParts, Query};
use axum::http::request::Parts;
use spool_api::chat::ChatScope;
use spool_core::chat::Scope;
use spool_core::standalone::StandaloneId;

use crate::error::ApiError;
use crate::http::AppState;

/// Which chat a request is about, read from its query: `?task=` (a ref or an id) for that
/// task's manager, `?chat=` (an id) for a standalone chat, neither for the root manager.
/// A task or a chat that does not exist is refused, and so is a closed chat.
pub struct ScopeQuery(pub Scope);

impl FromRequestParts<AppState> for ScopeQuery {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let Query(query) = Query::<ChatScope>::from_request_parts(parts, state)
            .await
            .map_err(|err| ApiError::BadRequest(err.body_text()))?;
        let scope = match (query.task, query.chat) {
            (None, None) => Scope::Root,
            (Some(task), None) => Scope::Task(state.tasks.find(&task).await?.id),
            (None, Some(chat)) => {
                Scope::Standalone(state.chats.find_open(StandaloneId(chat)).await?.id)
            }
            (Some(_), Some(_)) => {
                return Err(ApiError::BadRequest(
                    "name a task or a chat, not both".into(),
                ));
            }
        };
        Ok(Self(scope))
    }
}

#[cfg(test)]
mod tests {
    use axum::http::{Request, StatusCode};
    use axum::response::IntoResponse;
    use spool_core::standalone::NewStandalone;
    use spool_core::tasks::NewTask;

    use super::*;

    async fn scope_of(state: &AppState, query: &str) -> Result<Scope, StatusCode> {
        let request = Request::builder().uri(format!("/chat{query}")).body(());
        let (mut parts, ()) = request.unwrap().into_parts();
        match ScopeQuery::from_request_parts(&mut parts, state).await {
            Ok(ScopeQuery(scope)) => Ok(scope),
            Err(refused) => Err(refused.into_response().status()),
        }
    }

    #[tokio::test]
    async fn a_route_is_about_the_root_manager_a_task_or_a_standalone_chat() {
        let state = crate::http::test_state().await;
        let new = NewTask {
            title: "export".into(),
            reference: Some("DATA-1".into()),
            ..NewTask::default()
        };
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
        let task = state.tasks.create(new, today).await.unwrap();
        let new = NewStandalone {
            dir: "/work/spool".into(),
            model: None,
        };
        let chat = state.chats.create(new).await.unwrap();

        let scope = |query| scope_of(&state, query);
        assert_eq!(scope("").await, Ok(Scope::Root));
        assert_eq!(scope("?cols=80").await, Ok(Scope::Root));
        assert_eq!(scope("?task=DATA-1").await, Ok(Scope::Task(task.id)));
        assert_eq!(scope("?chat=1").await, Ok(Scope::Standalone(chat.id)));
        assert_eq!(scope("?task=1&chat=1").await, Err(StatusCode::BAD_REQUEST));
        assert_eq!(scope("?chat=spool").await, Err(StatusCode::BAD_REQUEST));
        assert_eq!(scope("?chat=2").await, Err(StatusCode::NOT_FOUND));
        assert_eq!(scope("?task=NOPE").await, Err(StatusCode::NOT_FOUND));

        state.chats.set_closed(chat.id, true).await.unwrap();
        assert_eq!(scope("?chat=1").await, Err(StatusCode::CONFLICT));
    }
}
