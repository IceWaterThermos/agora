//! 화면이 부르는 게시판 기능. 전송 계층(HTTP) 없이 인자를 받아 JSON 으로 직렬화할 값을 돌려준다.
//! 오류는 `ApiError` 로 돌려주며 code 는 화면이 오류 종류를 가르는 데 쓴다.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use ed25519_dalek::SigningKey;
use serde::Serialize;

use crate::core::assets;
use crate::core::board::{
    self, board_user_key, ensure_board_user_key, InitOptions, InitReport, UpgradeOptions,
    UpgradePlan, UpgradeReport, AGENT_FILES_ALL, AGENT_FILES_EXISTING, AGENT_FILES_NONE,
    LATEST_FORMAT,
};
use crate::core::fsutil::{is_dir, now_rfc3339};
use crate::core::paths::{normalize_board_path, strip_verbatim};
use crate::core::registry::{
    find_board, load_registry, register_board, unregister_board, RegistryEntry,
};
use crate::core::sign::{load_user_key, public_key_string};
use crate::core::store::{
    build_index, parse_room_name, room_of, Message, Room, Store, BOARD_DIR_NAME, KIND_DIRECTIVE,
    KIND_RESOLVE, ROOM_ALL, SYSTEM_ID, USER_ID,
};
use crate::core::views::{
    self, check_user_key, match_room, member_views, normalize_recipients, room_views, BoardSummary,
    MemberView, MessageView, RoomView, ViewCtx,
};

/// 글 본문·해결 요약 상한(문자 수).
const MAX_BODY_RUNES: usize = 20000;
/// 글 제목 상한(문자 수).
const MAX_TITLE_RUNES: usize = 200;
/// 방 주제 상한(문자 수).
const MAX_TOPIC_RUNES: usize = 200;
/// 글 목록 한 번에 돌려주는 기본 개수와 상한.
const DEFAULT_LIMIT: i64 = 200;
const MAX_LIMIT: i64 = 1000;

/// 화면이 받는 오류. `code` 는 "invalid"(잘못된 요청) | "not_found" | "conflict" | "internal" 이다.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct ApiError {
    pub code: &'static str,
    pub message: String,
}

impl ApiError {
    pub fn invalid(m: impl Into<String>) -> Self {
        ApiError {
            code: "invalid",
            message: m.into(),
        }
    }

    pub fn not_found(m: impl Into<String>) -> Self {
        ApiError {
            code: "not_found",
            message: m.into(),
        }
    }

    pub fn conflict(m: impl Into<String>) -> Self {
        ApiError {
            code: "conflict",
            message: m.into(),
        }
    }

    pub fn internal(m: impl Into<String>) -> Self {
        ApiError {
            code: "internal",
            message: m.into(),
        }
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ApiError {}

pub type ApiResult<T> = Result<T, ApiError>;

/// 앱 정보. 화면의 `meta` 와 같은 필드다.
#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Meta {
    pub version: String,
    pub latest_format: i64,
    pub user_key: String,
    pub cli_path: Option<String>,
}

#[derive(Serialize, Debug)]
pub struct AddBoardResult {
    pub board: BoardSummary,
    pub report: InitReport,
}

/// 항상 `ok: true` 이다.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct OkResult {
    pub ok: bool,
}

#[derive(Serialize, Debug, Clone)]
pub struct MessagesPage {
    pub messages: Vec<MessageView>,
    /// 빠짐없이 확인한 마지막 글 번호.
    pub last: i64,
}

/// 게시판 기능 모음. 설정 디렉터리(게시판 목록·서명 키)와 안내 블록에 넣을 CLI 경로를 가진다.
pub struct Service {
    pub config_dir: PathBuf,
    /// 안내 블록의 경로 줄에 쓰는 Go CLI 실행 파일 경로. 찾지 못했으면 None.
    pub cli_path: Option<String>,
    /// 게시판 목록을 고치는 작업(등록·제거)을 한 번에 하나만 하게 한다.
    reg_lock: Mutex<()>,
    /// 처음 성공한 서명 키. 실패는 저장하지 않아 다음 호출에서 다시 시도한다.
    key: Mutex<Option<SigningKey>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    // 다른 스레드가 잠금을 쥔 채 죽어도 보호 대상(빈 값·키 캐시)은 일관되므로 그대로 쓴다.
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// 지침 파일 처리 방식을 확인한다. 비었으면 existing 이다.
fn agent_mode(raw: Option<&str>) -> ApiResult<&'static str> {
    match raw.unwrap_or("") {
        "" | AGENT_FILES_EXISTING => Ok(AGENT_FILES_EXISTING),
        AGENT_FILES_ALL => Ok(AGENT_FILES_ALL),
        AGENT_FILES_NONE => Ok(AGENT_FILES_NONE),
        _ => Err(ApiError::invalid(
            "agentFiles 는 \"existing\", \"all\", \"none\" 중 하나여야 합니다",
        )),
    }
}

impl Service {
    pub fn new(config_dir: PathBuf, cli_path: Option<String>) -> Service {
        Service {
            config_dir,
            cli_path,
            reg_lock: Mutex::new(()),
            key: Mutex::new(None),
        }
    }

    /// 이 PC 의 사용자 서명 키. 없으면 만든다. 처음 성공한 값을 기억한다.
    pub fn signing_key(&self) -> ApiResult<SigningKey> {
        let mut cached = lock(&self.key);
        if let Some(k) = cached.as_ref() {
            return Ok(k.clone());
        }
        let k = load_user_key(&self.config_dir, true)
            .map_err(|e| ApiError::internal(format!("사용자 서명 키를 읽지 못했습니다: {e}")))?;
        *cached = Some(k.clone());
        Ok(k)
    }

    /// 서명 키의 공개키 문자열(board.json 의 user_key 와 같은 형식).
    fn my_pub(&self) -> ApiResult<String> {
        Ok(public_key_string(&self.signing_key()?))
    }

    pub fn meta(&self) -> ApiResult<Meta> {
        Ok(Meta {
            version: assets::version().to_string(),
            latest_format: LATEST_FORMAT,
            user_key: self.my_pub()?,
            cli_path: self.cli_path.clone(),
        })
    }

