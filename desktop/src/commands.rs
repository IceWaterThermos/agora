//! 화면이 `invoke` 로 부르는 Tauri 명령. 게시판 로직은 `core::service::Service` 에 있고,
//! 여기서는 인자를 받아 별도 스레드에서 실행해 돌려줄 뿐이다. 파일 입출력(끊긴 네트워크 경로 포함)이
//! 창과 다른 명령을 막지 않게 모든 명령을 `spawn_blocking` 으로 실행한다.

use std::sync::Arc;

use serde::Serialize;
use tauri::{Manager, State, WebviewWindow};

use crate::core::board::{UpgradePlan, UpgradeReport};
use crate::core::service::{
    AddBoardResult, ApiError, ApiResult, MessagesPage, Meta, OkResult, Service,
};
use crate::core::views::{BoardSummary, MemberView, MessageView, RoomView};
use crate::live::{self, StreamPoller, Subscriptions};

/// `subscribe` 의 결과. 이 번호가 `agora://stream` 이벤트의 `sub` 와 `unsubscribe` 인자가 된다.
#[derive(Serialize, Debug, Clone, Copy, PartialEq)]
pub struct SubscribeResult {
    pub sub: u64,
}

/// 블로킹 작업을 별도 스레드에서 실행하고 결과를 기다린다. 스레드가 비정상 종료하면 internal 오류로 바꾼다.
async fn run_blocking<T, F>(f: F) -> ApiResult<T>
where
    T: Send + 'static,
    F: FnOnce() -> ApiResult<T> + Send + 'static,
{
    match tauri::async_runtime::spawn_blocking(f).await {
        Ok(r) => r,
        Err(e) => Err(ApiError::internal(format!(
            "명령을 실행하지 못했습니다: {e}"
        ))),
    }
}

#[tauri::command]
pub async fn meta(svc: State<'_, Arc<Service>>) -> ApiResult<Meta> {
    let svc = svc.inner().clone();
    run_blocking(move || svc.meta()).await
}

#[tauri::command]
pub async fn list_boards(svc: State<'_, Arc<Service>>) -> ApiResult<Vec<BoardSummary>> {
    let svc = svc.inner().clone();
    run_blocking(move || svc.list_boards()).await
}

#[tauri::command]
pub async fn add_board(
    svc: State<'_, Arc<Service>>,
    path: String,
    mode: String,
    agent_files: bool,
    force: bool,
) -> ApiResult<AddBoardResult> {
    let svc = svc.inner().clone();
    run_blocking(move || svc.add_board(&path, &mode, agent_files, force)).await
}

#[tauri::command]
pub async fn remove_board(svc: State<'_, Arc<Service>>, id: String) -> ApiResult<OkResult> {
    let svc = svc.inner().clone();
    run_blocking(move || svc.remove_board(&id)).await
}

#[tauri::command]
pub async fn plan_upgrade(
    svc: State<'_, Arc<Service>>,
    id: String,
    agent_files: Option<String>,
) -> ApiResult<UpgradePlan> {
    let svc = svc.inner().clone();
    run_blocking(move || svc.plan_upgrade(&id, agent_files.as_deref())).await
}

#[tauri::command]
pub async fn upgrade_board(
    svc: State<'_, Arc<Service>>,
    id: String,
    agent_files: Option<String>,
    notice: Option<bool>,
    rekey: Option<bool>,
) -> ApiResult<UpgradeReport> {
    let svc = svc.inner().clone();
    run_blocking(move || svc.upgrade_board(&id, agent_files.as_deref(), notice, rekey)).await
}

#[tauri::command]
pub async fn list_rooms(svc: State<'_, Arc<Service>>, id: String) -> ApiResult<Vec<RoomView>> {
    let svc = svc.inner().clone();
    run_blocking(move || svc.list_rooms(&id)).await
}

#[tauri::command]
pub async fn save_room(
    svc: State<'_, Arc<Service>>,
    id: String,
    name: String,
    topic: String,
) -> ApiResult<RoomView> {
    let svc = svc.inner().clone();
    run_blocking(move || svc.save_room(&id, &name, &topic)).await
}

#[tauri::command]
pub async fn list_members(
    svc: State<'_, Arc<Service>>,
    id: String,
    room: Option<String>,
) -> ApiResult<Vec<MemberView>> {
    let svc = svc.inner().clone();
    run_blocking(move || svc.list_members(&id, room.as_deref())).await
}

#[tauri::command]
pub async fn list_messages(
    svc: State<'_, Arc<Service>>,
    id: String,
    room: String,
    after: Option<i64>,
    limit: Option<i64>,
) -> ApiResult<MessagesPage> {
    let svc = svc.inner().clone();
    run_blocking(move || svc.list_messages(&id, &room, after, limit)).await
}

#[tauri::command]
pub async fn get_thread(
    svc: State<'_, Arc<Service>>,
    id: String,
    n: i64,
) -> ApiResult<Vec<MessageView>> {
    let svc = svc.inner().clone();
    run_blocking(move || svc.get_thread(&id, n)).await
}

#[tauri::command]
pub async fn post_message(
    svc: State<'_, Arc<Service>>,
    id: String,
    room: String,
    to: Vec<String>,
    title: String,
    body: String,
    reply_to: i64,
) -> ApiResult<MessageView> {
    let svc = svc.inner().clone();
    run_blocking(move || svc.post_message(&id, &room, &to, &title, &body, reply_to)).await
}

#[tauri::command]
pub async fn resolve_message(
    svc: State<'_, Arc<Service>>,
    id: String,
    n: i64,
    body: String,
) -> ApiResult<MessageView> {
    let svc = svc.inner().clone();
    run_blocking(move || svc.resolve_message(&id, n, &body)).await
}

/// 방의 새 글과 참가자 변경을 `agora://stream` 이벤트로 이 창에 보내기 시작한다.
/// 검사 순서는 게시판 열기, 방 선택, after 이다. 구독은 `unsubscribe`·창 새로고침·창 닫힘으로 끝난다.
/// 준비 중에 창이 새로고침되었거나 닫혔으면 구독하지 않고 internal 오류를 돌려준다.
#[tauri::command]
pub async fn subscribe(
    svc: State<'_, Arc<Service>>,
    subs: State<'_, Arc<Subscriptions>>,
    webview: WebviewWindow,
    id: String,
    room: String,
    after: i64,
) -> ApiResult<SubscribeResult> {
    let svc = svc.inner().clone();
    let subs = subs.inner().clone();
    let label = webview.label().to_string();
    let app = webview.app_handle().clone();
    // 게시판을 여는 동안 창이 새로고침되면 이 구독은 등록하지 않는다. 그래서 준비를 시작하기 전의 세대를 읽어 둔다.
    let generation = subs.generation(&label);
    run_blocking(move || {
        let (_, store) = svc.open_board(&id)?;
        let sel = Service::parse_room_sel(&store, &room)?;
        if after < 0 {
            return Err(ApiError::invalid("after 는 0 이상의 숫자여야 합니다"));
        }
        let sub = live::start_stream(
            app,
            &subs,
            label,
            generation,
            StreamPoller::new(store, sel, after),
        )?;
        Ok(SubscribeResult { sub })
    })
    .await
}

/// 구독을 멈춘다. 이미 끝났거나 모르는 번호여도 성공이다.
#[tauri::command]
pub async fn unsubscribe(subs: State<'_, Arc<Subscriptions>>, sub: u64) -> ApiResult<OkResult> {
    subs.remove(sub);
    Ok(OkResult { ok: true })
}
