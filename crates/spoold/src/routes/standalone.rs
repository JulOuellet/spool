use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, patch, put};
use axum::{Json, Router};
use spool_api::standalone::{CreateStandalone, RenameStandalone, SetClosed, StandaloneView};
use spool_core::chat::Scope;
use spool_core::standalone::{self as core, NewStandalone, StandaloneId, StandaloneService};

use super::tasks::check_dir;
use crate::error::ApiError;
use crate::http::AppState;

// The standalone chats themselves. Talking to one goes through the chat routes, with
// `?chat=<id>`.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/chats", get(list).post(create))
        .route("/chats/{id}", patch(rename).delete(remove))
        .route("/chats/{id}/closed", put(set_closed))
}

async fn list(
    State(chats): State<StandaloneService>,
) -> Result<Json<Vec<StandaloneView>>, ApiError> {
    let chats = chats.list().await?;
    Ok(Json(chats.into_iter().map(view).collect()))
}

// Nothing is started: Claude Code is, in the folder, when the chat is first written to.
async fn create(
    State(chats): State<StandaloneService>,
    Json(body): Json<CreateStandalone>,
) -> Result<(StatusCode, Json<StandaloneView>), ApiError> {
    check_dir(Some(&body.dir))?;
    let new = NewStandalone {
        dir: body.dir,
        model: body.model,
    };
    let created = chats.create(new).await?;
    Ok((StatusCode::CREATED, Json(view(created))))
}

async fn rename(
    State(chats): State<StandaloneService>,
    Path(id): Path<i64>,
    Json(body): Json<RenameStandalone>,
) -> Result<Json<StandaloneView>, ApiError> {
    let renamed = chats.rename(StandaloneId(id), &body.name).await?;
    Ok(Json(view(renamed)))
}

async fn set_closed(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<SetClosed>,
) -> Result<Json<StandaloneView>, ApiError> {
    let id = StandaloneId(id);
    // Marked first, so that nothing starts it again while it is being stopped.
    let chat = state.chats.set_closed(id, body.closed).await?;
    if body.closed {
        stop(&state, id).await;
    }
    Ok(Json(view(chat)))
}

async fn remove(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let id = StandaloneId(id);
    state.chats.delete(id).await?;
    stop(&state, id).await;
    Ok(StatusCode::NO_CONTENT)
}

// Ends the chat's Claude Code and its shell.
async fn stop(state: &AppState, id: StandaloneId) {
    state.managers.stop(Scope::Standalone(id)).await;
    state.terminals.close(Scope::Standalone(id));
}

fn view(chat: core::StandaloneChat) -> StandaloneView {
    StandaloneView {
        id: chat.id.0,
        name: chat.name,
        dir: chat.dir,
        created_at: chat.created_at,
        closed_at: chat.closed_at,
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use axum::response::IntoResponse;
    use spool_core::requests::{NewRequest, Place, Raiser};

    use super::*;

    fn new_folder() -> std::path::PathBuf {
        let folder = std::env::temp_dir().join(format!("spool-test-chat-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(folder.join("spool")).unwrap();
        folder.join("spool")
    }

    async fn created(state: &AppState, dir: &str) -> Result<StandaloneView, StatusCode> {
        let body = CreateStandalone {
            dir: dir.to_owned(),
            model: None,
        };
        match create(State(state.chats.clone()), Json(body)).await {
            Ok((_, Json(chat))) => Ok(chat),
            Err(refused) => Err(refused.into_response().status()),
        }
    }

    #[tokio::test]
    async fn a_chat_needs_an_existing_folder_and_is_named_after_it() {
        let state = crate::http::test_state().await;
        let folder = new_folder();
        let dir = folder.to_string_lossy();

        let first = created(&state, &dir).await.unwrap();
        let second = created(&state, &dir).await.unwrap();

        assert_eq!(
            (first.name.as_str(), second.name.as_str()),
            ("spool", "spool 2")
        );
        assert_eq!(first.dir, dir);
        let refused = Err(StatusCode::BAD_REQUEST);
        assert_eq!(
            created(&state, "/spool-test/no/such/folder")
                .await
                .map(|_| ()),
            refused
        );
        assert_eq!(created(&state, "relative/path").await.map(|_| ()), refused);
        assert_eq!(created(&state, "  ").await.map(|_| ()), refused);
        let Json(listed) = list(State(state.chats.clone())).await.ok().unwrap();
        assert_eq!(listed.len(), 2);
    }

    #[tokio::test]
    async fn closing_a_chat_stops_it_and_deleting_it_removes_what_it_asked() {
        let state = crate::http::test_state().await;
        let chat = created(&state, &new_folder().to_string_lossy())
            .await
            .unwrap();
        let scope = Scope::Standalone(StandaloneId(chat.id));
        {
            let running = state.managers.get(scope).await.unwrap();
            running.say("a long subagent".into()).await.unwrap();
            for _ in 0..200 {
                if !running.view().await.unwrap().subagents.is_empty() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
        state.terminals.open(scope, None).await.unwrap();
        let busy = state.managers.statuses().await.unwrap();
        assert!(busy[0].busy && busy[0].chat_id == Some(chat.id));
        let new = NewRequest {
            body: "which branch?".into(),
            raised_by: Raiser::Manager(scope),
            task: None,
            item: None,
            place: Place::End,
        };
        state.requests.raise(new).await.unwrap();

        let closed = set_closed(
            State(state.clone()),
            Path(chat.id),
            Json(SetClosed { closed: true }),
        );
        let Json(closed) = closed.await.ok().unwrap();
        assert!(closed.closed_at.is_some());
        assert!(state.managers.statuses().await.unwrap().is_empty());
        assert!(state.terminals.open(scope, None).await.is_err());
        // What it asked stays in the queue: handling it reopens the chat.
        assert_eq!(state.requests.list().await.unwrap().len(), 1);

        let reopened = set_closed(
            State(state.clone()),
            Path(chat.id),
            Json(SetClosed { closed: false }),
        );
        let Json(reopened) = reopened.await.ok().unwrap();
        assert_eq!(reopened.closed_at, None);
        let view = state
            .managers
            .get(scope)
            .await
            .unwrap()
            .view()
            .await
            .unwrap();
        assert_eq!(view.messages[0].body, "a long subagent");
        assert!(!view.busy);

        let removed = remove(State(state.clone()), Path(chat.id)).await;
        assert_eq!(removed.ok(), Some(StatusCode::NO_CONTENT));
        assert!(state.chats.list().await.unwrap().is_empty());
        assert!(state.requests.list().await.unwrap().is_empty());
        assert!(state.managers.statuses().await.unwrap().is_empty());
        let again = remove(State(state.clone()), Path(chat.id)).await;
        assert_eq!(
            again.err().map(|err| err.into_response().status()),
            Some(StatusCode::NOT_FOUND)
        );
    }
}