    /// 등록된 게시판의 요약 목록. 게시판마다 스레드로 나누어 계산해, 끊긴 네트워크 경로의 게시판 하나가
    /// 다른 게시판의 계산을 순차로 막지 않게 한다. 순서는 목록 순서다.
    pub fn list_boards(&self) -> ApiResult<Vec<BoardSummary>> {
        let reg = load_registry(&self.config_dir)
            .map_err(|e| ApiError::internal(format!("게시판 목록을 읽지 못했습니다: {e}")))?;
        let my_pub = self.my_pub()?;
        let my_pub: &str = &my_pub;
        let config_dir: &Path = &self.config_dir;
        let exe = self.cli_path.as_deref();
        let out = std::thread::scope(|sc| {
            let handles: Vec<_> = reg
                .boards
                .iter()
                .map(|e| sc.spawn(move || views::summary(config_dir, e, my_pub, exe)))
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|p| std::panic::resume_unwind(p)))
                .collect::<Vec<_>>()
        });
        Ok(out)
    }

    /// 게시판을 새로 만들어(`init`) 또는 있는 것을(`register`) 목록에 등록한다.
    pub fn add_board(
        &self,
        path: &str,
        mode: &str,
        agent_files: bool,
        force: bool,
    ) -> ApiResult<AddBoardResult> {
        let path = path.trim();
        if path.is_empty() {
            return Err(ApiError::invalid("경로가 필요합니다"));
        }
        if !Path::new(path).is_absolute() {
            return Err(ApiError::invalid("절대 경로를 입력하세요"));
        }
        let base =
            normalize_board_path(Path::new(path)).map_err(|e| ApiError::invalid(e.to_string()))?;
        let my_pub = self.my_pub()?;

        let report = match mode {
            "init" => {
                if !is_dir(&base) {
                    return Err(ApiError::invalid(format!(
                        "디렉터리가 없습니다: {}",
                        base.display()
                    )));
                }
                let opt = InitOptions {
                    agent_files,
                    force,
                    exe: self.cli_path.clone(),
                };
                board::init_board(&self.config_dir, &base, &opt)
                    .map_err(|e| ApiError::internal(format!("게시판을 만들지 못했습니다: {e}")))?
            }
            "register" => {
                let root = base.join(BOARD_DIR_NAME);
                if !is_dir(&root) {
                    return Err(ApiError::invalid(
                        "게시판(.agora)이 없습니다. '새로 만들기'를 고르세요",
                    ));
                }
                ensure_board_user_key(&self.config_dir, &root).map_err(|e| {
                    ApiError::internal(format!("사용자 서명 공개키를 기록하지 못했습니다: {e}"))
                })?;
                InitReport {
                    created: false,
                    protocol: "변경 없음".to_string(),
                    agent_files: Vec::new(),
                    backup: String::new(),
                    root,
                    from_format: 0,
                    needs_upgrade: false,
                    warnings: Vec::new(),
                }
            }
            _ => {
                return Err(ApiError::invalid(
                    "mode 는 \"init\" 또는 \"register\" 여야 합니다",
                ));
            }
        };

        let entry = {
            let _guard = lock(&self.reg_lock);
            register_board(&self.config_dir, &base)
                .map_err(|e| ApiError::internal(format!("게시판 목록에 등록하지 못했습니다: {e}")))?
                .0
        };
        let board = views::summary(&self.config_dir, &entry, &my_pub, self.cli_path.as_deref());
        Ok(AddBoardResult { board, report })
    }

    /// 목록에서만 뺀다(`.agora` 는 그대로).
    pub fn remove_board(&self, id: &str) -> ApiResult<OkResult> {
        let removed = {
            let _guard = lock(&self.reg_lock);
            unregister_board(&self.config_dir, id)
                .map_err(|e| ApiError::internal(format!("게시판 목록을 고치지 못했습니다: {e}")))?
        };
        if !removed {
            return Err(ApiError::not_found("등록된 게시판이 아닙니다"));
        }
        Ok(OkResult { ok: true })
    }

    /// 등록된 게시판과 그 저장소를 찾는다. 목록에 없거나 `.agora` 가 없으면 not_found 이다.
    pub fn open_board(&self, id: &str) -> ApiResult<(RegistryEntry, Store)> {
        let entry = find_board(&self.config_dir, id)
            .map_err(|e| ApiError::internal(format!("게시판 목록을 읽지 못했습니다: {e}")))?
            .ok_or_else(|| ApiError::not_found("등록된 게시판이 아닙니다"))?;
        let root = Path::new(&entry.path).join(BOARD_DIR_NAME);
        if !is_dir(&root) {
            return Err(ApiError::not_found(format!(
                "게시판 디렉터리(.agora)가 없습니다: {}",
                entry.path
            )));
        }
        Ok((entry, Store::new(root)))
    }

    /// 패치가 무엇을 바꾸는지 미리 본다. 파일은 바꾸지 않는다.
    pub fn plan_upgrade(&self, id: &str, agent_files: Option<&str>) -> ApiResult<UpgradePlan> {
        let (entry, _) = self.open_board(id)?;
        let mode = agent_mode(agent_files)?;
        let opt = UpgradeOptions {
            agent_files: mode.to_string(),
            notice: true,
            rekey: false,
            exe: self.cli_path.clone(),
        };
        board::plan_upgrade(&self.config_dir, Path::new(&entry.path), &opt)
            .map_err(|e| ApiError::internal(e.to_string()))
    }

    /// 게시판을 최신 형식으로 패치한다. `notice` 기본 true, `rekey` 기본 false.
    pub fn upgrade_board(
        &self,
        id: &str,
        agent_files: Option<&str>,
        notice: Option<bool>,
        rekey: Option<bool>,
    ) -> ApiResult<UpgradeReport> {
        let (entry, _) = self.open_board(id)?;
        let mode = agent_mode(agent_files)?;
        let opt = UpgradeOptions {
            agent_files: mode.to_string(),
            notice: notice.unwrap_or(true),
            rekey: rekey.unwrap_or(false),
            exe: self.cli_path.clone(),
        };
        board::upgrade_board(&self.config_dir, Path::new(&entry.path), &opt)
            .map_err(|e| ApiError::internal(format!("게시판을 패치하지 못했습니다: {e}")))
    }

    pub fn list_rooms(&self, id: &str) -> ApiResult<Vec<RoomView>> {
        let (_, s) = self.open_board(id)?;
        room_views_or_err(&s)
    }

    /// 방을 만든다. 이미 있는 방은 새 주제가 비어 있지 않고 다를 때만 주제를 바꾼다.
    pub fn save_room(&self, id: &str, name: &str, topic: &str) -> ApiResult<RoomView> {
        let (_, s) = self.open_board(id)?;
        let name = parse_room_name(name, false).map_err(ApiError::invalid)?;
        let topic = topic.trim();
        if topic.chars().count() > MAX_TOPIC_RUNES {
            return Err(ApiError::invalid(format!(
                "방 주제는 {MAX_TOPIC_RUNES}자 이내로 쓰세요"
            )));
        }
        if s.room_exists(&name) {
            if !topic.is_empty() {
                let mut room = s
                    .load_room(&name)
                    .map_err(|e| ApiError::internal(format!("방 정보를 읽지 못했습니다: {e}")))?;
                if room.topic != topic {
                    room.topic = topic.to_string();
                    s.save_room(&room).map_err(|e| {
                        ApiError::internal(format!("방 정보를 저장하지 못했습니다: {e}"))
                    })?;
                }
            }
        } else {
            if topic.is_empty() {
                return Err(ApiError::invalid("새 방에는 주제가 필요합니다"));
            }
            let room = Room {
                name: name.clone(),
                topic: topic.to_string(),
                created: now_rfc3339(),
                created_by: USER_ID.to_string(),
            };
            s.save_room(&room)
                .map_err(|e| ApiError::internal(format!("방을 만들지 못했습니다: {e}")))?;
        }
        room_views_or_err(&s)?
            .into_iter()
            .find(|v| v.name == name)
            .ok_or_else(|| ApiError::internal(format!("저장한 방을 찾지 못했습니다: {name}")))
    }

    /// 참가자 목록. `room` 이 None·빈 값·`*` 이면 전체, 아니면 그 방을 보는 참가자만.
    pub fn list_members(&self, id: &str, room: Option<&str>) -> ApiResult<Vec<MemberView>> {
        let (_, s) = self.open_board(id)?;
        let sel = Service::parse_room_sel(&s, room.unwrap_or(""))?;
        member_views(&s, &sel)
            .map_err(|e| ApiError::internal(format!("참가자 목록을 읽지 못했습니다: {e}")))
    }

    /// 글 목록. `room` 은 방 이름 또는 `*`(전체)이고, after 보다 큰 번호 중 뒤쪽 limit 개를 돌려준다.
    pub fn list_messages(
        &self,
        id: &str,
        room: &str,
        after: Option<i64>,
        limit: Option<i64>,
    ) -> ApiResult<MessagesPage> {
        let (_, s) = self.open_board(id)?;
        let sel = Service::parse_room_sel(&s, room)?;
        let after = match after {
            None => 0,
            Some(n) if n >= 0 => n,
            Some(_) => return Err(ApiError::invalid("after 는 0 이상의 숫자여야 합니다")),
        };
        let limit = match limit {
            None => DEFAULT_LIMIT,
            Some(n) if (1..=MAX_LIMIT).contains(&n) => n,
            Some(_) => {
                return Err(ApiError::invalid("limit 는 1~1000 사이의 숫자여야 합니다"));
            }
        };
        let (all, safe) = s
            .scan(0)
            .map_err(|e| ApiError::internal(format!("글을 읽지 못했습니다: {e}")))?;
        let picked: Vec<&Message> = all
            .iter()
            .filter(|m| m.id > after && match_room(m, &sel))
            .collect();
        let start = picked.len().saturating_sub(limit as usize);
        let vc = ViewCtx::new(&all, &board_user_key(&s.root));
        Ok(MessagesPage {
            messages: picked[start..].iter().map(|m| vc.view(m)).collect(),
            last: safe,
        })
    }

    /// 글 `n` 이 속한 스레드 전체(시작 글과 답글).
    pub fn get_thread(&self, id: &str, n: i64) -> ApiResult<Vec<MessageView>> {
        let (_, s) = self.open_board(id)?;
        if n <= 0 {
            return Err(ApiError::invalid(format!(
                "글 번호가 올바르지 않습니다: {n}"
            )));
        }
        let (all, _) = s
            .scan(0)
            .map_err(|e| ApiError::internal(format!("글을 읽지 못했습니다: {e}")))?;
        let Some(target) = all.iter().find(|m| m.id == n) else {
            return Err(ApiError::not_found(format!("글 #{n} 이 없습니다")));
        };
        let vc = ViewCtx::new(&all, &board_user_key(&s.root));
        Ok(all
            .iter()
            .filter(|m| m.thread == target.thread)
            .map(|m| vc.view(m))
            .collect())
    }

    /// 사용자 지시(directive)를 이 PC 의 키로 서명해 올린다. `reply_to` 가 0 이면 새 글(방 필수),
    /// 아니면 그 글의 답글(방·스레드는 원글을 따르고, 받는 사람이 비면 원글 작성자에게. 단 user·agora 글이면 비움).
    pub fn post_message(
        &self,
        id: &str,
        room: &str,
        to: &[String],
        title: &str,
        body: &str,
        reply_to: i64,
    ) -> ApiResult<MessageView> {
        let (_, s) = self.open_board(id)?;
        let key = self.signing_key()?;
        if let Some(msg) = check_user_key(&s.root, &public_key_string(&key)) {
            return Err(ApiError::conflict(msg));
        }
        let body = body.trim();
        let title = title.trim();
        if body.is_empty() {
            return Err(ApiError::invalid("본문이 필요합니다"));
        }
        if body.chars().count() > MAX_BODY_RUNES {
            return Err(ApiError::invalid(format!(
                "본문은 {MAX_BODY_RUNES}자 이내로 쓰세요"
            )));
        }
        if title.chars().count() > MAX_TITLE_RUNES {
            return Err(ApiError::invalid(format!(
                "제목은 {MAX_TITLE_RUNES}자 이내로 쓰세요"
            )));
        }
        if reply_to < 0 {
            return Err(ApiError::invalid("replyTo 가 올바르지 않습니다"));
        }
        let to = normalize_recipients(&s, to).map_err(ApiError::invalid)?;

        let mut m = Message {
            to,
            kind: KIND_DIRECTIVE.to_string(),
            title: title.to_string(),
            body: body.to_string(),
            ..Default::default()
        };
        if reply_to == 0 {
            if room.trim().is_empty() {
                return Err(ApiError::invalid("방을 지정하세요"));
            }
            let room = parse_room_name(room, true).map_err(ApiError::invalid)?;
            if room != ROOM_ALL && !s.room_exists(&room) {
                return Err(ApiError::not_found(format!(
                    "방을 찾을 수 없습니다: {room}"
                )));
            }
            m.room = room;
        } else {
            let parent = s.load_message(reply_to).map_err(|e| {
                if e.kind() == io::ErrorKind::NotFound {
                    ApiError::not_found(format!("글 #{reply_to} 이 없습니다"))
                } else {
                    ApiError::internal(format!("원글을 읽지 못했습니다: {e}"))
                }
            })?;
            m.room = room_of(&parent).to_string();
            m.thread = parent.thread;
            m.reply_to = parent.id;
            if m.to.is_empty() && parent.from != USER_ID && parent.from != SYSTEM_ID {
                m.to = vec![parent.from.clone()];
            }
        }
        s.add_message_signed(&mut m, &key)
            .map_err(|e| ApiError::internal(format!("글을 저장하지 못했습니다: {e}")))?;
        Ok(ViewCtx::new(&[], &board_user_key(&s.root)).view(&m))
    }

    /// 글 `n` 을 해결 처리한다(이 PC 의 키로 서명한 resolve 글). 이미 해결된 글은 conflict 이다.
    pub fn resolve_message(&self, id: &str, n: i64, body: &str) -> ApiResult<MessageView> {
        let (_, s) = self.open_board(id)?;
        if n <= 0 {
            return Err(ApiError::invalid(format!(
                "글 번호가 올바르지 않습니다: {n}"
            )));
        }
        let key = self.signing_key()?;
        if let Some(msg) = check_user_key(&s.root, &public_key_string(&key)) {
            return Err(ApiError::conflict(msg));
        }
        let body = body.trim();
        if body.chars().count() > MAX_BODY_RUNES {
            return Err(ApiError::invalid(format!(
                "본문은 {MAX_BODY_RUNES}자 이내로 쓰세요"
            )));
        }
        let target = s.load_message(n).map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                ApiError::not_found(format!("글 #{n} 이 없습니다"))
            } else {
                ApiError::internal(format!("글을 읽지 못했습니다: {e}"))
            }
        })?;
        let (all, _) = s
            .scan(0)
            .map_err(|e| ApiError::internal(format!("글을 읽지 못했습니다: {e}")))?;
        if build_index(&all).resolved.contains_key(&n) {
            return Err(ApiError::conflict(format!(
                "이미 해결 처리된 글입니다(#{n})"
            )));
        }
        let mut m = Message {
            room: room_of(&target).to_string(),
            kind: KIND_RESOLVE.to_string(),
            reply_to: n,
            thread: target.thread,
            body: body.to_string(),
            ..Default::default()
        };
        s.add_message_signed(&mut m, &key)
            .map_err(|e| ApiError::internal(format!("글을 저장하지 못했습니다: {e}")))?;
        Ok(ViewCtx::new(&[], &board_user_key(&s.root)).view(&m))
    }

    /// 방 선택 값을 해석한다. 비었거나 `*` 이면 빈 문자열(전체)이고, 방 이름은 정리해 돌려준다.
    /// 형식이 틀리면 invalid, 없는 방이면 not_found 이다. 실시간 구독도 이것을 쓴다.
    pub fn parse_room_sel(s: &Store, raw: &str) -> ApiResult<String> {
        let raw = raw.trim();
        if raw.is_empty() || raw == "*" {
            return Ok(String::new());
        }
        let name = parse_room_name(raw, true).map_err(ApiError::invalid)?;
        if name != ROOM_ALL && !s.room_exists(&name) {
            return Err(ApiError::not_found(format!(
                "방을 찾을 수 없습니다: {name}"
            )));
        }
        Ok(name)
    }
}

