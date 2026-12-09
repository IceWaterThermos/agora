//! 게시판 정보(`board.json`)·초기화(init)·패치(upgrade) 로직. Go CLI 의 board.go 와 같은 규칙이며 Tauri 에 의존하지 않는다.
//!
//! 게시판 형식:
//!
//! ```text
//! 1  agora 0.1.x   board.json 없음, rooms/ 없음
//! 2  agora 0.2.x   board.json 없음, rooms/ 있음
//! 3  agora 0.3.x~  board.json 의 format 값
//! ```

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize};

use crate::core::agentfile;
use crate::core::assets::{render_upgrade_notice, version, PROTOCOL_TEXT};
use crate::core::fsutil::{is_dir, now_rfc3339, read_retry, write_atomic};
use crate::core::paths::normalize_board_path;
use crate::core::sign::user_public_key;
use crate::core::store::{
    init_store, Message, Store, BOARD_DIR_NAME, KIND_NOTE, MEMBER_SUBDIR, MSG_SUBDIR, ROOM_ALL,
    ROOM_MAIN, ROOM_SUBDIR, SEQ_SUBDIR, SYSTEM_ID,
};

/// 이 agora 가 만드는 게시판 형식.
pub const LATEST_FORMAT: i64 = 3;
/// `.agora/board.json`
pub const BOARD_FILE_NAME: &str = "board.json";
/// `.agora/backup/` — 패치 때 교체한 PROTOCOL.md 의 보관 위치.
pub const BACKUP_SUBDIR: &str = "backup";

/// 서명 키가 이 PC 와 다를 때 계획에 보여 주는 선택 행동이다. "패치 필요" 판단에는 넣지 않는다.
pub const REKEY_ACTION: &str =
    "(선택) 서명 키를 이 PC의 키로 교체: 지금은 앱에서 보내는 사용자 지시가 거부됩니다";
/// 서명 키를 교체했을 때 결과 단계에 남기는 문구.
pub const REKEY_STEP: &str =
    "서명 키를 이 PC의 키로 교체(이전 사용자 글은 서명 확인 실패로 표시됨)";

/// 지침 파일 처리 모드: 블록이 이미 있는 파일만 갱신(기본).
pub const AGENT_FILES_EXISTING: &str = "existing";
/// 지침 파일 처리 모드: 세 파일 모두 넣거나 갱신.
pub const AGENT_FILES_ALL: &str = "all";
/// 지침 파일 처리 모드: 건드리지 않음.
pub const AGENT_FILES_NONE: &str = "none";

/// Go `json.Unmarshal` 처럼 `null` 도 기본값으로 받는다.
fn null_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

/// `.agora/board.json`. 게시판의 형식 버전과 사용자 서명 공개키를 담는다.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BoardInfo {
    #[serde(default, deserialize_with = "null_default")]
    pub format: i64,
    #[serde(default, deserialize_with = "null_default")]
    pub agora_version: String,
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub created: String,
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub upgraded: String,
    /// 사용자 서명 공개키(base64 Ed25519).
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub user_key: String,
}

/// board.json 을 읽는다. root 는 `.agora` 경로이며, 파일이 없으면 `None` 이다.
pub fn read_board_info(root: &Path) -> io::Result<Option<BoardInfo>> {
    let path = root.join(BOARD_FILE_NAME);
    let data = match read_retry(&path) {
        Ok(d) => d,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let b: BoardInfo = serde_json::from_slice(&data).map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("board.json 이 손상되었습니다({}): {e}", path.display()),
        )
    })?;
    if b.format < 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "board.json 이 손상되었습니다({}): format 값이 없거나 올바르지 않습니다",
                path.display()
            ),
        ));
    }
    Ok(Some(b))
}

/// board.json 을 쓴다(2칸 들여쓰기).
pub fn write_board_info(root: &Path, b: &BoardInfo) -> io::Result<()> {
    let data = serde_json::to_vec_pretty(b)?;
    write_atomic(&root.join(BOARD_FILE_NAME), &data)
}

/// 게시판의 형식 버전을 판별한다. board.json 이 있으면 그 format, 없으면 rooms/ 유무로 2 또는 1 이다.
pub fn board_format(root: &Path) -> io::Result<i64> {
    if let Some(info) = read_board_info(root)? {
        return Ok(info.format);
    }
    if is_dir(&root.join(ROOM_SUBDIR)) {
        Ok(2)
    } else {
        Ok(1)
    }
}

/// board.json 에 기록된 사용자 서명 공개키다. 없거나 읽지 못하면 빈 문자열이다.
pub fn board_user_key(root: &Path) -> String {
    read_board_info(root)
        .ok()
        .flatten()
        .map(|i| i.user_key)
        .unwrap_or_default()
}

/// board.json 이 있고 user_key 가 비었으면 이 PC 의 공개키를 넣는다. 넣었으면 `true` 다.
/// board.json 이 없는(이전 형식) 게시판은 아무것도 하지 않는다. 이전 형식은 upgrade 가 board.json 을 만든다.
pub fn ensure_board_user_key(config_dir: &Path, root: &Path) -> io::Result<bool> {
    let Some(mut info) = read_board_info(root)? else {
        return Ok(false);
    };
    if !info.user_key.is_empty() {
        return Ok(false);
    }
    info.user_key = user_public_key(config_dir, true)?;
    write_board_info(root, &info)?;
    Ok(true)
}

/// 지침 파일 하나의 처리 결과.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct FileResult {
    pub name: String,
    pub state: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
}

impl FileResult {
    fn ok(name: &str, state: &str) -> FileResult {
        FileResult {
            name: name.to_string(),
            state: state.to_string(),
            error: String::new(),
        }
    }