fn room_views_or_err(s: &Store) -> ApiResult<Vec<RoomView>> {
    room_views(s).map_err(|e| ApiError::internal(format!("방 목록을 읽지 못했습니다: {e}")))
}

/// 앱 실행 파일 옆의 Go CLI(`agora`/`agora.exe`) 절대 경로. 파일이 없으면 None 이다.
pub fn find_cli_path() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let name = if cfg!(windows) { "agora.exe" } else { "agora" };
    let cli = exe.parent()?.join(name);
    if !cli.is_file() {
        return None;
    }
    Some(strip_verbatim(&cli).to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::board::{read_board_info, write_board_info};
    use crate::core::paths::board_id;
    use crate::core::sign::{user_public_key, verify_message};
    use crate::core::store::{Member, KIND_ANSWER, KIND_NOTE};
    use std::fmt::Debug;
    use std::fs;

    /// 오류 code 와 메시지 일부를 확인한다.
    fn want<T: Debug>(r: ApiResult<T>, code: &str, sub: &str) {
        let e = r.expect_err("오류여야 함");
        assert_eq!(e.code, code, "{e:?}");
        assert!(
            e.message.contains(sub),
            "메시지에 {sub:?} 가 있어야 함: {e:?}"
        );
    }

    fn path_str(p: &Path) -> &str {
        p.to_str().unwrap()
    }

    /// 임시 설정 디렉터리와 그 위의 서비스.
    struct Env {
        _tmp: tempfile::TempDir,
        svc: Service,
    }

    impl Env {
        fn new() -> Env {
            let tmp = tempfile::tempdir().unwrap();
            let svc = Service::new(tmp.path().join("cfg"), None);
            Env { _tmp: tmp, svc }
        }

        fn my_pub(&self) -> String {
            self.svc.my_pub().unwrap()
        }

        /// 새 디렉터리에 게시판을 만들어 등록하고 (프로젝트 디렉터리, 게시판 ID) 를 돌려준다.
        fn board(&self) -> (tempfile::TempDir, String) {
            let dir = tempfile::tempdir().unwrap();
            let r = self
                .svc
                .add_board(path_str(dir.path()), "init", false, false)
                .unwrap();
            (dir, r.board.id)
        }

        fn store(&self, id: &str) -> Store {
            self.svc.open_board(id).unwrap().1
        }

        fn post(&self, id: &str, room: &str, body: &str) -> MessageView {
            self.svc.post_message(id, room, &[], "", body, 0).unwrap()
        }
    }

    fn join(s: &Store, model: &str, session: &str, rooms: &[&str]) -> String {
        let id = format!("{model}@{session}");
        s.save_member(&Member {
            id: id.clone(),
            model: model.to_string(),
            session: session.to_string(),
            rooms: rooms.iter().map(|r| r.to_string()).collect(),
            joined: now_rfc3339(),
            last_seen: now_rfc3339(),
            state: "active".to_string(),
            ..Default::default()
        })
        .unwrap();
        id
    }

    fn ids(msgs: &[MessageView]) -> Vec<i64> {
        msgs.iter().map(|m| m.id).collect()
    }

    fn repeat(c: char, n: usize) -> String {
        c.to_string().repeat(n)
    }

    #[test]
    fn meta_필드와_cli_경로() {
        let env = Env::new();
        let m = env.svc.meta().unwrap();
        assert_eq!(m.version, assets::version());
        assert_eq!(m.latest_format, 3);
        assert_eq!(
            m.user_key,
            user_public_key(&env.svc.config_dir, false).unwrap()
        );
        assert_eq!(m.cli_path, None);
        let j = serde_json::to_value(&m).unwrap();
        assert!(j["cliPath"].is_null());
        assert_eq!(j["latestFormat"], 3);
        assert_eq!(j["userKey"], m.user_key);

        let svc = Service::new(
            env.svc.config_dir.clone(),
            Some("C:\\x\\agora.exe".to_string()),
        );
        let m2 = svc.meta().unwrap();
        assert_eq!(m2.cli_path.as_deref(), Some("C:\\x\\agora.exe"));
        assert_eq!(m2.user_key, m.user_key, "같은 설정 디렉터리는 같은 키");
    }

    #[test]
    fn signing_key_캐시와_실패() {
        let env = Env::new();
        let k1 = env.svc.signing_key().unwrap();
        fs::remove_file(env.svc.config_dir.join("user_ed25519.key")).unwrap();
        let k2 = env.svc.signing_key().unwrap();
        assert_eq!(k1.to_bytes(), k2.to_bytes(), "처음 성공한 키를 기억함");

        // 설정 디렉터리를 만들 수 없으면 internal.
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("file.txt");
        fs::write(&file, "x").unwrap();
        let bad = Service::new(file.join("cfg"), None);
        want(
            bad.signing_key(),
            "internal",
            "사용자 서명 키를 읽지 못했습니다",
        );
        want(bad.meta(), "internal", "사용자 서명 키를 읽지 못했습니다");
    }

    #[test]
    fn add_board_잘못된_인자() {
        let env = Env::new();
        let dir = tempfile::tempdir().unwrap();
        let p = path_str(dir.path());
        want(
            env.svc.add_board("", "init", false, false),
            "invalid",
            "경로가 필요합니다",
        );
        want(
            env.svc.add_board("  \t ", "init", false, false),
            "invalid",
            "경로가 필요합니다",
        );
        want(
            env.svc.add_board("rel/dir", "init", false, false),
            "invalid",
            "절대 경로를 입력하세요",
        );
        let nope = dir.path().join("nope");
        want(
            env.svc.add_board(path_str(&nope), "init", false, false),
            "invalid",
            "디렉터리가 없습니다",
        );
        want(
            env.svc.add_board(p, "register", false, false),
            "invalid",
            "게시판(.agora)이 없습니다. '새로 만들기'를 고르세요",
        );
        want(
            env.svc.add_board(p, "x", false, false),
            "invalid",
            "mode 는 \"init\" 또는 \"register\" 여야 합니다",
        );
        assert!(
            env.svc.list_boards().unwrap().is_empty(),
            "실패한 요청은 등록하지 않음"
        );
    }

    #[test]
    fn add_board_init_요약과_중복_등록() {
        let env = Env::new();
        let dir = tempfile::tempdir().unwrap();
        let p = path_str(dir.path());
        let r = env.svc.add_board(p, "init", true, false).unwrap();
        assert!(r.report.created);
        assert_eq!(r.report.protocol, "작성");
        assert_eq!(r.report.agent_files.len(), 3);
        assert!(
            dir.path().join("CLAUDE.md").is_file(),
            "agent_files 이면 지침 파일을 만듦"
        );
        let b = &r.board;
        assert_eq!(b.id, board_id(p));
        assert!(b.exists && b.can_direct);
        assert_eq!(b.format, 3);
        assert_eq!(b.latest_format, 3);
        assert!(!b.needs_upgrade && !b.key_mismatch);
        assert_eq!(b.rooms, 1);
        assert!(b.upgrade_reasons.is_empty());
        assert!(b.last_activity.is_none());
        let j = serde_json::to_value(b).unwrap();
        assert_eq!(j["upgradeReasons"], serde_json::json!([]));
        assert!(j["lastActivity"].is_null());
        assert_eq!(j["canDirect"], true);

        let want_path = normalize_board_path(dir.path()).unwrap();
        let list = env.svc.list_boards().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, b.id);
        assert_eq!(list[0].path, want_path.to_string_lossy());

        // .agora 경로나(Windows 는) 다른 대소문자로 다시 등록해도 같은 ID 이고 목록은 하나다.
        let mut variants = vec![dir.path().join(".agora").to_string_lossy().into_owned()];
        if cfg!(windows) {
            variants.push(p.to_uppercase());
            variants.push(p.to_lowercase());
        }
        for v in variants {
            let r2 = env.svc.add_board(&v, "register", false, false).unwrap();
            assert_eq!(r2.board.id, b.id, "{v}");
            assert!(!r2.report.created);
            assert_eq!(r2.report.protocol, "변경 없음");
            assert!(r2.report.agent_files.is_empty());
        }
        assert_eq!(env.svc.list_boards().unwrap().len(), 1);
        // 같은 경로에 init 을 다시 해도 목록은 하나다.
        let r3 = env.svc.add_board(p, "init", false, false).unwrap();
        assert!(!r3.report.created);
        assert_eq!(env.svc.list_boards().unwrap().len(), 1);
    }

    #[test]
    fn list_boards_목록_순서_유지() {
        let env = Env::new();
        let dirs: Vec<_> = (0..4).map(|_| tempfile::tempdir().unwrap()).collect();
        let mut want_ids = Vec::new();
        for d in &dirs {
            want_ids.push(
                env.svc
                    .add_board(path_str(d.path()), "init", false, false)
                    .unwrap()
                    .board
                    .id,
            );
        }
        let got: Vec<String> = env
            .svc
            .list_boards()
            .unwrap()
            .into_iter()
            .map(|b| b.id)
            .collect();
        assert_eq!(got, want_ids);
    }

    #[test]
    fn open_board와_remove_board() {
        let env = Env::new();
        let (dir, id) = env.board();
        want(
            env.svc.open_board("000000000000"),
            "not_found",
            "등록된 게시판이 아닙니다",
        );
        want(
            env.svc.remove_board("000000000000"),
            "not_found",
            "등록된 게시판이 아닙니다",
        );

        // .agora 가 사라진 게시판은 목록에는 남고 exists 가 false 다.
        fs::remove_dir_all(dir.path().join(".agora")).unwrap();
        let e = env.svc.open_board(&id).unwrap_err();
        assert_eq!(e.code, "not_found");
        assert!(
            e.message
                .starts_with("게시판 디렉터리(.agora)가 없습니다: "),
            "{e:?}"
        );
        want(env.svc.list_rooms(&id), "not_found", "(.agora)");
        let list = env.svc.list_boards().unwrap();
        assert_eq!(list.len(), 1);
        let b = &list[0];
        assert!(!b.exists && !b.needs_upgrade && !b.can_direct);
        assert_eq!(b.format, 0);
        assert!(b.upgrade_reasons.is_empty());

        // 목록에서만 뺀다.
        fs::create_dir_all(dir.path().join(".agora")).unwrap();
        assert_eq!(env.svc.remove_board(&id).unwrap(), OkResult { ok: true });
        assert!(env.svc.list_boards().unwrap().is_empty());
        assert!(dir.path().join(".agora").is_dir(), ".agora 는 그대로");
        want(
            env.svc.remove_board(&id),
            "not_found",
            "등록된 게시판이 아닙니다",
        );
    }

    #[test]
    fn 형식2_게시판_계획과_패치() {
        let env = Env::new();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join(".agora");
        for sub in ["msgs", "seq", "members", "rooms"] {
            fs::create_dir_all(root.join(sub)).unwrap();
        }
        fs::write(root.join("PROTOCOL.md"), "old").unwrap();
        let c = env
            .svc
            .add_board(path_str(dir.path()), "register", false, false)
            .unwrap();
        let b = c.board;
        assert_eq!(b.format, 2);
        assert!(b.needs_upgrade && !b.upgrade_reasons.is_empty() && !b.key_mismatch);

        let plan = env.svc.plan_upgrade(&b.id, None).unwrap();
        assert_eq!((plan.from_format, plan.to_format), (2, 3));
        assert!(!plan.up_to_date && !plan.actions.is_empty());
        assert_eq!(
            fs::read(root.join("PROTOCOL.md")).unwrap(),
            b"old",
            "계획만 볼 때는 파일을 바꾸지 않음"
        );
        assert!(
            env.svc.plan_upgrade(&b.id, Some("")).is_ok(),
            "빈 값은 existing"
        );
        want(
            env.svc.plan_upgrade(&b.id, Some("bogus")),
            "invalid",
            "agentFiles 는 \"existing\", \"all\", \"none\" 중 하나여야 합니다",
        );
        want(
            env.svc.upgrade_board(&b.id, Some("bogus"), None, None),
            "invalid",
            "agentFiles",
        );
        want(
            env.svc.plan_upgrade("000000000000", None),
            "not_found",
            "등록된 게시판이 아닙니다",
        );

        let rep = env
            .svc
            .upgrade_board(&b.id, Some("existing"), Some(true), None)
            .unwrap();
        assert_eq!((rep.from_format, rep.to_format), (2, 3));
        assert!(!rep.steps.is_empty());
        assert!(!rep.backup.is_empty(), "PROTOCOL.md 백업 경로가 있어야 함");
        assert!(
            Path::new(&rep.backup).exists(),
            "PROTOCOL.md 백업 파일이 있어야 함"
        );

        let plan = env.svc.plan_upgrade(&b.id, Some("existing")).unwrap();
        assert!(plan.up_to_date && plan.actions.is_empty());
        let list = env.svc.list_boards().unwrap();
        assert_eq!(list[0].format, 3);
        assert!(!list[0].needs_upgrade && !list[0].key_mismatch);
        // 인자 없이 다시 패치하면 바뀌는 것이 없다.
        let rep = env.svc.upgrade_board(&b.id, None, None, None).unwrap();
        assert!(rep.steps.is_empty());
    }

    #[test]
    fn 사용자_키_충돌은_409() {
        let env = Env::new();
        let (dir, id) = env.board();
        let root = dir.path().join(".agora");
        env.post(&id, "main", "정상");

        // 게시판의 공개키가 다른 키이면 AI 가 검증할 수 없으므로 보내지 않는다. 키 검사가 인자 검사보다 먼저다.
        let mut info = read_board_info(&root).unwrap().unwrap();
        info.user_key = public_key_string(&SigningKey::from_bytes(&[7u8; 32]));
        write_board_info(&root, &info).unwrap();
        let different = "게시판의 사용자 서명 공개키가 이 PC 의 키와 다릅니다";
        let e = env
            .svc
            .post_message(&id, "main", &[], "", "", 0)
            .unwrap_err();
        assert_eq!((e.code, e.message.as_str()), ("conflict", different));
        let e = env.svc.resolve_message(&id, 1, "x").unwrap_err();
        assert_eq!((e.code, e.message.as_str()), ("conflict", different));
        let b = &env.svc.list_boards().unwrap()[0];
        assert!(b.key_mismatch && !b.can_direct);
        // 이미 쓴 글은 검증 실패로 보인다.
        let page = env.svc.list_messages(&id, "*", None, None).unwrap();
        assert_eq!(page.messages.len(), 1);
        assert!(!page.messages[0].verified);

        // 공개키가 비어 있으면 패치(등록)를 안내하고, 등록하면 이 PC 키가 채워져 다시 보낼 수 있다.
        info.user_key = String::new();
        write_board_info(&root, &info).unwrap();
        let e = env
            .svc
            .post_message(&id, "main", &[], "", "x", 0)
            .unwrap_err();
        assert_eq!(
            (e.code, e.message.as_str()),
            (
                "conflict",
                "게시판에 사용자 서명 공개키가 없습니다. 먼저 게시판을 패치하세요"
            )
        );
        want(
            env.svc.resolve_message(&id, 1, "x"),
            "conflict",
            "공개키가 없습니다",
        );
        let b = &env.svc.list_boards().unwrap()[0];
        assert!(!b.key_mismatch, "키가 비어 있으면 불일치는 아님");
        assert!(!b.can_direct, "키가 비어 있으면 보낼 수 없음");

        env.svc
            .add_board(path_str(dir.path()), "register", false, false)
            .unwrap();
        env.post(&id, "main", "다시");
        let b = &env.svc.list_boards().unwrap()[0];
        assert!(!b.key_mismatch && b.can_direct);
    }

    #[test]
    fn save_room_새_방과_주제_변경() {
        let env = Env::new();
        let (_dir, id) = env.board();

        let r = env.svc.save_room(&id, "SEO", "  SEO 메타데이터  ").unwrap();
        assert_eq!(
            (r.name.as_str(), r.topic.as_str()),
            ("seo", "SEO 메타데이터")
        );
        assert!(!r.created.is_empty());
        assert_eq!((r.members, r.open, r.total), (0, 0, 0));
        assert!(r.last.is_none());
        assert_eq!(env.store(&id).load_room("seo").unwrap().created_by, "user");

        want(
            env.svc.save_room(&id, "perf", ""),
            "invalid",
            "새 방에는 주제가 필요합니다",
        );
        want(
            env.svc.save_room(&id, "perf", "   "),
            "invalid",
            "새 방에는 주제가 필요합니다",
        );
        want(env.svc.save_room(&id, "all", "x"), "invalid", "all");
        want(env.svc.save_room(&id, "*", "x"), "invalid", "all");
        want(
            env.svc.save_room(&id, "한글", "x"),
            "invalid",
            "방 이름이 올바르지 않습니다",
        );
        want(
            env.svc.save_room(&id, "con", "x"),
            "invalid",
            "방 이름이 올바르지 않습니다",
        );
        want(
            env.svc.save_room(&id, "long", &repeat('가', 201)),
            "invalid",
            "방 주제는 200자 이내로 쓰세요",
        );
        let ok = env.svc.save_room(&id, "ok200", &repeat('가', 200)).unwrap();
        assert_eq!(ok.topic.chars().count(), 200);

        // 있는 방에 다른 주제를 주면 주제만 바꾸고, 주제가 비어 있으면 그대로 둔다.
        let created = r.created.clone();
        let r = env.svc.save_room(&id, "seo", "SEO/GEO").unwrap();
        assert_eq!(r.topic, "SEO/GEO");
        assert_eq!(r.created, created);
        let r = env.svc.save_room(&id, "seo", "").unwrap();
        assert_eq!(r.topic, "SEO/GEO");

        let rooms = env.svc.list_rooms(&id).unwrap();
        let names: Vec<&str> = rooms.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["main", "ok200", "seo"]);
        assert_eq!(rooms[2].topic, "SEO/GEO");
    }

    #[test]
    fn parse_room_sel_해석() {
        let env = Env::new();
        let (_dir, id) = env.board();
        env.svc.save_room(&id, "seo", "SEO").unwrap();
        let s = env.store(&id);
        for raw in ["", "  ", "*", " * "] {
            assert_eq!(Service::parse_room_sel(&s, raw).unwrap(), "", "{raw:?}");
        }
        assert_eq!(Service::parse_room_sel(&s, " SEO ").unwrap(), "seo");
        assert_eq!(Service::parse_room_sel(&s, "all").unwrap(), "all");
        assert_eq!(Service::parse_room_sel(&s, "main").unwrap(), "main");
        let e = Service::parse_room_sel(&s, "nope").unwrap_err();
        assert_eq!(e, ApiError::not_found("방을 찾을 수 없습니다: nope"));
        assert_eq!(
            Service::parse_room_sel(&s, "한글").unwrap_err().code,
            "invalid"
        );
    }

    #[test]
    fn list_members_방_필터와_접속_상태() {
        let env = Env::new();
        let (_dir, id) = env.board();
        env.svc.save_room(&id, "seo", "SEO").unwrap();
        let s = env.store(&id);
        let a = join(&s, "claude-opus-5.5", "a1", &["seo"]);

        let ms = env.svc.list_members(&id, Some("seo")).unwrap();
        assert_eq!(ms.len(), 1);
        assert_eq!(ms[0].id, a);
        assert_eq!(
            (ms[0].family.as_str(), ms[0].model.as_str()),
            ("claude", "claude-opus-5.5")
        );
        assert_eq!(ms[0].state, "active");
        assert!(ms[0].online && !ms[0].last_seen.is_empty());
        assert_eq!(ms[0].rooms, ["seo"]);
        assert!(env.svc.list_members(&id, Some("main")).unwrap().is_empty());
        assert_eq!(env.svc.list_members(&id, None).unwrap().len(), 1);
        assert_eq!(env.svc.list_members(&id, Some("*")).unwrap().len(), 1);
        assert_eq!(env.svc.list_members(&id, Some("all")).unwrap().len(), 1);
        want(
            env.svc.list_members(&id, Some("nope")),
            "not_found",
            "방을 찾을 수 없습니다: nope",
        );
        want(
            env.svc.list_members(&id, Some("한글")),
            "invalid",
            "방 이름",
        );
        assert_eq!(env.svc.list_rooms(&id).unwrap()[1].members, 1);

        // 오래 활동이 없고 대기 중이 아니면 접속 중이 아니다. 대기 중이면 접속 중이다.
        let mut m = s.load_member(&a).unwrap();
        m.state = "waiting".to_string();
        m.last_seen = (chrono::Local::now() - chrono::TimeDelta::hours(1))
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        s.save_member(&m).unwrap();
        let ms = env.svc.list_members(&id, Some("seo")).unwrap();
        assert_eq!(ms[0].state, "waiting");
        assert!(ms[0].online);
        m.state = "active".to_string();
        s.save_member(&m).unwrap();
        assert!(!env.svc.list_members(&id, Some("seo")).unwrap()[0].online);
    }

    #[test]
    fn list_messages_방_필터_범위_집계() {
        let env = Env::new();
        let (_dir, id) = env.board();
        env.svc.save_room(&id, "seo", "SEO").unwrap();
        let s = env.store(&id);
        let a = join(&s, "claude-opus-5.5", "a1", &["seo"]);

        let d = env
            .svc
            .post_message(&id, "seo", &[], "메타 정리", " og:image 를 추가하세요 ", 0)
            .unwrap();
        assert_eq!((d.id, d.thread, d.reply_to), (1, 1, 0));
        assert_eq!((d.kind.as_str(), d.from.as_str()), ("directive", "user"));
        assert_eq!(d.room, "seo");
        assert!(d.verified && !d.resolved);
        assert_eq!(d.replies, 0);
        assert_eq!(d.body, "og:image 를 추가하세요");
        assert!(d.to.is_empty() && d.files.is_empty());

        let mut ans = Message {
            from: a.clone(),
            kind: KIND_ANSWER.to_string(),
            reply_to: 1,
            thread: 1,
            room: "seo".to_string(),
            to: vec!["user".to_string()],
            body: "완료".to_string(),
            ..Default::default()
        };
        s.add_message(&mut ans).unwrap();
        assert_eq!(ans.id, 2);

        let page = env.svc.list_messages(&id, "seo", None, None).unwrap();
        assert_eq!(ids(&page.messages), [1, 2]);
        assert_eq!(page.last, 2);
        let (root, answer) = (&page.messages[0], &page.messages[1]);
        assert_eq!(root.replies, 1);
        assert!(root.verified);
        assert_eq!(
            (answer.kind.as_str(), answer.from.as_str()),
            ("answer", a.as_str())
        );
        assert_eq!(answer.to, ["user"]);
        assert!(!answer.verified);
        assert_eq!((answer.reply_to, answer.thread, answer.replies), (1, 1, 0));

        // 방 필터: main 은 비고(null 이 아니라 빈 배열), * 와 빈 값은 전체, all 은 공지만.
        let main = env.svc.list_messages(&id, "main", None, None).unwrap();
        assert!(main.messages.is_empty());
        assert_eq!(
            serde_json::to_value(&main).unwrap()["messages"],
            serde_json::json!([])
        );
        assert_eq!(main.last, 2, "last 는 방과 무관하게 확인한 마지막 번호");
        for room in ["*", "", " * "] {
            assert_eq!(
                env.svc
                    .list_messages(&id, room, None, None)
                    .unwrap()
                    .messages
                    .len(),
                2
            );
        }
        assert!(env
            .svc
            .list_messages(&id, "all", None, None)
            .unwrap()
            .messages
            .is_empty());

        // 모든 방 공지는 방을 고른 목록에도 들어온다.
        let notice = env.post(&id, "all", "모두에게");
        assert_eq!((notice.id, notice.room.as_str()), (3, "all"));
        let in_seo = env.svc.list_messages(&id, "seo", None, None).unwrap();
        assert_eq!(ids(&in_seo.messages), [1, 2, 3]);
        let in_main = env.svc.list_messages(&id, "main", None, None).unwrap();
        assert_eq!(ids(&in_main.messages), [3]);
        let in_all = env.svc.list_messages(&id, "all", None, None).unwrap();
        assert_eq!(ids(&in_all.messages), [3]);
        assert_eq!(in_all.last, 3);

        // after·limit
        let r = env.svc.list_messages(&id, "*", Some(1), None).unwrap();
        assert_eq!(ids(&r.messages), [2, 3]);
        let r = env.svc.list_messages(&id, "*", Some(3), None).unwrap();
        assert!(r.messages.is_empty());
        let r = env.svc.list_messages(&id, "*", None, Some(2)).unwrap();
        assert_eq!(ids(&r.messages), [2, 3], "limit 는 뒤쪽 N개");
        assert_eq!(r.last, 3);
        let r = env.svc.list_messages(&id, "*", None, Some(1)).unwrap();
        assert_eq!(ids(&r.messages), [3]);
        assert_eq!(
            env.svc
                .list_messages(&id, "*", None, Some(1000))
                .unwrap()
                .messages
                .len(),
            3
        );
        for after in [-1, i64::MIN] {
            want(
                env.svc.list_messages(&id, "*", Some(after), None),
                "invalid",
                "after 는 0 이상의 숫자여야 합니다",
            );
        }
        for limit in [0, -1, 1001] {
            want(
                env.svc.list_messages(&id, "*", None, Some(limit)),
                "invalid",
                "limit 는 1~1000 사이의 숫자여야 합니다",
            );
        }
        want(
            env.svc.list_messages(&id, "nope", None, None),
            "not_found",
            "방을 찾을 수 없습니다: nope",
        );
        // 방 검사가 after·limit 검사보다 먼저다.
        want(
            env.svc.list_messages(&id, "nope", Some(-1), None),
            "not_found",
            "nope",
        );

        // 해결 처리하면 시작 글은 resolved, 답글 수에는 해결 글이 들어가지 않는다.
        env.svc.resolve_message(&id, 1, "끝").unwrap();
        let r = env.svc.list_messages(&id, "seo", None, None).unwrap();
        assert_eq!(ids(&r.messages), [1, 2, 3, 4]);
        assert!(r.messages[0].resolved);
        assert_eq!(r.messages[0].replies, 1);
        assert!(!r.messages[1].resolved && !r.messages[3].resolved);
        assert_eq!(r.messages[3].replies, 0);
        assert!(r.messages[3].verified);
    }

    #[test]
    fn get_thread_시작_글과_답글_모두() {
        let env = Env::new();
        let (_dir, id) = env.board();
        let s = env.store(&id);
        let a = join(&s, "claude-opus-5.5", "a1", &[]);
        env.post(&id, "main", "첫 지시");
        let mut ans = Message {
            from: a.clone(),
            kind: KIND_ANSWER.to_string(),
            reply_to: 1,
            thread: 1,
            to: vec!["user".to_string()],
            body: "답".to_string(),
            ..Default::default()
        };
        s.add_message(&mut ans).unwrap();
        let r = env.svc.post_message(&id, "", &[], "", "추가", 2).unwrap();
        assert_eq!(r.id, 3);
        env.post(&id, "main", "다른 스레드");

        for n in [1, 2, 3] {
            let th = env.svc.get_thread(&id, n).unwrap();
            assert_eq!(ids(&th), [1, 2, 3], "n={n}");
            assert_eq!(th[0].replies, 2);
        }
        assert_eq!(ids(&env.svc.get_thread(&id, 4).unwrap()), [4]);
        for n in [0, -5] {
            let e = env.svc.get_thread(&id, n).unwrap_err();
            assert_eq!(
                e,
                ApiError::invalid(format!("글 번호가 올바르지 않습니다: {n}"))
            );
        }
        let e = env.svc.get_thread(&id, 999).unwrap_err();
        assert_eq!(e, ApiError::not_found("글 #999 이 없습니다"));
        want(
            env.svc.get_thread("000000000000", 1),
            "not_found",
            "등록된 게시판이 아닙니다",
        );
    }

    #[test]
    fn post_message_입력_검사() {
        let env = Env::new();
        let (_dir, id) = env.board();
        env.svc.save_room(&id, "seo", "SEO").unwrap();
        let s = env.store(&id);
        let a = join(&s, "claude-opus-5.5", "a1", &["seo"]);
        let post = |room: &str, to: &[String], title: &str, body: &str, reply_to: i64| {
            env.svc.post_message(&id, room, to, title, body, reply_to)
        };
        let none: &[String] = &[];

        want(
            post("seo", none, "", "  \n ", 0),
            "invalid",
            "본문이 필요합니다",
        );
        let long_body = repeat('가', 20001);
        want(
            post("seo", none, "", &long_body, 0),
            "invalid",
            "본문은 20000자 이내로 쓰세요",
        );
        let long_title = repeat('가', 201);
        want(
            post("seo", none, &long_title, "x", 0),
            "invalid",
            "제목은 200자 이내로 쓰세요",
        );
        want(
            post("seo", none, "", "x", -1),
            "invalid",
            "replyTo 가 올바르지 않습니다",
        );
        // replyTo 검사가 받는 사람 검사보다 먼저다.
        want(
            post("seo", &["ghost@zzz".to_string()], "", "x", -1),
            "invalid",
            "replyTo",
        );
        want(
            post("seo", &["ghost@zzz".to_string()], "", "x", 0),
            "invalid",
            "참가자가 아닙니다: ghost@zzz",
        );
        want(
            post("seo", &["../x".to_string()], "", "x", 0),
            "invalid",
            "참가자가 아닙니다: ../x",
        );
        want(post("", none, "", "x", 0), "invalid", "방을 지정하세요");
        want(post("  ", none, "", "x", 0), "invalid", "방을 지정하세요");
        want(
            post("nope", none, "", "x", 0),
            "not_found",
            "방을 찾을 수 없습니다: nope",
        );
        want(post("한글", none, "", "x", 0), "invalid", "방 이름");
        want(
            post("seo", none, "", "x", 999),
            "not_found",
            "글 #999 이 없습니다",
        );
        assert!(
            s.seq_ids().unwrap().is_empty(),
            "실패한 요청은 번호를 쓰지 않음"
        );

        // 경계 길이는 허용(본문 20000자, 제목 200자). 글자 수 기준이라 한글도 같다.
        let v = post("SEO", none, &repeat('가', 200), &repeat('가', 20000), 0).unwrap();
        assert_eq!((v.id, v.room.as_str()), (1, "seo"));
        assert_eq!(v.title.chars().count(), 200);

        // 저장된 글은 사용자 지시이고 서명이 검증된다.
        let saved = s.load_message(1).unwrap();
        assert_eq!(
            (saved.from.as_str(), saved.kind.as_str()),
            ("user", "directive")
        );
        assert!(!saved.sig.is_empty());
        assert!(verify_message(&saved, &env.my_pub()));
        assert!(v.verified);

        // 모든 방 공지
        let v = post("all", none, "", "모두에게", 0).unwrap();
        assert_eq!((v.id, v.room.as_str()), (2, "all"));
        // 받는 사람은 소문자·공백·중복을 정리한다.
        let to = vec![format!(" {} ", a.to_uppercase()), a.clone(), String::new()];
        let v = post("seo", &to, "", "a 에게만", 0).unwrap();
        assert_eq!((v.id, v.to.clone()), (3, vec![a.clone()]));
    }

    #[test]
    fn post_message_답글_규칙() {
        let env = Env::new();
        let (_dir, id) = env.board();
        env.svc.save_room(&id, "seo", "SEO").unwrap();
        let s = env.store(&id);
        let a = join(&s, "claude-opus-5.5", "a1", &["seo"]);

        env.post(&id, "seo", "원글"); // 1
        let mut ans = Message {
            from: a.clone(),
            kind: KIND_ANSWER.to_string(),
            reply_to: 1,
            thread: 1,
            room: "seo".to_string(),
            to: vec!["user".to_string()],
            body: "완료".to_string(),
            ..Default::default()
        };
        s.add_message(&mut ans).unwrap(); // 2

        // AI 글에 단 답글: 방·스레드는 원글을 따르고 받는 사람은 원글 작성자. 방 인자는 무시한다.
        let r = env
            .svc
            .post_message(&id, "nope", &[], "", "추가 지시", 2)
            .unwrap();
        assert_eq!(
            (r.id, r.room.as_str(), r.thread, r.reply_to),
            (3, "seo", 1, 2)
        );
        assert_eq!(r.kind, "directive");
        assert_eq!(r.to, [a.as_str()]);
        assert!(r.verified);

        // 받는 사람을 지정하면 원글 작성자로 바꾸지 않는다.
        let other = join(&s, "gpt-5.1-codex", "b2", &["seo"]);
        let r = env
            .svc
            .post_message(
                &id,
                "",
                std::slice::from_ref(&other),
                "",
                "다른 사람에게",
                2,
            )
            .unwrap();
        assert_eq!(r.to, [other.as_str()]);

        // 사용자 글에 단 답글은 받는 사람이 비어 있다.
        let r = env.svc.post_message(&id, "", &[], "", "덧붙임", 1).unwrap();
        assert_eq!((r.thread, r.reply_to), (1, 1));
        assert!(r.to.is_empty());

        // 시스템(agora) 글에 단 답글도 받는 사람이 비어 있고 방은 원글의 방(all)이다.
        let mut notice = Message {
            from: SYSTEM_ID.to_string(),
            kind: KIND_NOTE.to_string(),
            room: "all".to_string(),
            body: "공지".to_string(),
            ..Default::default()
        };
        s.add_message(&mut notice).unwrap();
        let r = env
            .svc
            .post_message(&id, "", &[], "", "공지에 답", notice.id)
            .unwrap();
        assert_eq!(
            (r.room.as_str(), r.thread, r.reply_to),
            ("all", notice.id, notice.id)
        );
        assert!(r.to.is_empty());
    }

    #[test]
    fn resolve_message_해결_처리() {
        let env = Env::new();
        let (_dir, id) = env.board();
        env.svc.save_room(&id, "seo", "SEO").unwrap();
        env.svc
            .post_message(&id, "seo", &[], "정리", "해 주세요", 0)
            .unwrap();

        let r = env.svc.resolve_message(&id, 1, "  끝  ").unwrap();
        assert_eq!(
            (r.id, r.kind.as_str(), r.from.as_str()),
            (2, "resolve", "user")
        );
        assert!(r.verified);
        assert_eq!(
            (r.reply_to, r.thread, r.room.as_str(), r.body.as_str()),
            (1, 1, "seo", "끝")
        );
        let saved = env.store(&id).load_message(2).unwrap();
        assert!(verify_message(&saved, &env.my_pub()));

        let page = env.svc.list_messages(&id, "*", None, None).unwrap();
        assert_eq!(page.messages.len(), 2);
        assert!(page.messages[0].resolved);
        assert_eq!(page.messages[0].replies, 0, "해결 글은 답글 수에 세지 않음");
        assert!(!page.messages[1].resolved);

        assert_eq!(
            env.svc.resolve_message(&id, 1, "또").unwrap_err(),
            ApiError::conflict("이미 해결 처리된 글입니다(#1)")
        );
        assert_eq!(
            env.svc.resolve_message(&id, 999, "x").unwrap_err(),
            ApiError::not_found("글 #999 이 없습니다")
        );
        for n in [0, -1] {
            assert_eq!(
                env.svc.resolve_message(&id, n, "x").unwrap_err(),
                ApiError::invalid(format!("글 번호가 올바르지 않습니다: {n}"))
            );
        }
        want(
            env.svc.resolve_message(&id, 1, &repeat('가', 20001)),
            "invalid",
            "본문은 20000자 이내로 쓰세요",
        );
        // 20000자는 길이 검사를 통과하고 이미 해결된 글이라 conflict 가 된다.
        want(
            env.svc.resolve_message(&id, 1, &repeat('가', 20000)),
            "conflict",
            "이미 해결 처리된 글입니다(#1)",
        );

        // 요약은 생략할 수 있다.
        env.svc
            .post_message(&id, "main", &[], "", "두 번째", 0)
            .unwrap(); // 3
        let r = env.svc.resolve_message(&id, 3, "").unwrap();
        assert_eq!(
            (r.kind.as_str(), r.body.as_str(), r.room.as_str()),
            ("resolve", "", "main")
        );
        assert!(r.verified);
    }

    #[test]
    fn find_cli_path는_실행_파일_옆에서만_찾는다() {
        // 테스트 실행 파일 옆에는 agora 가 없다. 있다면 그 이름의 절대 경로여야 한다.
        match find_cli_path() {
            None => {}
            Some(p) => {
                let name = if cfg!(windows) { "agora.exe" } else { "agora" };
                assert!(Path::new(&p).is_absolute());
                assert!(p.ends_with(name), "{p}");
            }
        }
    }

    #[test]
    fn api_error_json과_표시() {
        let e = ApiError::conflict("x");
        let j = serde_json::to_value(&e).unwrap();
        assert_eq!(j, serde_json::json!({"code": "conflict", "message": "x"}));
        assert_eq!(e.to_string(), "x");
        assert_eq!(ApiError::invalid("a").code, "invalid");
        assert_eq!(ApiError::not_found("a").code, "not_found");
        assert_eq!(ApiError::internal("a").code, "internal");
    }
}