    fn failed(name: &str, err: &io::Error) -> FileResult {
        FileResult {
            name: name.to_string(),
            state: "실패".to_string(),
            error: err.to_string(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct InitOptions {
    /// CLAUDE.md·AGENTS.md·GEMINI.md 에 안내 블록을 넣는다.
    pub agent_files: bool,
    /// 이미 있는 PROTOCOL.md 를 덮어쓴다(내용이 다르면 먼저 백업).
    pub force: bool,
    /// 안내 블록의 경로 줄에 쓸 CLI 경로(앱은 cliPath).
    pub exe: Option<String>,
}

#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct InitReport {
    /// 새로 만들었는지.
    pub created: bool,
    /// "작성" | "유지(덮어쓰려면 --force)"
    pub protocol: String,
    /// 실패는 state "실패", error 에 메시지.
    pub agent_files: Vec<FileResult>,
    /// force 로 덮어쓴 PROTOCOL.md 의 백업 파일 절대 경로.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub backup: String,
    /// `.agora` 절대 경로.
    #[serde(skip)]
    pub root: PathBuf,
    /// init 전에 있던 게시판의 형식(새 게시판이면 0).
    #[serde(skip)]
    pub from_format: i64,
    /// 기존 게시판이고 from_format < LATEST_FORMAT.
    #[serde(skip)]
    pub needs_upgrade: bool,
    /// 서명 키를 만들지 못한 경우 등 치명적이지 않은 문제.
    #[serde(skip)]
    pub warnings: Vec<String>,
}

/// CLI init 과 앱이 함께 쓰는 핵심 로직이다. base 는 프로젝트 디렉터리이며 끝이 `.agora` 면 상위로 바꾼다.
/// 디렉터리·PROTOCOL 쓰기 같은 치명적 실패만 오류이고, 지침 파일 실패는 `agent_files` 에만 기록한다.
pub fn init_board(config_dir: &Path, base: &Path, opt: &InitOptions) -> io::Result<InitReport> {
    let mut base = normalize_board_path(base)?;
    let mut root = base.join(BOARD_DIR_NAME);
    let existed = is_dir(&root);
    let mut rep = InitReport {
        created: !existed,
        protocol: String::new(),
        agent_files: Vec::new(),
        backup: String::new(),
        root: root.clone(),
        from_format: 0,
        needs_upgrade: false,
        warnings: Vec::new(),
    };
    // init_store 가 rooms/ 를 만들어 형식 1 이 2 로 보이기 전에 기존 형식을 알아 둔다.
    if existed {
        rep.from_format = board_format(&root)?;
        rep.needs_upgrade = rep.from_format < LATEST_FORMAT;
    }
    init_store(&base)?;
    if !existed {
        // 디렉터리를 새로 만들었다면 이제 실제 경로로 펼쳐지므로, 등록·게시판 ID 가 일관되도록 다시 정규화한다.
        if let Ok(nb) = normalize_board_path(&base) {
            if nb != base {
                base = nb;
                root = base.join(BOARD_DIR_NAME);
                rep.root = root.clone();
            }
        }
    }

    let proto_path = root.join("PROTOCOL.md");
    rep.protocol = "유지(덮어쓰려면 --force)".to_string();
    match fs::read(&proto_path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            fs::write(&proto_path, PROTOCOL_TEXT)?;
            rep.protocol = "작성".to_string();
        }
        read if opt.force => {
            // 덮어쓰기 전에 내용이 다르면 보관한다. 읽지 못하는 기존 파일은 덮어쓰지 않는다.
            let old = read?;
            if old != PROTOCOL_TEXT.as_bytes() {
                let backup = backup_protocol(&root, &old).map_err(|e| {
                    io::Error::new(e.kind(), format!("PROTOCOL.md 를 보관하지 못했습니다: {e}"))
                })?;
                rep.backup = backup.to_string_lossy().into_owned();
            }
            fs::write(&proto_path, PROTOCOL_TEXT)?;
            rep.protocol = "작성".to_string();
        }
        _ => {}
    }

    if opt.agent_files {
        let block = agentfile::agent_block_for(opt.exe.as_deref());
        for name in agentfile::AGENT_FILES {
            match agentfile::upsert_block(&base.join(name), &block) {
                Ok(state) => rep.agent_files.push(FileResult::ok(name, state)),
                Err(e) => rep.agent_files.push(FileResult::failed(name, &e)),
            }
        }
    }

    if !existed {
        let now = now_rfc3339();
        let mut info = BoardInfo {
            format: LATEST_FORMAT,
            agora_version: version().to_string(),
            created: now.clone(),
            upgraded: now,
            user_key: String::new(),
        };
        match user_public_key(config_dir, true) {
            Ok(key) => info.user_key = key,
            Err(e) => rep.warnings.push(format!(
                "사용자 서명 키를 만들지 못했습니다(앱의 사용자 지시를 쓰려면 필요): {e}"
            )),
        }
        write_board_info(&root, &info)?;
    } else if !rep.needs_upgrade {
        if let Err(e) = ensure_board_user_key(config_dir, &root) {
            rep.warnings
                .push(format!("사용자 서명 공개키를 기록하지 못했습니다: {e}"));
        }
    }
    Ok(rep)
}

// ---------------------------------------------------------------- 패치

#[derive(Debug, Clone, Default)]
pub struct UpgradeOptions {
    /// AGENT_FILES_* 중 하나. 빈 값은 existing.
    pub agent_files: String,
    /// 바뀐 것이 있고 참가자가 있으면 갱신 공지 글을 올린다.
    pub notice: bool,
    /// board.json 의 user_key 가 이 PC 의 공개키와 다르면 이 PC 의 키로 바꾼다.
    pub rekey: bool,
    /// 안내 블록의 경로 줄에 쓸 CLI 경로.
    pub exe: Option<String>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UpgradePlan {
    pub from_format: i64,
    pub to_format: i64,
    /// 항상 배열이다(비어 있을 수 있다).
    pub actions: Vec<String>,
    /// 서명 키 교체(REKEY_ACTION)를 뺀 행동이 없음.
    pub up_to_date: bool,
}

#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct UpgradeReport {
    pub from_format: i64,
    pub to_format: i64,
    /// 비어 있으면 바뀐 것 없음.
    pub steps: Vec<String>,
    pub agent_files: Vec<FileResult>,
    /// PROTOCOL 백업 파일 절대 경로.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub backup: String,
    /// 공지 글 번호.
    #[serde(skip_serializing_if = "is_zero")]
    pub notice_id: i64,
    /// 패치 뒤에도 서명 키가 이 PC 와 다름(rekey 없이 실행한 경우).
    #[serde(skip)]
    pub key_mismatch: bool,
}

/// 지침 파일 하나의 현재 상태와 패치 때 할 일.
struct AgentFileCheck {
    name: &'static str,
    path: PathBuf,
    /// 실행 때 upsert_block_opt 를 부른다.
    call: bool,
    /// 계획에 넣을 행동(바뀌는 파일만).
    action: String,
    /// call 이 아닐 때 보고할 상태.
    skip_state: &'static str,
}

/// 파일을 쓰지 않고 패치 대상을 판단한 결과. 계획과 실행이 같은 판단을 쓴다.
struct UpgradeCheck {
    base: PathBuf,
    root: PathBuf,
    from: i64,
    info: Option<BoardInfo>,
    /// 없는 디렉터리·main 방.
    dirs: Vec<String>,
    proto_missing: bool,
    proto_differs: bool,
    agents: Vec<AgentFileCheck>,
    /// board.json 을 새로 기록해야 하면 그 행동.
    board_action: String,
    participants: usize,
    /// board.json 의 user_key 가 이 PC 의 공개키와 다르거나 이 PC 에 키가 아직 없음.
    key_mismatch: bool,
}

/// 지침 파일 모드 문자열을 검사해 표준 상수로 바꾼다. 빈 값은 existing 이다.
pub fn normalize_agent_mode(mode: &str) -> Result<&'static str, String> {
    match mode {
        "" | AGENT_FILES_EXISTING => Ok(AGENT_FILES_EXISTING),
        AGENT_FILES_ALL => Ok(AGENT_FILES_ALL),
        AGENT_FILES_NONE => Ok(AGENT_FILES_NONE),
        _ => Err(format!(
            "지침 파일 모드가 올바르지 않습니다: {mode:?} (existing, all, none 중 하나)"
        )),
    }
}

fn check_upgrade(config_dir: &Path, base: &Path, opt: &UpgradeOptions) -> io::Result<UpgradeCheck> {
    let mode = normalize_agent_mode(&opt.agent_files)
        .map_err(|m| io::Error::new(io::ErrorKind::InvalidInput, m))?;
    let base = normalize_board_path(base)?;
    let root = base.join(BOARD_DIR_NAME);
    if !is_dir(&root) {
        return Err(io::Error::other(format!(
            "게시판을 찾을 수 없습니다: {} (agora init 을 먼저 실행하세요)",
            root.display()
        )));
    }
    let info = read_board_info(&root)?;
    let from = board_format(&root)?;
    if from > LATEST_FORMAT {
        return Err(io::Error::other(format!(
            "이 게시판은 더 새로운 agora 로 만들어졌습니다(형식 {from}, 이 agora 는 형식 {LATEST_FORMAT} 까지). agora 를 업데이트하세요"
        )));
    }

    let mut dirs = Vec::new();
    for sub in [MSG_SUBDIR, SEQ_SUBDIR, MEMBER_SUBDIR, ROOM_SUBDIR] {
        if !is_dir(&root.join(sub)) {
            dirs.push(format!("{sub}/"));
        }
    }
    let main_room = root.join(ROOM_SUBDIR).join(format!("{ROOM_MAIN}.json"));
    if matches!(fs::metadata(&main_room), Err(e) if e.kind() == io::ErrorKind::NotFound) {
        dirs.push(format!("{ROOM_MAIN} 방"));
    }

    let (mut proto_missing, mut proto_differs) = (false, false);
    match fs::read(root.join("PROTOCOL.md")) {
        Ok(data) => proto_differs = data != PROTOCOL_TEXT.as_bytes(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => proto_missing = true,
        Err(e) => return Err(e),
    }

    let block = agentfile::agent_block_for(opt.exe.as_deref());
    let mut agents = Vec::new();
    for name in agentfile::AGENT_FILES {
        let mut a = AgentFileCheck {
            name,
            path: base.join(name),
            call: false,
            action: String::new(),
            skip_state: "",
        };
        if mode == AGENT_FILES_NONE {
            a.skip_state = "건너뜀";
            agents.push(a);
            continue;
        }
        match fs::read(&a.path) {
            // 읽지 못하는 파일은 실행 때 upsert_block_opt 가 같은 오류를 내 파일별 실패로 보고한다.
            Err(e) if e.kind() != io::ErrorKind::NotFound => a.call = true,
            Err(_) if mode == AGENT_FILES_EXISTING => a.skip_state = "없음(건너뜀)",
            Ok(data) if mode == AGENT_FILES_EXISTING && !agentfile::has_block(&data) => {
                a.skip_state = "블록 없음(건너뜀)";
            }
            Err(_) => {
                a.call = true;
                a.action = format!("{name} 만들고 안내 블록 추가");
            }
            Ok(data) => {
                a.call = true;
                // 블록이 실행 파일 경로 줄만 다르면 바꾸지 않는다(다른 경로의 agora 로 판정해도 패치 사유가 아니다).
                let (next, kind) = agentfile::with_block(&data, &block);
                if next != data && !agentfile::block_equivalent(&data, &block) {
                    a.action = format!("{name} 안내 블록 {kind}");
                }
            }
        }
        agents.push(a);
    }

    let board_action = if info.as_ref().is_none_or(|i| i.format < LATEST_FORMAT) {
        format!("board.json 기록(형식 {from} → {LATEST_FORMAT})")
    } else {
        String::new()
    };
    let participants = Store::new(root.clone())
        .members()
        .map(|m| m.len())
        .unwrap_or(0);
    // 키를 만들지 않고 확인한다(계획은 파일을 쓰지 않는다).
    let key_mismatch = match &info {
        Some(i) if !i.user_key.is_empty() => match user_public_key(config_dir, false) {
            Ok(key) => key != i.user_key,
            Err(e) => e.kind() == io::ErrorKind::NotFound,
        },
        _ => false,
    };
    Ok(UpgradeCheck {
        base,
        root,
        from,
        info,
        dirs,
        proto_missing,
        proto_differs,
        agents,
        board_action,
        participants,
        key_mismatch,
    })
}

impl UpgradeCheck {
    /// 계획에 보여 줄 행동 목록이다(공지 제외).
    fn actions(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !self.dirs.is_empty() {
            out.push(format!("디렉터리 보장: {}", self.dirs.join(", ")));
        }
        if self.proto_missing {
            out.push("PROTOCOL.md 작성".to_string());
        } else if self.proto_differs {
            out.push(
                "PROTOCOL.md 를 최신으로 교체(기존 파일은 .agora/backup/ 에 보관)".to_string(),
            );
        }
        out.extend(
            self.agents
                .iter()
                .filter(|a| !a.action.is_empty())
                .map(|a| a.action.clone()),
        );
        if !self.board_action.is_empty() {
            out.push(self.board_action.clone());
        }
        out
    }
}

/// upgrade_board 가 할 일을 파일을 쓰지 않고 미리 알려 준다. base 는 프로젝트 디렉터리다.
pub fn plan_upgrade(
    config_dir: &Path,
    base: &Path,
    opt: &UpgradeOptions,
) -> io::Result<UpgradePlan> {
    let c = check_upgrade(config_dir, base, opt)?;
    let mut actions = c.actions();
    if opt.notice && !actions.is_empty() && c.participants > 0 {
        actions.push(format!("참가자 {}명에게 갱신 공지", c.participants));
    }
    let up_to_date = actions.is_empty();
    if c.key_mismatch {
        actions.push(REKEY_ACTION.to_string());
    }
    Ok(UpgradePlan {
        from_format: c.from,
        to_format: LATEST_FORMAT,
        actions,
        up_to_date,
    })
}

/// 이전 버전으로 만든 게시판을 최신 형식으로 패치한다. 다시 실행해도 바뀌는 것이 없다.
pub fn upgrade_board(
    config_dir: &Path,
    base: &Path,
    opt: &UpgradeOptions,
) -> io::Result<UpgradeReport> {
    let mut rep = UpgradeReport {
        from_format: 0,
        to_format: LATEST_FORMAT,
        steps: Vec::new(),
        agent_files: Vec::new(),
        backup: String::new(),
        notice_id: 0,
        key_mismatch: false,
    };
    run_upgrade(config_dir, base, opt, &mut rep)?;
    Ok(rep)
}

/// upgrade_board 의 본체. 치명적 실패로 중단해도 그때까지의 단계가 rep 에 남는다.
fn run_upgrade(
    config_dir: &Path,
    base: &Path,
    opt: &UpgradeOptions,
    rep: &mut UpgradeReport,
) -> io::Result<()> {
    let c = check_upgrade(config_dir, base, opt)?;
    rep.from_format = c.from;
    let s = Store::new(c.root.clone());
    // 공지를 올릴 만큼 바뀌었는지(사용자 서명 공개키만 채운 경우는 제외).
    let mut changed = false;

    // 1. 디렉터리·main 방
    if !c.dirs.is_empty() {
        init_store(&c.base)?;
        rep.steps
            .push(format!("디렉터리 보장: {}", c.dirs.join(", ")));
        changed = true;
    }

    // 2. PROTOCOL.md
    let proto_path = c.root.join("PROTOCOL.md");
    if c.proto_missing {
        write_atomic(&proto_path, PROTOCOL_TEXT.as_bytes())?;
        rep.steps.push("PROTOCOL.md 작성".to_string());
        changed = true;
    } else if c.proto_differs {
        let old = fs::read(&proto_path)?;
        if old != PROTOCOL_TEXT.as_bytes() {
            let backup = backup_protocol(&c.root, &old).map_err(|e| {
                io::Error::new(e.kind(), format!("PROTOCOL.md 를 보관하지 못했습니다: {e}"))
            })?;
            write_atomic(&proto_path, PROTOCOL_TEXT.as_bytes())?;
            rep.backup = backup.to_string_lossy().into_owned();
            let file = backup
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            rep.steps.push(format!(
                "PROTOCOL.md 교체(백업: .agora/{BACKUP_SUBDIR}/{file})"
            ));
            changed = true;
        }
    }

    // 3. 지침 파일 블록. 한 파일이 실패해도 나머지는 처리한다.
    let block = agentfile::agent_block_for(opt.exe.as_deref());
    for a in &c.agents {
        if !a.call {
            rep.agent_files.push(FileResult::ok(a.name, a.skip_state));
            continue;
        }
        let state = match agentfile::upsert_block_opt(&a.path, &block, true) {
            Ok(state) => state,
            Err(e) => {
                rep.agent_files.push(FileResult::failed(a.name, &e));
                continue;
            }
        };
        rep.agent_files.push(FileResult::ok(a.name, state));
        match state {
            "갱신" | "추가" => {
                rep.steps.push(format!("{} 안내 블록 {state}", a.name));
                changed = true;
            }
            "생성" => {
                rep.steps.push(format!("{} 만들고 안내 블록 추가", a.name));
                changed = true;
            }
            _ => {}
        }
    }

    // 4. board.json. 형식 3 이면 다른 변경이 있을 때만 버전·시각을 갱신한다.
    // 서명 키 교체는 공지를 올릴 만한 변화(changed)로 치지 않는다.
    let mut rekeyed = false;
    let now = now_rfc3339();
    if !c.board_action.is_empty() {
        let mut info = BoardInfo {
            format: LATEST_FORMAT,
            agora_version: version().to_string(),
            upgraded: now,
            ..Default::default()
        };
        if let Some(cur) = &c.info {
            info.created = cur.created.clone();
            info.user_key = cur.user_key.clone();
        }
        rekeyed |= apply_rekey(config_dir, opt, &c, &mut info, rep);
        let warn = fill_user_key(config_dir, &mut info);
        write_board_info(&c.root, &info)?;
        rep.steps.push(c.board_action.clone());
        rep.steps.extend(warn);
        changed = true;
    } else if let Some(cur) = &c.info {
        if changed {
            let mut info = cur.clone();
            info.agora_version = version().to_string();
            info.upgraded = now;
            rekeyed |= apply_rekey(config_dir, opt, &c, &mut info, rep);
            let warn = fill_user_key(config_dir, &mut info);
            write_board_info(&c.root, &info)?;
            rep.steps.extend(warn);
        } else if cur.user_key.is_empty() {
            let mut info = cur.clone();
            match fill_user_key(config_dir, &mut info) {
                Some(warn) => rep.steps.push(warn),
                None => {
                    write_board_info(&c.root, &info)?;
                    rep.steps.push("사용자 서명 공개키 기록".to_string());
                }
            }
        } else if opt.rekey && c.key_mismatch {
            // 다른 변화가 없으면 버전·시각은 그대로 두고 user_key 만 바꾼다.
            let mut info = cur.clone();
            if apply_rekey(config_dir, opt, &c, &mut info, rep) {
                rekeyed = true;
                write_board_info(&c.root, &info)?;
            }
        }
    }
    rep.key_mismatch = c.key_mismatch && !rekeyed;

    // 5. 공지
    if opt.notice && changed {
        if let Ok(ms) = s.members() {
            if !ms.is_empty() {
                let (title, body) = render_upgrade_notice(&rep.steps);
                let mut n = Message {
                    from: SYSTEM_ID.to_string(),
                    kind: KIND_NOTE.to_string(),
                    room: ROOM_ALL.to_string(),
                    title,
                    body,
                    ..Default::default()
                };
                match s.add_message(&mut n) {
                    Ok(()) => {
                        rep.notice_id = n.id;
                        rep.steps.push(format!("갱신 공지 #{}", n.id));
                    }
                    Err(e) => rep
                        .steps
                        .push(format!("경고: 갱신 공지를 올리지 못했습니다: {e}")),
                }
            }
        }
    }
    Ok(())
}

/// rekey 가 요청됐고 서명 키가 다르면 info.user_key 를 이 PC 의 공개키로 바꾼다. 바꿨으면 `true` 다.
fn apply_rekey(
    config_dir: &Path,
    opt: &UpgradeOptions,
    c: &UpgradeCheck,
    info: &mut BoardInfo,
    rep: &mut UpgradeReport,
) -> bool {
    if !opt.rekey || !c.key_mismatch {
        return false;
    }
    match user_public_key(config_dir, true) {
        Ok(key) => {
            info.user_key = key;
            rep.steps.push(REKEY_STEP.to_string());
            true
        }
        Err(e) => {
            rep.steps
                .push(format!("경고: 서명 키를 교체하지 못했습니다: {e}"));
            false
        }
    }
}

/// info.user_key 가 비었으면 이 PC 의 공개키를 넣는다. 키를 만들지 못하면 경고 문구를 돌려준다.
fn fill_user_key(config_dir: &Path, info: &mut BoardInfo) -> Option<String> {
    if !info.user_key.is_empty() {
        return None;
    }
    match user_public_key(config_dir, true) {
        Ok(key) => {
            info.user_key = key;
            None
        }
        Err(e) => Some(format!(
            "경고: 사용자 서명 키를 만들지 못했습니다(앱의 사용자 지시에 필요): {e}"
        )),
    }
}

/// 교체할 PROTOCOL.md 를 `.agora/backup/PROTOCOL-YYYYMMDD-HHMMSS.md` 로 보관하고 그 경로를 돌려준다.
/// 같은 이름이 있으면 -2, -3 … 을 붙인다.
pub fn backup_protocol(root: &Path, old: &[u8]) -> io::Result<PathBuf> {
    let dir = root.join(BACKUP_SUBDIR);
    fs::create_dir_all(&dir)?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    for n in 1..1000 {
        let name = if n > 1 {
            format!("PROTOCOL-{stamp}-{n}.md")
        } else {
            format!("PROTOCOL-{stamp}.md")
        };
        let path = dir.join(name);
        let mut f = match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        let written = f.write_all(old).and_then(|()| f.flush());
        drop(f);
        if let Err(e) = written {
            let _ = fs::remove_file(&path);
            return Err(e);
        }
        return Ok(path);
    }
    Err(io::Error::other("백업 파일 이름을 정하지 못했습니다"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::agentfile::{agent_block_for, MARKER_END, MARKER_START};
    use crate::core::assets::EXE_HINT_PREFIX;
    use crate::core::store::Member;

    const OLD_PROTOCOL: &str = "# 옛 프로토콜\n";

    struct Fx {
        _tmp: tempfile::TempDir,
        /// 이 시험 전용 설정 디렉터리(서명 키 위치). 아직 만들지 않았다.
        cfg: PathBuf,
        /// 정규화된 프로젝트 디렉터리.
        base: PathBuf,
        /// `.agora` 경로.
        root: PathBuf,
    }

    fn fixture() -> Fx {
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("proj");
        fs::create_dir_all(&proj).unwrap();
        let base = normalize_board_path(&proj).unwrap();
        let root = base.join(BOARD_DIR_NAME);
        let cfg = tmp.path().join("cfg").join("agora");
        Fx {
            _tmp: tmp,
            cfg,
            base,
            root,
        }
    }

    /// board.json 없는 이전 형식 게시판(1: rooms/ 없음, 2: rooms/ 있음).
    fn legacy_board(fx: &Fx, format: i64) {
        init_store(&fx.base).unwrap();
        if format == 1 {
            fs::remove_dir_all(fx.root.join(ROOM_SUBDIR)).unwrap();
        }
    }

    /// init 으로 만든 최신 형식 게시판.
    fn latest_board(fx: &Fx) {
        init_board(&fx.cfg, &fx.base, &InitOptions::default()).unwrap();
    }

    fn add_member(fx: &Fx, id: &str) {
        let s = Store::new(fx.root.clone());
        s.save_member(&Member {
            id: id.to_string(),
            model: "claude-opus-5.5".to_string(),
            session: "abcd1234".to_string(),
            joined: "2026-01-01T00:00:00Z".to_string(),
            last_seen: "2026-01-01T00:00:00Z".to_string(),
            ..Default::default()
        })
        .unwrap();
    }

    /// 다른 PC 의 서명 키를 흉내 내는 공개키 문자열.
    fn other_key() -> String {
        let d = tempfile::tempdir().unwrap();
        user_public_key(d.path(), true).unwrap()
    }

    fn read_str(p: &Path) -> String {
        String::from_utf8(fs::read(p).unwrap()).unwrap()
    }

    fn strs(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn old_block() -> String {
        format!("{MARKER_START}\n옛 안내 내용\n{MARKER_END}")
    }

    fn opt_agents(mode: &str) -> UpgradeOptions {
        UpgradeOptions {
            agent_files: mode.to_string(),
            ..Default::default()
        }
    }

    fn states(rep: &UpgradeReport) -> Vec<(String, String)> {
        rep.agent_files
            .iter()
            .map(|f| (f.name.clone(), f.state.clone()))
            .collect()
    }

    fn is_backup_name(name: &str) -> bool {
        let Some(rest) = name
            .strip_prefix("PROTOCOL-")
            .and_then(|r| r.strip_suffix(".md"))
        else {
            return false;
        };
        let b = rest.as_bytes();
        b.len() >= 15
            && b[..8].iter().all(u8::is_ascii_digit)
            && b[8] == b'-'
            && b[9..15].iter().all(u8::is_ascii_digit)
            && (b.len() == 15 || (b[15] == b'-' && b[16..].iter().all(u8::is_ascii_digit)))
    }

    // ------------------------------------------------------------ init

    #[test]
    fn init_creates_new_board() {
        let fx = fixture();
        let rep = init_board(&fx.cfg, &fx.base, &InitOptions::default()).unwrap();
        assert!(rep.created);
        assert_eq!(rep.protocol, "작성");
        assert_eq!(rep.root, fx.root);
        assert!(rep.backup.is_empty());
        assert!(rep.agent_files.is_empty());
        assert_eq!(rep.from_format, 0);
        assert!(!rep.needs_upgrade);
        assert!(rep.warnings.is_empty(), "{:?}", rep.warnings);

        let info = read_board_info(&fx.root).unwrap().unwrap();
        assert_eq!(info.format, LATEST_FORMAT);
        assert_eq!(info.agora_version, version());
        assert!(!info.created.is_empty());
        assert_eq!(info.created, info.upgraded);
        assert_eq!(info.user_key, user_public_key(&fx.cfg, false).unwrap());
        assert_eq!(board_user_key(&fx.root), info.user_key);

        assert_eq!(read_str(&fx.root.join("PROTOCOL.md")), PROTOCOL_TEXT);
        let s = Store::new(fx.root.clone());
        assert!(s.room_exists(ROOM_MAIN));
        for sub in [MSG_SUBDIR, SEQ_SUBDIR, MEMBER_SUBDIR, ROOM_SUBDIR] {
            assert!(is_dir(&fx.root.join(sub)), "{sub}");
        }
    }

    #[test]
    fn init_report_serializes_for_the_app() {
        let fx = fixture();
        let rep = init_board(
            &fx.cfg,
            &fx.base,
            &InitOptions {
                agent_files: true,
                ..Default::default()
            },
        )
        .unwrap();
        let v = serde_json::to_value(&rep).unwrap();
        assert_eq!(v["created"], true);
        assert_eq!(v["protocol"], "작성");
        assert_eq!(v["agentFiles"].as_array().unwrap().len(), 3);
        assert_eq!(v["agentFiles"][0]["name"], "CLAUDE.md");
        assert!(v["agentFiles"][0].get("error").is_none());
        assert!(v.get("backup").is_none());
        assert!(v.get("root").is_none());
    }

    #[test]
    fn init_on_existing_board_keeps_protocol() {
        let fx = fixture();
        init_board(&fx.cfg, &fx.base, &InitOptions::default()).unwrap();
        fs::write(fx.root.join("PROTOCOL.md"), OLD_PROTOCOL).unwrap();
        let rep = init_board(&fx.cfg, &fx.base, &InitOptions::default()).unwrap();
        assert!(!rep.created);
        assert_eq!(rep.protocol, "유지(덮어쓰려면 --force)");
        assert!(rep.backup.is_empty());
        assert_eq!(rep.from_format, 3);
        assert!(!rep.needs_upgrade);
        assert_eq!(read_str(&fx.root.join("PROTOCOL.md")), OLD_PROTOCOL);
    }

    #[test]
    fn init_force_backs_up_different_protocol() {
        let fx = fixture();
        init_board(&fx.cfg, &fx.base, &InitOptions::default()).unwrap();
        fs::write(fx.root.join("PROTOCOL.md"), OLD_PROTOCOL).unwrap();
        let rep = init_board(
            &fx.cfg,
            &fx.base,
            &InitOptions {
                force: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(rep.protocol, "작성");
        let backup = PathBuf::from(&rep.backup);
        assert_eq!(backup.parent().unwrap(), fx.root.join(BACKUP_SUBDIR));
        assert!(is_backup_name(
            backup.file_name().unwrap().to_str().unwrap()
        ));
        assert_eq!(read_str(&backup), OLD_PROTOCOL);
        assert_eq!(read_str(&fx.root.join("PROTOCOL.md")), PROTOCOL_TEXT);
    }

    #[test]
    fn init_force_with_same_protocol_makes_no_backup() {
        let fx = fixture();
        init_board(&fx.cfg, &fx.base, &InitOptions::default()).unwrap();
        let rep = init_board(
            &fx.cfg,
            &fx.base,
            &InitOptions {
                force: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(rep.protocol, "작성");
        assert!(rep.backup.is_empty());
        assert!(!fx.root.join(BACKUP_SUBDIR).exists());
    }

    #[test]
    fn init_agent_files_with_and_without_exe() {
        let fx = fixture();
        let rep = init_board(
            &fx.cfg,
            &fx.base,
            &InitOptions {
                agent_files: true,
                ..Default::default()
            },
        )
        .unwrap();
        let names: Vec<_> = rep.agent_files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["CLAUDE.md", "AGENTS.md", "GEMINI.md"]);
        assert!(rep.agent_files.iter().all(|f| f.state == "생성"));
        for name in agentfile::AGENT_FILES {
            let got = read_str(&fx.base.join(name));
            assert_eq!(got, format!("{}\n", agent_block_for(None)));
            assert!(!got.contains(EXE_HINT_PREFIX));
        }

        // 같은 프로젝트에 다시 init 하면 변경 없음.
        let again = init_board(
            &fx.cfg,
            &fx.base,
            &InitOptions {
                agent_files: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(again.agent_files.iter().all(|f| f.state == "변경 없음"));

        // 경로 줄이 필요한 새 프로젝트.
        let fx2 = fixture();
        let exe = "C:\\tools\\agora.exe";
        let rep2 = init_board(
            &fx2.cfg,
            &fx2.base,
            &InitOptions {
                agent_files: true,
                exe: Some(exe.to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(rep2.agent_files.iter().all(|f| f.state == "생성"));
        for name in agentfile::AGENT_FILES {
            let got = read_str(&fx2.base.join(name));
            assert!(got.contains(&format!("{EXE_HINT_PREFIX}{exe}`")), "{got}");
        }
    }

    #[test]
    fn init_agent_file_failure_is_reported_per_file() {
        let fx = fixture();
        fs::create_dir(fx.base.join("CLAUDE.md")).unwrap();
        let rep = init_board(
            &fx.cfg,
            &fx.base,
            &InitOptions {
                agent_files: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(rep.agent_files[0].name, "CLAUDE.md");
        assert_eq!(rep.agent_files[0].state, "실패");
        assert!(!rep.agent_files[0].error.is_empty());
        assert_eq!(rep.agent_files[1].state, "생성");
        assert_eq!(rep.agent_files[2].state, "생성");
    }

    #[test]
    fn init_strips_trailing_board_dir() {
        let fx = fixture();
        let rep = init_board(
            &fx.cfg,
            &fx.base.join(BOARD_DIR_NAME),
            &InitOptions::default(),
        )
        .unwrap();
        assert!(rep.created);
        assert_eq!(rep.root, fx.root);
        assert!(fx.root.join(BOARD_FILE_NAME).is_file());
        assert!(!fx.root.join(BOARD_DIR_NAME).exists());
    }

    #[test]
    fn init_on_old_board_does_not_write_board_json() {
        for format in [1, 2] {
            let fx = fixture();
            legacy_board(&fx, format);
            let rep = init_board(&fx.cfg, &fx.base, &InitOptions::default()).unwrap();
            assert!(!rep.created);
            assert_eq!(rep.from_format, format);
            assert!(rep.needs_upgrade);
            assert!(!fx.root.join(BOARD_FILE_NAME).exists());
            assert!(rep.warnings.is_empty());
        }
    }

    #[test]
    fn init_fills_missing_user_key_on_current_board() {
        let fx = fixture();
        legacy_board(&fx, 2);
        write_board_info(
            &fx.root,
            &BoardInfo {
                format: 3,
                agora_version: "0.3.0".to_string(),
                ..Default::default()
            },
        )
        .unwrap();
        let rep = init_board(&fx.cfg, &fx.base, &InitOptions::default()).unwrap();
        assert!(!rep.needs_upgrade);
        assert_eq!(
            board_user_key(&fx.root),
            user_public_key(&fx.cfg, false).unwrap()
        );
    }

    // ------------------------------------------------------------ 형식 판별

    #[test]
    fn board_format_detection() {
        let fx = fixture();
        legacy_board(&fx, 1);
        assert_eq!(board_format(&fx.root).unwrap(), 1);
        legacy_board(&fx, 2);
        assert_eq!(board_format(&fx.root).unwrap(), 2);
        assert_eq!(read_board_info(&fx.root).unwrap(), None);

        write_board_info(
            &fx.root,
            &BoardInfo {
                format: 3,
                agora_version: version().to_string(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(board_format(&fx.root).unwrap(), 3);
        // board.json 이 있으면 rooms/ 가 없어도 board.json 을 따른다.
        fs::remove_dir_all(fx.root.join(ROOM_SUBDIR)).unwrap();
        assert_eq!(board_format(&fx.root).unwrap(), 3);
    }

    #[test]
    fn board_info_rejects_corrupt_files() {
        let fx = fixture();
        legacy_board(&fx, 2);
        let path = fx.root.join(BOARD_FILE_NAME);

        fs::write(&path, "{깨진 json").unwrap();
        let e = board_format(&fx.root).unwrap_err();
        assert!(
            e.to_string().contains("board.json 이 손상되었습니다"),
            "{e}"
        );

        fs::write(&path, r#"{"agora_version":"0.3.0"}"#).unwrap();
        let e = board_format(&fx.root).unwrap_err();
        assert!(
            e.to_string()
                .contains("format 값이 없거나 올바르지 않습니다"),
            "{e}"
        );

        fs::write(&path, r#"{"format":0}"#).unwrap();
        assert!(read_board_info(&fx.root).is_err());

        // null 값은 Go 처럼 기본값으로 받는다.
        fs::write(
            &path,
            r#"{"format":3,"agora_version":null,"user_key":null}"#,
        )
        .unwrap();
        let info = read_board_info(&fx.root).unwrap().unwrap();
        assert_eq!(info.format, 3);
        assert_eq!(info.user_key, "");
    }

    #[test]
    fn board_info_json_shape() {
        let fx = fixture();
        legacy_board(&fx, 2);
        write_board_info(
            &fx.root,
            &BoardInfo {
                format: 3,
                agora_version: "1.2.3".to_string(),
                ..Default::default()
            },
        )
        .unwrap();
        // 비어 있는 created·upgraded·user_key 는 쓰지 않는다.
        assert_eq!(
            read_str(&fx.root.join(BOARD_FILE_NAME)),
            "{\n  \"format\": 3,\n  \"agora_version\": \"1.2.3\"\n}"
        );
    }

    #[test]
    fn ensure_board_user_key_behaviour() {
        let fx = fixture();
        legacy_board(&fx, 2);
        // board.json 이 없으면 아무것도 하지 않는다.
        assert!(!ensure_board_user_key(&fx.cfg, &fx.root).unwrap());
        assert!(!fx.cfg.exists());

        write_board_info(
            &fx.root,
            &BoardInfo {
                format: 3,
                agora_version: version().to_string(),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(ensure_board_user_key(&fx.cfg, &fx.root).unwrap());
        assert_eq!(
            board_user_key(&fx.root),
            user_public_key(&fx.cfg, false).unwrap()
        );
        assert!(!ensure_board_user_key(&fx.cfg, &fx.root).unwrap());
    }

    // ------------------------------------------------------------ plan_upgrade

    #[test]
    fn plan_format1_and_does_not_write() {
        let fx = fixture();
        legacy_board(&fx, 1);
        let plan = plan_upgrade(&fx.cfg, &fx.base, &UpgradeOptions::default()).unwrap();
        assert_eq!(plan.from_format, 1);
        assert_eq!(plan.to_format, 3);
        assert!(!plan.up_to_date);
        assert_eq!(
            plan.actions,
            strs(&[
                "디렉터리 보장: rooms/, main 방",
                "PROTOCOL.md 작성",
                "board.json 기록(형식 1 → 3)",
            ])
        );
        // 계획은 파일을 쓰지 않고 서명 키도 만들지 않는다.
        assert!(!fx.root.join(ROOM_SUBDIR).exists());
        assert!(!fx.root.join("PROTOCOL.md").exists());
        assert!(!fx.root.join(BOARD_FILE_NAME).exists());
        assert!(!fx.root.join(BACKUP_SUBDIR).exists());
        assert!(!fx.cfg.exists());
    }

    #[test]
    fn plan_format2_with_old_protocol() {
        let fx = fixture();
        legacy_board(&fx, 2);
        fs::write(fx.root.join("PROTOCOL.md"), OLD_PROTOCOL).unwrap();
        let plan = plan_upgrade(&fx.cfg, &fx.base, &UpgradeOptions::default()).unwrap();
        assert_eq!(plan.from_format, 2);
        assert_eq!(
            plan.actions,
            strs(&[
                "PROTOCOL.md 를 최신으로 교체(기존 파일은 .agora/backup/ 에 보관)",
                "board.json 기록(형식 2 → 3)",
            ])
        );
        assert_eq!(read_str(&fx.root.join("PROTOCOL.md")), OLD_PROTOCOL);
    }

    #[test]
    fn plan_up_to_date_board_has_no_actions() {
        let fx = fixture();
        latest_board(&fx);
        add_member(&fx, "claude-opus-5.5@abcd1234");
        let plan = plan_upgrade(
            &fx.cfg,
            &fx.base,
            &UpgradeOptions {
                notice: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(plan.from_format, 3);
        assert!(plan.up_to_date);
        assert!(plan.actions.is_empty());
    }

    #[test]
    fn plan_adds_notice_action_for_participants() {
        let fx = fixture();
        legacy_board(&fx, 2);
        add_member(&fx, "claude-opus-5.5@abcd1234");
        add_member(&fx, "gpt-5@ffff0000");
        let with = plan_upgrade(
            &fx.cfg,
            &fx.base,
            &UpgradeOptions {
                notice: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(with.actions.last().unwrap(), "참가자 2명에게 갱신 공지");
        let without = plan_upgrade(&fx.cfg, &fx.base, &UpgradeOptions::default()).unwrap();
        assert!(!without.actions.iter().any(|a| a.contains("갱신 공지")));
    }

    #[test]
    fn plan_agent_file_modes() {
        let fx = fixture();
        latest_board(&fx);
        fs::write(
            fx.base.join("CLAUDE.md"),
            format!("# 프로젝트\n\n{}\n", old_block()),
        )
        .unwrap();
        fs::write(fx.base.join("AGENTS.md"), "# 기존 AGENTS\n").unwrap();

        let existing = plan_upgrade(&fx.cfg, &fx.base, &opt_agents("existing")).unwrap();
        assert_eq!(existing.actions, strs(&["CLAUDE.md 안내 블록 갱신"]));
        assert!(!existing.up_to_date);
        let default_mode = plan_upgrade(&fx.cfg, &fx.base, &UpgradeOptions::default()).unwrap();
        assert_eq!(default_mode, existing);

        let all = plan_upgrade(&fx.cfg, &fx.base, &opt_agents("all")).unwrap();
        assert_eq!(
            all.actions,
            strs(&[
                "CLAUDE.md 안내 블록 갱신",
                "AGENTS.md 안내 블록 추가",
                "GEMINI.md 만들고 안내 블록 추가",
            ])
        );

        let none = plan_upgrade(&fx.cfg, &fx.base, &opt_agents("none")).unwrap();
        assert!(none.up_to_date);
        assert!(none.actions.is_empty());
    }

    #[test]
    fn plan_ignores_exe_only_block_difference() {
        let fx = fixture();
        latest_board(&fx);
        let with_exe = agent_block_for(Some("C:\\a\\agora.exe"));
        fs::write(fx.base.join("CLAUDE.md"), format!("{with_exe}\n")).unwrap();
        for exe in [Some("D:\\b\\agora.exe".to_string()), None] {
            let plan = plan_upgrade(
                &fx.cfg,
                &fx.base,
                &UpgradeOptions {
                    exe,
                    ..Default::default()
                },
            )
            .unwrap();
            assert!(plan.up_to_date, "{plan:?}");
            assert!(plan.actions.is_empty());
        }
    }

    #[test]
    fn plan_key_mismatch_is_optional_action() {
        let fx = fixture();
        latest_board(&fx);
        let mut info = read_board_info(&fx.root).unwrap().unwrap();
        info.user_key = other_key();
        write_board_info(&fx.root, &info).unwrap();

        let plan = plan_upgrade(&fx.cfg, &fx.base, &UpgradeOptions::default()).unwrap();
        assert_eq!(plan.actions, strs(&[REKEY_ACTION]));
        assert!(plan.up_to_date);

        // 다른 할 일이 있으면 그 행동 뒤에 붙고, up_to_date 는 다른 행동만으로 판단한다.
        fs::write(fx.root.join("PROTOCOL.md"), OLD_PROTOCOL).unwrap();
        let plan = plan_upgrade(&fx.cfg, &fx.base, &UpgradeOptions::default()).unwrap();
        assert!(!plan.up_to_date);
        assert_eq!(plan.actions.len(), 2);
        assert_eq!(plan.actions.last().unwrap(), REKEY_ACTION);
    }

    #[test]
    fn plan_key_missing_on_this_pc_counts_as_mismatch() {
        let fx = fixture();
        legacy_board(&fx, 2);
        fs::write(fx.root.join("PROTOCOL.md"), PROTOCOL_TEXT).unwrap();
        write_board_info(
            &fx.root,
            &BoardInfo {
                format: 3,
                agora_version: version().to_string(),
                user_key: other_key(),
                ..Default::default()
            },
        )
        .unwrap();
        let plan = plan_upgrade(&fx.cfg, &fx.base, &UpgradeOptions::default()).unwrap();
        assert_eq!(plan.actions, strs(&[REKEY_ACTION]));
        assert!(plan.up_to_date);
        // 계획은 키를 만들지 않는다.
        assert!(!fx.cfg.exists());
    }

    #[test]
    fn plan_and_upgrade_reject_invalid_inputs() {
        let fx = fixture();
        latest_board(&fx);
        let e = plan_upgrade(&fx.cfg, &fx.base, &opt_agents("bogus")).unwrap_err();
        assert_eq!(
            e.to_string(),
            "지침 파일 모드가 올바르지 않습니다: \"bogus\" (existing, all, none 중 하나)"
        );
        assert!(upgrade_board(&fx.cfg, &fx.base, &opt_agents("bogus")).is_err());

        // 더 새로운 형식
        write_board_info(
            &fx.root,
            &BoardInfo {
                format: LATEST_FORMAT + 1,
                agora_version: "9.9.9".to_string(),
                ..Default::default()
            },
        )
        .unwrap();
        let want = "이 게시판은 더 새로운 agora 로 만들어졌습니다(형식 4, 이 agora 는 형식 3 까지). agora 를 업데이트하세요";
        assert_eq!(
            plan_upgrade(&fx.cfg, &fx.base, &UpgradeOptions::default())
                .unwrap_err()
                .to_string(),
            want
        );
        assert_eq!(
            upgrade_board(&fx.cfg, &fx.base, &UpgradeOptions::default())
                .unwrap_err()
                .to_string(),
            want
        );

        // 게시판 없음
        let empty = tempfile::tempdir().unwrap();
        let e = plan_upgrade(&fx.cfg, empty.path(), &UpgradeOptions::default()).unwrap_err();
        assert!(e.to_string().contains("게시판을 찾을 수 없습니다"), "{e}");
        assert!(
            e.to_string().contains("agora init 을 먼저 실행하세요"),
            "{e}"
        );
    }

    // ------------------------------------------------------------ upgrade_board

    #[test]
    fn upgrade_format1_to_3() {
        let fx = fixture();
        legacy_board(&fx, 1);
        let rep = upgrade_board(&fx.cfg, &fx.base, &UpgradeOptions::default()).unwrap();
        assert_eq!((rep.from_format, rep.to_format), (1, 3));
        assert_eq!(
            rep.steps,
            strs(&[
                "디렉터리 보장: rooms/, main 방",
                "PROTOCOL.md 작성",
                "board.json 기록(형식 1 → 3)",
            ])
        );
        for sub in [MSG_SUBDIR, SEQ_SUBDIR, MEMBER_SUBDIR, ROOM_SUBDIR] {
            assert!(is_dir(&fx.root.join(sub)), "{sub}");
        }
        assert!(Store::new(fx.root.clone()).room_exists(ROOM_MAIN));
        assert_eq!(board_format(&fx.root).unwrap(), 3);
        assert_eq!(read_str(&fx.root.join("PROTOCOL.md")), PROTOCOL_TEXT);
        assert!(rep.backup.is_empty());
        assert!(!rep.key_mismatch);
        assert_eq!(rep.notice_id, 0);
        assert_eq!(rep.agent_files.len(), 3);
        assert!(rep.agent_files.iter().all(|f| f.state == "없음(건너뜀)"));
        let info = read_board_info(&fx.root).unwrap().unwrap();
        assert_eq!(info.format, 3);
        assert_eq!(info.agora_version, version());
        assert!(!info.upgraded.is_empty());
        assert_eq!(info.user_key, user_public_key(&fx.cfg, false).unwrap());
    }

    #[test]
    fn upgrade_format2_to_3() {
        let fx = fixture();
        legacy_board(&fx, 2);
        let rep = upgrade_board(&fx.cfg, &fx.base, &UpgradeOptions::default()).unwrap();
        assert_eq!((rep.from_format, rep.to_format), (2, 3));
        assert_eq!(
            rep.steps,
            strs(&["PROTOCOL.md 작성", "board.json 기록(형식 2 → 3)"])
        );
        let info = read_board_info(&fx.root).unwrap().unwrap();
        assert_eq!(info.format, 3);
        assert_eq!(info.agora_version, version());
        assert_eq!(info.user_key, user_public_key(&fx.cfg, false).unwrap());
        assert_eq!(read_str(&fx.root.join("PROTOCOL.md")), PROTOCOL_TEXT);
    }

    #[test]
    fn upgrade_twice_changes_nothing_the_second_time() {
        let fx = fixture();
        legacy_board(&fx, 2);
        add_member(&fx, "claude-opus-5.5@abcd1234");
        fs::write(fx.root.join("PROTOCOL.md"), OLD_PROTOCOL).unwrap();
        fs::write(fx.base.join("CLAUDE.md"), format!("{}\n", old_block())).unwrap();
        let opt = UpgradeOptions {
            agent_files: "all".to_string(),
            notice: true,
            ..Default::default()
        };

        let first = upgrade_board(&fx.cfg, &fx.base, &opt).unwrap();
        assert!(!first.steps.is_empty());
        assert_ne!(first.notice_id, 0);

        let second = upgrade_board(&fx.cfg, &fx.base, &opt).unwrap();
        assert_eq!(second.from_format, 3);
        assert!(second.steps.is_empty(), "{:?}", second.steps);
        assert_eq!(second.notice_id, 0);
        assert!(second.backup.is_empty());
        assert_eq!(second.agent_files.len(), 3);
        assert!(second.agent_files.iter().all(|f| f.state == "변경 없음"));

        let plan = plan_upgrade(&fx.cfg, &fx.base, &opt).unwrap();
        assert!(plan.up_to_date);
        assert!(plan.actions.is_empty());
        // 공지는 한 번만 올라간다.
        let (msgs, _) = Store::new(fx.root.clone()).scan(0).unwrap();
        assert_eq!(msgs.len(), 1);
    }

    #[test]
    fn upgrade_backs_up_old_protocol() {
        let fx = fixture();
        legacy_board(&fx, 2);
        fs::write(fx.root.join("PROTOCOL.md"), OLD_PROTOCOL).unwrap();
        let rep = upgrade_board(&fx.cfg, &fx.base, &UpgradeOptions::default()).unwrap();
        let backup = PathBuf::from(&rep.backup);
        assert_eq!(backup.parent().unwrap(), fx.root.join(BACKUP_SUBDIR));
        let name = backup.file_name().unwrap().to_str().unwrap().to_string();
        assert!(is_backup_name(&name), "{name}");
        assert_eq!(read_str(&backup), OLD_PROTOCOL);
        assert_eq!(read_str(&fx.root.join("PROTOCOL.md")), PROTOCOL_TEXT);
        assert_eq!(
            rep.steps,
            vec![
                format!("PROTOCOL.md 교체(백업: .agora/backup/{name})"),
                "board.json 기록(형식 2 → 3)".to_string(),
            ]
        );
        let count = fs::read_dir(fx.root.join(BACKUP_SUBDIR)).unwrap().count();
        assert_eq!(count, 1);
    }

    #[test]
    fn upgrade_posts_notice_to_participants() {
        let fx = fixture();
        legacy_board(&fx, 2);
        add_member(&fx, "claude-opus-5.5@abcd1234");
        let rep = upgrade_board(
            &fx.cfg,
            &fx.base,
            &UpgradeOptions {
                notice: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_ne!(rep.notice_id, 0);
        assert_eq!(
            rep.steps.last().unwrap(),
            &format!("갱신 공지 #{}", rep.notice_id)
        );
        let before_notice = &rep.steps[..rep.steps.len() - 1];
        let (title, body) = render_upgrade_notice(before_notice);

        let m = Store::new(fx.root.clone())
            .load_message(rep.notice_id)
            .unwrap();
        assert_eq!(m.from, SYSTEM_ID);
        assert_eq!(m.kind, KIND_NOTE);
        assert_eq!(m.room, ROOM_ALL);
        assert_eq!(m.title, title);
        assert_eq!(m.body, body);
        assert!(m.sig.is_empty());
        assert!(m.body.contains("board.json 기록(형식 2 → 3)"));
    }

    #[test]
    fn upgrade_without_notice_option_or_participants_posts_nothing() {
        // notice=false
        let fx = fixture();
        legacy_board(&fx, 2);
        add_member(&fx, "claude-opus-5.5@abcd1234");
        let rep = upgrade_board(&fx.cfg, &fx.base, &UpgradeOptions::default()).unwrap();
        assert_eq!(rep.notice_id, 0);
        assert!(Store::new(fx.root.clone()).scan(0).unwrap().0.is_empty());

        // 참가자 없음
        let fx = fixture();
        legacy_board(&fx, 2);
        let rep = upgrade_board(
            &fx.cfg,
            &fx.base,
            &UpgradeOptions {
                notice: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(rep.notice_id, 0);
        assert!(!rep.steps.iter().any(|s| s.starts_with("갱신 공지")));
        assert!(Store::new(fx.root.clone()).scan(0).unwrap().0.is_empty());
    }

    #[test]
    fn upgrade_only_fills_user_key_without_notice() {
        let fx = fixture();
        latest_board(&fx);
        add_member(&fx, "claude-opus-5.5@abcd1234");
        write_board_info(
            &fx.root,
            &BoardInfo {
                format: 3,
                agora_version: "0.0.1".to_string(),
                created: "2020-01-01T00:00:00Z".to_string(),
                upgraded: "2020-01-02T00:00:00Z".to_string(),
                user_key: String::new(),
            },
        )
        .unwrap();
        let rep = upgrade_board(
            &fx.cfg,
            &fx.base,
            &UpgradeOptions {
                notice: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(rep.steps, strs(&["사용자 서명 공개키 기록"]));
        assert_eq!(rep.notice_id, 0);
        let info = read_board_info(&fx.root).unwrap().unwrap();
        assert_eq!(info.user_key, user_public_key(&fx.cfg, false).unwrap());
        // 공개키만 채우므로 버전·시각은 그대로다.
        assert_eq!(info.agora_version, "0.0.1");
        assert_eq!(info.upgraded, "2020-01-02T00:00:00Z");
        assert_eq!(info.created, "2020-01-01T00:00:00Z");
    }

    #[test]
    fn upgrade_keeps_foreign_key_unless_rekey() {
        let fx = fixture();
        latest_board(&fx);
        add_member(&fx, "claude-opus-5.5@abcd1234");
        let foreign = other_key();
        let stale = BoardInfo {
            format: 3,
            agora_version: "0.0.1".to_string(),
            created: "2020-01-01T00:00:00Z".to_string(),
            upgraded: "2020-01-02T00:00:00Z".to_string(),
            user_key: foreign.clone(),
        };
        write_board_info(&fx.root, &stale).unwrap();

        // rekey 없이: 키를 그대로 두고 key_mismatch 로 알린다.
        let opt = UpgradeOptions {
            notice: true,
            ..Default::default()
        };
        let rep = upgrade_board(&fx.cfg, &fx.base, &opt).unwrap();
        assert!(rep.key_mismatch);
        assert!(rep.steps.is_empty());
        assert_eq!(read_board_info(&fx.root).unwrap().unwrap(), stale);

        // rekey: 키만 바꾸고 버전·시각은 그대로, 공지도 없다.
        let rep = upgrade_board(
            &fx.cfg,
            &fx.base,
            &UpgradeOptions {
                rekey: true,
                ..opt.clone()
            },
        )
        .unwrap();
        assert!(!rep.key_mismatch);
        assert_eq!(rep.steps, strs(&[REKEY_STEP]));
        assert_eq!(rep.notice_id, 0);
        let info = read_board_info(&fx.root).unwrap().unwrap();
        assert_eq!(info.user_key, user_public_key(&fx.cfg, false).unwrap());
        assert_ne!(info.user_key, foreign);
        assert_eq!(info.agora_version, "0.0.1");
        assert_eq!(info.upgraded, "2020-01-02T00:00:00Z");

        // 그 뒤에는 바뀔 것이 없다.
        let rep = upgrade_board(&fx.cfg, &fx.base, &UpgradeOptions { rekey: true, ..opt }).unwrap();
        assert!(rep.steps.is_empty());
        assert!(!rep.key_mismatch);
    }

    #[test]
    fn upgrade_rekey_together_with_other_changes() {
        let fx = fixture();
        latest_board(&fx);
        let mut info = read_board_info(&fx.root).unwrap().unwrap();
        info.agora_version = "0.0.1".to_string();
        info.user_key = other_key();
        write_board_info(&fx.root, &info).unwrap();
        fs::write(fx.root.join("PROTOCOL.md"), OLD_PROTOCOL).unwrap();

        let rep = upgrade_board(
            &fx.cfg,
            &fx.base,
            &UpgradeOptions {
                rekey: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(rep.steps.iter().any(|s| s == REKEY_STEP));
        assert!(!rep.key_mismatch);
        let info = read_board_info(&fx.root).unwrap().unwrap();
        assert_eq!(info.agora_version, version());
        assert_eq!(info.user_key, user_public_key(&fx.cfg, false).unwrap());
    }

    #[test]
    fn upgrade_agent_file_modes() {
        const AGENTS_ORIG: &str = "# 기존 AGENTS\n\n내 규칙\n";
        let setup = || {
            let fx = fixture();
            latest_board(&fx);
            fs::write(
                fx.base.join("CLAUDE.md"),
                format!("# 프로젝트\n\n{}\n", old_block()),
            )
            .unwrap();
            fs::write(fx.base.join("AGENTS.md"), AGENTS_ORIG).unwrap();
            fx
        };
        let state = |name: &str, s: &str| (name.to_string(), s.to_string());

        // existing: 블록이 있는 파일만 갱신
        let fx = setup();
        let rep = upgrade_board(&fx.cfg, &fx.base, &opt_agents("existing")).unwrap();
        let claude = read_str(&fx.base.join("CLAUDE.md"));
        assert!(claude.contains(&agent_block_for(None)));
        assert!(!claude.contains("옛 안내 내용"));
        assert!(claude.starts_with("# 프로젝트\n"));
        assert_eq!(read_str(&fx.base.join("AGENTS.md")), AGENTS_ORIG);
        assert!(!fx.base.join("GEMINI.md").exists());
        assert_eq!(
            states(&rep),
            vec![
                state("CLAUDE.md", "갱신"),
                state("AGENTS.md", "블록 없음(건너뜀)"),
                state("GEMINI.md", "없음(건너뜀)"),
            ]
        );
        assert_eq!(rep.steps, strs(&["CLAUDE.md 안내 블록 갱신"]));

        // all: 세 파일 모두
        let fx = setup();
        let rep = upgrade_board(&fx.cfg, &fx.base, &opt_agents("all")).unwrap();
        for name in agentfile::AGENT_FILES {
            assert!(read_str(&fx.base.join(name)).contains(&agent_block_for(None)));
        }
        assert!(read_str(&fx.base.join("AGENTS.md")).starts_with(AGENTS_ORIG));
        assert_eq!(
            states(&rep),
            vec![
                state("CLAUDE.md", "갱신"),
                state("AGENTS.md", "추가"),
                state("GEMINI.md", "생성"),
            ]
        );
        assert_eq!(
            rep.steps,
            strs(&[
                "CLAUDE.md 안내 블록 갱신",
                "AGENTS.md 안내 블록 추가",
                "GEMINI.md 만들고 안내 블록 추가",
            ])
        );
        // 한 번 더 실행하면 변경 없음.
        let again = upgrade_board(&fx.cfg, &fx.base, &opt_agents("all")).unwrap();
        assert!(again.steps.is_empty());
        assert!(again.agent_files.iter().all(|f| f.state == "변경 없음"));

        // none: 건드리지 않음
        let fx = setup();
        let rep = upgrade_board(&fx.cfg, &fx.base, &opt_agents("none")).unwrap();
        let claude = read_str(&fx.base.join("CLAUDE.md"));
        assert!(claude.contains("옛 안내 내용"));
        assert!(!claude.contains(&agent_block_for(None)));
        assert_eq!(read_str(&fx.base.join("AGENTS.md")), AGENTS_ORIG);
        assert!(!fx.base.join("GEMINI.md").exists());
        assert_eq!(rep.agent_files.len(), 3);
        assert!(rep.agent_files.iter().all(|f| f.state == "건너뜀"));
        assert!(rep.steps.is_empty());
    }

    #[test]
    fn upgrade_ignores_exe_only_difference_but_writes_exe_in_new_files() {
        let fx = fixture();
        latest_board(&fx);
        let with_exe = agent_block_for(Some("C:\\a\\agora.exe"));
        fs::write(fx.base.join("CLAUDE.md"), format!("{with_exe}\n")).unwrap();
        let exe = "D:\\b\\agora.exe";
        let rep = upgrade_board(
            &fx.cfg,
            &fx.base,
            &UpgradeOptions {
                agent_files: "all".to_string(),
                exe: Some(exe.to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        // 경로 줄만 다른 CLAUDE.md 는 그대로, 새로 만드는 파일에는 새 경로가 들어간다.
        assert_eq!(rep.agent_files[0].state, "변경 없음");
        assert!(read_str(&fx.base.join("CLAUDE.md")).contains("C:\\a\\agora.exe"));
        assert_eq!(rep.agent_files[1].state, "생성");
        assert!(read_str(&fx.base.join("AGENTS.md")).contains(&format!("{EXE_HINT_PREFIX}{exe}`")));
    }

    #[test]
    fn upgrade_agent_file_failure_is_per_file() {
        let fx = fixture();
        latest_board(&fx);
        fs::create_dir(fx.base.join("CLAUDE.md")).unwrap();
        let rep = upgrade_board(&fx.cfg, &fx.base, &opt_agents("all")).unwrap();
        assert_eq!(rep.agent_files[0].name, "CLAUDE.md");
        assert_eq!(rep.agent_files[0].state, "실패");
        assert!(!rep.agent_files[0].error.is_empty());
        assert_eq!(rep.agent_files[1].state, "생성");
        assert_eq!(rep.agent_files[2].state, "생성");
        assert_eq!(
            rep.steps,
            strs(&[
                "AGENTS.md 만들고 안내 블록 추가",
                "GEMINI.md 만들고 안내 블록 추가",
            ])
        );
    }

    #[test]
    fn upgrade_report_serializes_for_the_app() {
        let fx = fixture();
        legacy_board(&fx, 2);
        add_member(&fx, "claude-opus-5.5@abcd1234");
        let rep = upgrade_board(
            &fx.cfg,
            &fx.base,
            &UpgradeOptions {
                notice: true,
                ..Default::default()
            },
        )
        .unwrap();
        let v = serde_json::to_value(&rep).unwrap();
        assert_eq!(v["fromFormat"], 2);
        assert_eq!(v["toFormat"], 3);
        assert!(v["steps"].is_array());
        assert!(v["agentFiles"].is_array());
        assert_eq!(v["noticeId"], rep.notice_id);
        assert!(v.get("backup").is_none());
        assert!(v.get("keyMismatch").is_none());

        let plan = plan_upgrade(&fx.cfg, &fx.base, &UpgradeOptions::default()).unwrap();
        let v = serde_json::to_value(&plan).unwrap();
        assert_eq!(v["upToDate"], true);
        assert_eq!(v["actions"], serde_json::json!([]));
    }

    // ------------------------------------------------------------ backup_protocol

    #[test]
    fn backup_protocol_never_overwrites() {
        let fx = fixture();
        fs::create_dir_all(&fx.root).unwrap();
        let a = backup_protocol(&fx.root, b"first").unwrap();
        let b = backup_protocol(&fx.root, b"second").unwrap();
        assert_ne!(a, b);
        assert_eq!(a.parent().unwrap(), fx.root.join(BACKUP_SUBDIR));
        assert!(is_backup_name(a.file_name().unwrap().to_str().unwrap()));
        assert!(is_backup_name(b.file_name().unwrap().to_str().unwrap()));
        assert_eq!(fs::read(&a).unwrap(), b"first");
        assert_eq!(fs::read(&b).unwrap(), b"second");
    }

    #[test]
    fn normalize_agent_mode_values() {
        assert_eq!(normalize_agent_mode(""), Ok(AGENT_FILES_EXISTING));
        assert_eq!(normalize_agent_mode("existing"), Ok(AGENT_FILES_EXISTING));
        assert_eq!(normalize_agent_mode("all"), Ok(AGENT_FILES_ALL));
        assert_eq!(normalize_agent_mode("none"), Ok(AGENT_FILES_NONE));
        assert!(normalize_agent_mode("ALL").is_err());
    }
}
