//! 게시판 저장 구조와 규칙(Go CLI 의 store.go·rooms.go 일부와 같은 동작).
//!
//! ```text
//! .agora/
//!   PROTOCOL.md          AI 세션이 따를 협업 규칙
//!   seq/000012           글 번호 예약 표식(빈 파일). create_new 로 만들어 번호 충돌을 막는다.
//!   msgs/000012.json     글 본문. 임시 파일에 쓴 뒤 이름을 바꿔 완성된 파일만 보이게 한다.
//!   members/<ID>.json    참가자 정보·참가한 방·읽음 위치
//!   rooms/<방>.json      방(주제별 대화 공간)의 이름과 주제 설명
//! ```
//!
//! 글은 한 번 쓰면 바꾸지 않는다(append-only). 글 번호는 방과 관계없이 게시판 전체에서 하나로 이어진다.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use ed25519_dalek::SigningKey;
use serde::{Deserialize, Deserializer, Serialize};

use crate::core::fsutil::{now_rfc3339, read_retry, write_atomic};
use crate::core::sign::sign_message;

pub const BOARD_DIR_NAME: &str = ".agora";
pub const MSG_SUBDIR: &str = "msgs";
pub const SEQ_SUBDIR: &str = "seq";
pub const MEMBER_SUBDIR: &str = "members";
pub const ROOM_SUBDIR: &str = "rooms";

/// 번호는 예약됐지만 본문 파일이 아직 없는 글을 "작성 중"으로 보는 시간.
/// 이 시간이 지나도 파일이 없으면 작성이 실패한 것으로 보고 건너뛴다.
pub const PENDING_GRACE: Duration = Duration::from_secs(30);

/// 기본 방. 방 정보가 없는 글·참가자도 이 방으로 본다.
pub const ROOM_MAIN: &str = "main";
/// 글: 모든 방에 보내는 공지, 참가자: 모든 방을 본다.
pub const ROOM_ALL: &str = "all";
pub const MAIN_TOPIC: &str = "기본 방";

pub const KIND_WORK: &str = "work";
pub const KIND_QUESTION: &str = "question";
pub const KIND_NOTE: &str = "note";
pub const KIND_FEEDBACK: &str = "feedback";
pub const KIND_ANSWER: &str = "answer";
pub const KIND_REPLY: &str = "reply";
pub const KIND_LESSON: &str = "lesson";
pub const KIND_RESOLVE: &str = "resolve";
/// 받은 글에 대한 확인 응답(무엇을 할지 한 줄). 받는 쪽을 깨우지 않고 답글 수에도 넣지 않는다.
pub const KIND_ACK: &str = "ack";
/// 사용자 지시(앱에서만 만든다).
pub const KIND_DIRECTIVE: &str = "directive";

/// 사용자 글의 보낸 사람(예약어). 참가자 ID(모델@세션)가 될 수 없다.
pub const USER_ID: &str = "user";
/// 게시판 시스템 글(갱신 공지 등)의 보낸 사람.
pub const SYSTEM_ID: &str = "agora";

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

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Message {
    #[serde(default, deserialize_with = "null_default")]
    pub id: i64,
    #[serde(default, deserialize_with = "null_default")]
    pub thread: i64,
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "is_zero"
    )]
    pub reply_to: i64,
    /// 비어 있으면 main.
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub room: String,
    #[serde(default, deserialize_with = "null_default")]
    pub from: String,
    /// 비어 있으면 방의 모두에게.
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub to: Vec<String>,
    #[serde(default, deserialize_with = "null_default")]
    pub kind: String,
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub title: String,
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub files: Vec<String>,
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub body: String,
    #[serde(default, deserialize_with = "null_default")]
    pub time: String,
    /// 사용자 글의 Ed25519 서명(base64 표준 인코딩).
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub sig: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Member {
    #[serde(default, deserialize_with = "null_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_default")]
    pub model: String,
    #[serde(default, deserialize_with = "null_default")]
    pub session: String,
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub focus: String,
    /// 참가한 방. 비어 있으면 main, all 이면 모든 방.
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub rooms: Vec<String>,
    #[serde(default, deserialize_with = "null_default")]
    pub joined: String,
    #[serde(default, deserialize_with = "null_default")]
    pub last_seen: String,
    /// active | waiting
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub state: String,
    /// 이 번호까지 읽음.
    #[serde(default, deserialize_with = "null_default")]
    pub cursor: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Room {
    #[serde(default, deserialize_with = "null_default")]
    pub name: String,
    #[serde(
        default,
        deserialize_with = "null_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub topic: String,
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
    pub created_by: String,
}

#[derive(Debug, Clone)]
pub struct Store {
    /// `.agora` 디렉터리 경로.
    pub root: PathBuf,
}

/// 프로젝트 디렉터리 아래에 `.agora` 구조를 만든다. 기본 방 main 의 정보 파일이 없으면 만든다.
pub fn init_store(project_dir: &Path) -> io::Result<Store> {
    let root = project_dir.join(BOARD_DIR_NAME);
    for sub in [MSG_SUBDIR, SEQ_SUBDIR, MEMBER_SUBDIR, ROOM_SUBDIR] {
        fs::create_dir_all(root.join(sub))?;
    }
    let s = Store::new(root);
    if let Err(e) = fs::metadata(s.room_path(ROOM_MAIN)) {
        if e.kind() == io::ErrorKind::NotFound {
            s.save_room(&Room {
                name: ROOM_MAIN.to_string(),
                topic: MAIN_TOPIC.to_string(),
                created: now_rfc3339(),
                ..Default::default()
            })?;
        }
    }
    Ok(s)
}

/// 글 번호를 파일 이름용 6자리 문자열로 만든다.
pub fn fmt_id(n: i64) -> String {
    format!("{n:06}")
}

/// 디렉터리 항목을 (이름, 디렉터리 여부) 로 이름순으로 돌려준다(Go os.ReadDir 와 같은 순서).
/// UTF-8 이 아닌 이름은 어차피 형식 검사에서 걸러지므로 건너뛴다.
fn read_dir_sorted(dir: &Path) -> io::Result<Vec<(String, bool)>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        out.push((name, is_dir));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

impl Store {
    pub fn new(root: impl Into<PathBuf>) -> Store {
        Store { root: root.into() }
    }

    /// 예약된 글 번호를 오름차순으로 돌려준다. 숫자가 아니거나 0 이하인 이름과 디렉터리는 무시한다.
    pub fn seq_ids(&self) -> io::Result<Vec<i64>> {
        let entries = read_dir_sorted(&self.root.join(SEQ_SUBDIR))?;
        let mut ids: Vec<i64> = entries
            .iter()
            .filter(|(_, is_dir)| !is_dir)
            .filter_map(|(name, _)| name.parse::<i64>().ok())
            .filter(|n| *n > 0)
            .collect();
        ids.sort_unstable();
        Ok(ids)
    }

    /// 다음 글 번호를 원자적으로 예약한다. 같은 번호를 두 프로세스가 동시에 잡으려 하면
    /// create_new 때문에 한쪽만 성공하고, 다른 쪽은 다음 번호를 시도한다.
    pub fn reserve_id(&self) -> io::Result<i64> {
        let ids = self.seq_ids()?;
        let mut n = ids.last().map_or(1, |last| last + 1);
        for _ in 0..1000 {
            let p = self.root.join(SEQ_SUBDIR).join(fmt_id(n));
            match OpenOptions::new().write(true).create_new(true).open(&p) {
                Ok(_) => return Ok(n),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::other("글 번호를 예약하지 못했습니다"))
    }

    pub fn add_message(&self, m: &mut Message) -> io::Result<()> {
        self.write_message(m, None)
    }

    /// 사용자 글을 쓴다. 번호 예약 → id·thread·time 채움 → key 로 서명 → 기록 순서이며,
    /// 보낸 사람은 `USER_ID` 로 정해진다.
    pub fn add_message_signed(&self, m: &mut Message, key: &SigningKey) -> io::Result<()> {
        m.from = USER_ID.to_string();
        self.write_message(m, Some(key))
    }

    /// 글 번호를 예약해 글을 기록한다. key 가 있으면 번호·시각을 채운 뒤 파일에 쓰기 전에 서명한다.
    /// 기록에 실패하면 예약한 번호 표식을 지운다.
    fn write_message(&self, m: &mut Message, key: Option<&SigningKey>) -> io::Result<()> {
        let id = self.reserve_id()?;
        m.id = id;
        if m.thread == 0 {
            m.thread = id;
        }
        if m.time.is_empty() {
            m.time = now_rfc3339();
        }
        if let Some(key) = key {
            sign_message(m, key);
        }
        let data = serde_json::to_vec_pretty::<Message>(m)?;
        let target = self
            .root
            .join(MSG_SUBDIR)
            .join(format!("{}.json", fmt_id(id)));
        if let Err(e) = write_atomic(&target, &data) {
            let _ = fs::remove_file(self.root.join(SEQ_SUBDIR).join(fmt_id(id)));
            return Err(e);
        }
        Ok(())
    }

    /// 글을 읽는다. 파일이 없으면 NotFound, 내용이 깨졌으면 InvalidData.
    pub fn load_message(&self, id: i64) -> io::Result<Message> {
        let path = self
            .root
            .join(MSG_SUBDIR)
            .join(format!("{}.json", fmt_id(id)));
        let data = read_retry(&path)?;
        serde_json::from_slice(&data).map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("글 #{id} 파일이 손상되었습니다: {e}"),
            )
        })
    }

    /// 번호만 예약되고 본문이 아직 없는 "작성 중" 글인지(번호 표식이 30초 안에 만들어졌는지) 알려 준다.
    pub fn is_pending(&self, id: i64) -> bool {
        self.is_pending_at(id, SystemTime::now())
    }

    /// `is_pending` 의 기준 시각을 지정하는 형태.
    pub(crate) fn is_pending_at(&self, id: i64, now: SystemTime) -> bool {
        let Ok(meta) = fs::metadata(self.root.join(SEQ_SUBDIR).join(fmt_id(id))) else {
            return false;
        };
        let Ok(modified) = meta.modified() else {
            return false;
        };
        // 수정 시각이 미래이면(시계 차이) 경과 시간이 음수이므로 작성 중으로 본다.
        match now.duration_since(modified) {
            Ok(elapsed) => elapsed < PENDING_GRACE,
            Err(_) => true,
        }
    }

    /// after 보다 큰 번호의 글을 번호 순서대로 읽는다.
    /// 돌려주는 두 번째 값(safe)은 빠짐없이 확인한 마지막 번호다. 작성 중인 글(번호만 예약된 상태)을 만나면
    /// 그 앞에서 멈춰, 늦게 완성된 앞 번호 글을 읽음 위치가 건너뛰는 일이 없게 한다.
    pub fn scan(&self, after: i64) -> io::Result<(Vec<Message>, i64)> {
        self.scan_at(after, SystemTime::now())
    }

    fn scan_at(&self, after: i64, now: SystemTime) -> io::Result<(Vec<Message>, i64)> {
        let ids = self.seq_ids()?;
        let mut out = Vec::new();
        let mut safe = after;
        for id in ids {
            if id <= after {
                continue;
            }
            match self.load_message(id) {
                Ok(m) => {
                    out.push(m);
                    safe = id;
                }
                Err(e) => {
                    if self.is_pending_at(id, now) {
                        break;
                    }
                    if e.kind() != io::ErrorKind::NotFound {
                        eprintln!("경고: {e}");
                    }
                    safe = id;
                }
            }
        }
        Ok((out, safe))
    }

    pub fn member_path(&self, id: &str) -> PathBuf {
        self.root.join(MEMBER_SUBDIR).join(format!("{id}.json"))
    }

    /// 참가자 정보를 읽는다. ID 형식이 틀리면 InvalidInput.
    pub fn load_member(&self, id: &str) -> io::Result<Member> {
        if !is_member_id(id) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("잘못된 참가자 ID 형식입니다: {id:?} (예: claude-opus-5.5@6c382c18)"),
            ));
        }
        let data = read_retry(&self.member_path(id))?;
        serde_json::from_slice(&data).map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("참가자 파일이 손상되었습니다({id}): {e}"),
            )
        })
    }

    pub fn save_member(&self, m: &Member) -> io::Result<()> {
        let data = serde_json::to_vec_pretty(m)?;
        write_atomic(&self.member_path(&m.id), &data)
    }

    /// 참가자 목록을 파일 이름순으로 돌려준다. 읽지 못하거나 형식이 틀린 항목은 건너뛴다.
    pub fn members(&self) -> io::Result<Vec<Member>> {
        let entries = read_dir_sorted(&self.root.join(MEMBER_SUBDIR))?;
        let mut out = Vec::new();
        for (name, is_dir) in entries {
            if is_dir || name.starts_with('.') {
                continue;
            }
            let Some(id) = name.strip_suffix(".json") else {
                continue;
            };
            if let Ok(m) = self.load_member(id) {
                out.push(m);
            }
        }
        Ok(out)
    }

    pub fn room_path(&self, name: &str) -> PathBuf {
        self.root.join(ROOM_SUBDIR).join(format!("{name}.json"))
    }

    pub fn room_exists(&self, name: &str) -> bool {
        if name == ROOM_MAIN {
            return true;
        }
        if !is_room_name(name) {
            return false;
        }
        fs::metadata(self.room_path(name)).is_ok()
    }

    /// 방 정보를 읽는다. 기본 방 main 은 파일이 없어도(이전 버전 게시판) 있는 것으로 본다.
    pub fn load_room(&self, name: &str) -> io::Result<Room> {
        if !is_room_name(name) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("잘못된 방 이름입니다: {name:?}"),
            ));
        }
        let data = match read_retry(&self.room_path(name)) {
            Ok(d) => d,
            Err(e) if e.kind() == io::ErrorKind::NotFound && name == ROOM_MAIN => {
                return Ok(Room {
                    name: ROOM_MAIN.to_string(),
                    topic: MAIN_TOPIC.to_string(),
                    ..Default::default()
                });
            }
            Err(e) => return Err(e),
        };
        let mut r: Room = serde_json::from_slice(&data).map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("방 파일이 손상되었습니다({name}): {e}"),
            )
        })?;
        r.name = name.to_string();
        Ok(r)
    }

    pub fn save_room(&self, r: &Room) -> io::Result<()> {
        fs::create_dir_all(self.root.join(ROOM_SUBDIR))?;
        let data = serde_json::to_vec_pretty(r)?;
        write_atomic(&self.room_path(&r.name), &data)
    }

    /// 방 목록을 돌려준다. main 이 먼저 오고 나머지는 이름순이다. rooms 디렉터리나 main 파일이 없어도
    /// main 은 항상 들어 있다.
    pub fn rooms(&self) -> io::Result<Vec<Room>> {
        let entries = match read_dir_sorted(&self.root.join(ROOM_SUBDIR)) {
            Ok(v) => v,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e),
        };
        let mut out = Vec::new();
        let mut has_main = false;
        for (name, is_dir) in entries {
            if is_dir || name.starts_with('.') {
                continue;
            }
            let Some(room_name) = name.strip_suffix(".json") else {
                continue;
            };
            if let Ok(r) = self.load_room(room_name) {
                has_main = has_main || r.name == ROOM_MAIN;
                out.push(r);
            }
        }
        if !has_main {
            out.push(Room {
                name: ROOM_MAIN.to_string(),
                topic: MAIN_TOPIC.to_string(),
                ..Default::default()
            });
        }
        out.sort_by(|a, b| {
            (a.name != ROOM_MAIN)
                .cmp(&(b.name != ROOM_MAIN))
                .then_with(|| a.name.cmp(&b.name))
        });
        Ok(out)
    }
}

fn is_member_id_char(c: char) -> bool {
    matches!(c, 'a'..='z' | '0'..='9' | '.' | '_' | '-')
}

/// 참가자 ID 형식(`모델@세션`, 소문자·숫자·`._-`)인지 검사한다.
pub fn is_member_id(s: &str) -> bool {
    match s.split_once('@') {
        Some((model, session)) => {
            !model.is_empty()
                && !session.is_empty()
                && model.chars().all(is_member_id_char)
                && session.chars().all(is_member_id_char)
        }
        None => false,
    }
}

/// 방 이름 형식(소문자·숫자로 시작, 이어서 `._-` 포함 최대 40자)인지 검사한다.
pub fn is_room_name(s: &str) -> bool {
    let b = s.as_bytes();
    if b.is_empty() || b.len() > 40 {
        return false;
    }
    if !(b[0].is_ascii_lowercase() || b[0].is_ascii_digit()) {
        return false;
    }
    b[1..].iter().all(|c| {
        c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'.' || *c == b'_' || *c == b'-'
    })
}

/// Windows 에서 파일 이름으로 쓸 수 없는 장치 이름(con, prn, aux, nul, com0~9, lpt0~9)인지 검사한다.
pub fn is_reserved_file_name(base: &str) -> bool {
    if matches!(base, "con" | "prn" | "aux" | "nul") {
        return true;
    }
    let b = base.as_bytes();
    b.len() == 4 && (base.starts_with("com") || base.starts_with("lpt")) && b[3].is_ascii_digit()
}

/// 모델명·세션 ID·방 이름을 파일 이름과 명령줄에 안전한 소문자 토큰으로 바꾼다.
/// 영문 소문자·숫자·`.`·`_` 만 남기고 `-`·공백·`/`·`:`·`\` 는 하나의 `-` 로 합치며, 양끝의 `-`·`.` 는 뗀다.
pub fn normalize_token(s: &str) -> String {
    let mut b = String::new();
    let mut prev_dash = false;
    for c in s.trim().chars().flat_map(char::to_lowercase) {
        match c {
            'a'..='z' | '0'..='9' | '.' | '_' => {
                b.push(c);
                prev_dash = false;
            }
            '-' | ' ' | '/' | ':' | '\\' if !prev_dash && !b.is_empty() => {
                b.push('-');
                prev_dash = true;
            }
            _ => {}
        }
    }
    b.trim_matches(|c: char| c == '-' || c == '.').to_string()
}

/// 방 이름을 파일 이름과 명령줄에 안전한 소문자 토큰으로 정리한다.
/// `allow_all` 이면 all(모든 방)을 허용한다. 오류는 사용자에게 보일 문구다.
pub fn parse_room_name(raw: &str, allow_all: bool) -> Result<String, String> {
    let mut r = normalize_token(raw);
    if raw.trim() == "*" {
        r = ROOM_ALL.to_string();
    }
    if r == ROOM_ALL {
        if allow_all {
            return Ok(ROOM_ALL.to_string());
        }
        return Err("all 은 '모든 방'을 뜻하는 예약어라 방 이름으로 쓸 수 없습니다".to_string());
    }
    let base = r.split('.').next().unwrap_or("");
    if !is_room_name(&r) || is_reserved_file_name(base) {
        return Err(format!(
            "방 이름이 올바르지 않습니다: {raw:?} (영문 소문자·숫자·-_. 로 40자 이내. 한글 설명은 --topic 에 씁니다)"
        ));
    }
    Ok(r)
}

/// 글이 속한 방. 비어 있으면 main 이다.
pub fn room_of(m: &Message) -> &str {
    if m.room.is_empty() {
        ROOM_MAIN
    } else {
        &m.room
    }
}

/// 모델명의 계열을 돌려준다. 예: claude-opus-5.5 → claude, gpt-5.1-codex → gpt
pub fn family(model: &str) -> &str {
    match model.find(['-', '.']) {
        Some(i) if i > 0 => &model[..i],
        _ => model,
    }
}

fn lower_trimmed(s: &str) -> String {
    s.trim().chars().flat_map(char::to_lowercase).collect()
}

impl Member {
    /// 참가한 방 목록이다. 이전 버전 참가자처럼 비어 있으면 main 이다.
    pub fn room_list(&self) -> Vec<String> {
        if self.rooms.is_empty() {
            vec![ROOM_MAIN.to_string()]
        } else {
            self.rooms.clone()
        }
    }

    /// room 방의 글을 이 참가자가 보는지 판단한다. 모든 방 공지(all)와 모든 방 참가자는 항상 참이다.
    pub fn in_room(&self, room: &str) -> bool {
        if room == ROOM_ALL {
            return true;
        }
        self.room_list().iter().any(|r| r == room || r == ROOM_ALL)
    }

    /// 대상 표기(참가자 ID, 모델명, 모델 계열, all)가 이 참가자를 가리키는지 판단한다.
    pub fn matches(&self, target: &str) -> bool {
        let t = lower_trimmed(target);
        if t.is_empty() {
            return false;
        }
        if t == "all" || t == "*" || t == self.id || t == self.model {
            return true;
        }
        self.model.starts_with(&format!("{t}-")) || self.model.starts_with(&format!("{t}."))
    }
}

/// 글이 참가자에게 닿는지 판단한다. 대상에 내 ID 가 정확히 있으면 방과 관계없이 닿는다
/// (다른 방에 올린 내 질문의 답, 내 글에 단 피드백). 그 밖에는 내가 참가한 방의 글 중
/// 대상이 나를 가리키는 글만 닿는다.
pub fn reaches(msg: &Message, me: &Member) -> bool {
    if msg.to.contains(&me.id) {
        return true;
    }
    if !me.in_room(room_of(msg)) {
        return false;
    }
    if msg.to.is_empty() {
        return true;
    }
    msg.to.iter().any(|t| me.matches(t))
}

/// 전체 글에서 계산한 해결 상태와 답글 수.
#[derive(Debug, Clone, Default)]
pub struct BoardIndex {
    pub by_id: HashMap<i64, Message>,
    /// 대상 글 번호 → 해결 처리 글 번호.
    pub resolved: HashMap<i64, i64>,
    /// 스레드 → 피드백 수.
    pub feedback: HashMap<i64, i64>,
    /// 스레드 → 피드백 외 답글 수.
    pub replies: HashMap<i64, i64>,
}

pub fn build_index(msgs: &[Message]) -> BoardIndex {
    let mut ix = BoardIndex::default();
    for m in msgs {
        ix.by_id.insert(m.id, m.clone());
        match m.kind.as_str() {
            KIND_RESOLVE => {
                if m.reply_to != 0 {
                    ix.resolved.insert(m.reply_to, m.id);
                }
            }
            KIND_FEEDBACK => *ix.feedback.entry(m.thread).or_insert(0) += 1,
            KIND_ANSWER | KIND_REPLY => *ix.replies.entry(m.thread).or_insert(0) += 1,
            _ => {}
        }
    }
    ix
}

/// 해결되지 않은 시작 글(work·question·directive)인지 알려 준다. "열린 글" 계산은 모두 이것을 쓴다.
pub fn is_open_root(m: &Message, ix: &BoardIndex) -> bool {
    if m.reply_to != 0 || ix.resolved.contains_key(&m.id) {
        return false;
    }
    matches!(m.kind.as_str(), KIND_WORK | KIND_QUESTION | KIND_DIRECTIVE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sign::{public_key_string, verify_message};

    fn new_store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let s = init_store(dir.path()).unwrap();
        (dir, s)
    }

    fn note(body: &str) -> Message {
        Message {
            from: "claude-opus-5.5@6c382c18".into(),
            kind: KIND_NOTE.into(),
            body: body.into(),
            ..Default::default()
        }
    }

    fn msg(id: i64, thread: i64, reply_to: i64, kind: &str) -> Message {
        Message {
            id,
            thread,
            reply_to,
            kind: kind.into(),
            ..Default::default()
        }
    }

    /// seq 표식 파일의 수정 시각을 secs 초 전으로 바꾼다.
    fn age_seq(s: &Store, id: i64, secs: u64) {
        let p = s.root.join(SEQ_SUBDIR).join(fmt_id(id));
        let f = OpenOptions::new().write(true).open(p).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(secs))
            .unwrap();
    }

    /// `dddd-dd-ddTdd:dd:dd` 같은 모양 검사. 패턴의 `d` 는 숫자, 나머지는 같은 문자여야 한다.
    fn matches_pattern(s: &str, pat: &str) -> bool {
        s.len() == pat.len()
            && s.bytes().zip(pat.bytes()).all(|(c, p)| {
                if p == b'd' {
                    c.is_ascii_digit()
                } else {
                    c == p
                }
            })
    }

    /// `^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(Z|[+-]\d\d:\d\d)$`
    fn is_time_format(s: &str) -> bool {
        let (Some(head), Some(tail)) = (s.get(..19), s.get(19..)) else {
            return false;
        };
        matches_pattern(head, "dddd-dd-ddTdd:dd:dd")
            && (tail == "Z"
                || ((tail.starts_with('+') || tail.starts_with('-'))
                    && matches_pattern(&tail[1..], "dd:dd")))
    }

    fn member(id: &str, model: &str, rooms: &[&str]) -> Member {
        Member {
            id: id.into(),
            model: model.into(),
            rooms: rooms.iter().map(|r| r.to_string()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn 시각_형식_검사기_자체() {
        assert!(is_time_format("2026-12-09T09:00:00+09:00"));
        assert!(is_time_format("2026-12-09T09:00:00-03:30"));
        assert!(is_time_format("2026-12-09T00:00:00Z"));
        assert!(!is_time_format("2026-12-09T09:00:00"));
        assert!(!is_time_format("2026-12-09 09:00:00Z"));
        assert!(!is_time_format("2026-12-09T09:00:00.123Z"));
        assert!(!is_time_format(""));
    }

    #[test]
    fn init_store가_하위_디렉터리와_main_방을_만든다() {
        let (dir, s) = new_store();
        assert_eq!(s.root, dir.path().join(".agora"));
        for sub in ["msgs", "seq", "members", "rooms"] {
            assert!(s.root.join(sub).is_dir(), "{sub}");
        }
        let r = s.load_room(ROOM_MAIN).unwrap();
        assert_eq!(r.name, "main");
        assert_eq!(r.topic, "기본 방");
        assert!(is_time_format(&r.created), "{}", r.created);
    }

    #[test]
    fn init_store를_다시_불러도_main_방을_덮어쓰지_않는다() {
        let (dir, s) = new_store();
        s.save_room(&Room {
            name: "main".into(),
            topic: "바꾼 주제".into(),
            created: "2020-01-01T00:00:00Z".into(),
            created_by: "x@y".into(),
        })
        .unwrap();
        let s2 = init_store(dir.path()).unwrap();
        let r = s2.load_room("main").unwrap();
        assert_eq!(r.topic, "바꾼 주제");
        assert_eq!(r.created, "2020-01-01T00:00:00Z");
    }

    #[test]
    fn fmt_id는_6자리로_채운다() {
        assert_eq!(fmt_id(1), "000001");
        assert_eq!(fmt_id(12), "000012");
        assert_eq!(fmt_id(123456), "123456");
        assert_eq!(fmt_id(1234567), "1234567");
    }

    #[test]
    fn reserve_id가_연속_번호와_seq_파일을_만든다() {
        let (_d, s) = new_store();
        assert_eq!(s.reserve_id().unwrap(), 1);
        assert_eq!(s.reserve_id().unwrap(), 2);
        assert_eq!(s.reserve_id().unwrap(), 3);
        for n in ["000001", "000002", "000003"] {
            let p = s.root.join("seq").join(n);
            assert!(p.is_file(), "{n}");
            assert_eq!(fs::metadata(p).unwrap().len(), 0);
        }
        assert_eq!(s.seq_ids().unwrap(), vec![1, 2, 3]);
    }

    #[test]
    fn reserve_id는_가장_큰_번호_다음을_잡는다() {
        let (_d, s) = new_store();
        fs::write(s.root.join("seq").join("000005"), "").unwrap();
        assert_eq!(s.reserve_id().unwrap(), 6);
    }

    #[test]
    fn seq_ids는_숫자_파일만_오름차순으로() {
        let (_d, s) = new_store();
        let seq = s.root.join("seq");
        for name in ["000010", "000002", "1", "abc", "0", "-3", ".hidden"] {
            fs::write(seq.join(name), "").unwrap();
        }
        fs::create_dir(seq.join("000009")).unwrap();
        assert_eq!(s.seq_ids().unwrap(), vec![1, 2, 10]);
    }

    #[test]
    fn seq_ids는_디렉터리가_없으면_오류() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::new(dir.path().join("nope"));
        assert!(s.seq_ids().is_err());
        assert!(s.reserve_id().is_err());
    }

    #[test]
    fn add_message_뒤_load_message가_같은_글을_돌려준다() {
        let (_d, s) = new_store();
        let mut m = Message {
            room: "seo".into(),
            to: vec!["gpt".into()],
            title: "제목 <b>".into(),
            files: vec!["a.txt".into()],
            ..note("본문\n둘째 줄 & \"따옴표\"")
        };
        s.add_message(&mut m).unwrap();
        assert_eq!(m.id, 1);
        assert_eq!(m.thread, 1);
        assert!(is_time_format(&m.time), "{}", m.time);
        assert!(m.sig.is_empty());

        let back = s.load_message(1).unwrap();
        assert_eq!(back, m);
        assert!(s.root.join("msgs").join("000001.json").is_file());
    }

    #[test]
    fn add_message는_지정한_thread와_time을_유지한다() {
        let (_d, s) = new_store();
        let mut first = note("a");
        s.add_message(&mut first).unwrap();
        let mut m = Message {
            thread: 1,
            reply_to: 1,
            time: "2026-12-09T09:00:00+09:00".into(),
            ..note("b")
        };
        s.add_message(&mut m).unwrap();
        assert_eq!(m.id, 2);
        assert_eq!(m.thread, 1);
        assert_eq!(m.time, "2026-12-09T09:00:00+09:00");
    }

    #[test]
    fn 글_파일은_들여쓰기_json이고_빈_필드를_생략한다() {
        let (_d, s) = new_store();
        let mut m = note("본문");
        s.add_message(&mut m).unwrap();
        let text = fs::read_to_string(s.root.join("msgs").join("000001.json")).unwrap();
        assert!(
            text.starts_with("{\n  \"id\": 1,\n  \"thread\": 1,\n  \"from\":"),
            "{text}"
        );
        assert!(!text.ends_with('\n'));
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        let obj = v.as_object().unwrap();
        for omitted in ["reply_to", "room", "to", "title", "files", "sig"] {
            assert!(!obj.contains_key(omitted), "{omitted}");
        }
        for present in ["id", "thread", "from", "kind", "body", "time"] {
            assert!(obj.contains_key(present), "{present}");
        }
    }

    #[test]
    fn add_message_signed가_user로_바꾸고_서명한다() {
        let (_d, s) = new_store();
        let key = SigningKey::from_bytes(&[3u8; 32]);
        let mut m = Message {
            from: "claude-opus-5.5@6c382c18".into(),
            kind: KIND_DIRECTIVE.into(),
            room: "main".into(),
            to: vec!["claude".into()],
            title: "지시".into(),
            body: "해 주세요 <ok> & 'go'".into(),
            ..Default::default()
        };
        s.add_message_signed(&mut m, &key).unwrap();
        assert_eq!(m.from, USER_ID);
        assert!(!m.sig.is_empty());
        let pk = public_key_string(&key);
        assert!(verify_message(&m, &pk));

        let back = s.load_message(m.id).unwrap();
        assert_eq!(back.from, "user");
        assert_eq!(back.sig, m.sig);
        assert!(verify_message(&back, &pk));
        let mut tampered = back.clone();
        tampered.body.push('!');
        assert!(!verify_message(&tampered, &pk));
    }

    #[test]
    fn 기록에_실패하면_예약한_번호_표식을_지운다() {
        let (_d, s) = new_store();
        fs::remove_dir(s.root.join("msgs")).unwrap();
        fs::write(s.root.join("msgs"), "디렉터리가 아님").unwrap();
        let mut m = note("x");
        assert!(s.add_message(&mut m).is_err());
        assert!(s.seq_ids().unwrap().is_empty());
    }

    #[test]
    fn load_message_없는_글은_not_found() {
        let (_d, s) = new_store();
        let e = s.load_message(5).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn load_message_손상된_글은_오류_문구() {
        let (_d, s) = new_store();
        fs::write(s.root.join("msgs").join("000003.json"), "{깨짐").unwrap();
        let e = s.load_message(3).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidData);
        assert!(
            e.to_string().starts_with("글 #3 파일이 손상되었습니다: "),
            "{e}"
        );
    }

    #[test]
    fn 글_json은_null과_누락과_모르는_필드를_받는다() {
        let m: Message = serde_json::from_str(
            r#"{"id":7,"thread":null,"to":null,"files":null,"title":null,"body":"hello",
                "from":"user","kind":"directive","time":"t","unknown":{"a":1}}"#,
        )
        .unwrap();
        assert_eq!(m.id, 7);
        assert_eq!(m.thread, 0);
        assert!(m.to.is_empty());
        assert!(m.files.is_empty());
        assert!(m.title.is_empty());
        assert_eq!(m.body, "hello");
        let empty: Message = serde_json::from_str("{}").unwrap();
        assert_eq!(empty, Message::default());
    }

    #[test]
    fn is_pending_at은_30초_안만_작성_중() {
        let (_d, s) = new_store();
        let id = s.reserve_id().unwrap();
        let now = SystemTime::now();
        assert!(s.is_pending(id));
        assert!(s.is_pending_at(id, now));
        assert!(s.is_pending_at(id, now + Duration::from_secs(20)));
        assert!(!s.is_pending_at(id, now + Duration::from_secs(40)));
        assert!(!s.is_pending_at(99, now));
        age_seq(&s, id, 31);
        assert!(!s.is_pending(id));
    }

    #[test]
    fn scan은_글을_번호순으로_읽고_after_이하는_건너뛴다() {
        let (_d, s) = new_store();
        for body in ["a", "b", "c"] {
            s.add_message(&mut note(body)).unwrap();
        }
        let (all, safe) = s.scan(0).unwrap();
        assert_eq!(all.iter().map(|m| m.id).collect::<Vec<_>>(), vec![1, 2, 3]);
        assert_eq!(safe, 3);
        let (rest, safe) = s.scan(2).unwrap();
        assert_eq!(rest.len(), 1);
        assert_eq!(rest[0].body, "c");
        assert_eq!(safe, 3);
        let (none, safe) = s.scan(3).unwrap();
        assert!(none.is_empty());
        assert_eq!(safe, 3);
        let (none, safe) = s.scan(10).unwrap();
        assert!(none.is_empty());
        assert_eq!(safe, 10);
    }

    #[test]
    fn scan은_작성_중인_번호에서_멈춘다() {
        let (_d, s) = new_store();
        s.add_message(&mut note("a")).unwrap();
        let pending = s.reserve_id().unwrap();
        assert_eq!(pending, 2);
        s.add_message(&mut note("c")).unwrap();

        let (got, safe) = s.scan(0).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(safe, 1);
        let (got, safe) = s.scan(1).unwrap();
        assert!(got.is_empty());
        assert_eq!(safe, 1);
    }

    #[test]
    fn scan은_오래된_빈_번호를_건너뛴다() {
        let (_d, s) = new_store();
        s.add_message(&mut note("a")).unwrap();
        let stale = s.reserve_id().unwrap();
        s.add_message(&mut note("c")).unwrap();
        age_seq(&s, stale, 31);

        let (got, safe) = s.scan(0).unwrap();
        assert_eq!(got.iter().map(|m| m.id).collect::<Vec<_>>(), vec![1, 3]);
        assert_eq!(safe, 3);
    }

    #[test]
    fn scan은_오래된_손상_글을_건너뛰고_읽음_위치를_넘긴다() {
        let (_d, s) = new_store();
        s.add_message(&mut note("a")).unwrap();
        s.add_message(&mut note("b")).unwrap();
        fs::write(s.root.join("msgs").join("000002.json"), "깨짐").unwrap();
        // 작성 직후라면 작성 중으로 보고 멈춘다.
        let (got, safe) = s.scan(0).unwrap();
        assert_eq!((got.len(), safe), (1, 1));
        age_seq(&s, 2, 31);
        let (got, safe) = s.scan(0).unwrap();
        assert_eq!((got.len(), safe), (1, 2));
    }

    #[test]
    fn scan_at은_기준_시각으로_작성_중_여부를_정한다() {
        let (_d, s) = new_store();
        s.reserve_id().unwrap();
        let now = SystemTime::now();
        assert_eq!(s.scan_at(0, now).unwrap(), (Vec::new(), 0));
        assert_eq!(
            s.scan_at(0, now + Duration::from_secs(60)).unwrap(),
            (Vec::new(), 1)
        );
    }

    #[test]
    fn parse_room_name_정상() {
        assert_eq!(parse_room_name("seo", false).unwrap(), "seo");
        assert_eq!(parse_room_name("  Front End ", false).unwrap(), "front-end");
        assert_eq!(parse_room_name("Design_2.0", false).unwrap(), "design_2.0");
        assert_eq!(parse_room_name("-a-", false).unwrap(), "a");
        assert_eq!(parse_room_name("com10", false).unwrap(), "com10");
        assert_eq!(parse_room_name(&"a".repeat(40), false).unwrap().len(), 40);
    }

    #[test]
    fn parse_room_name_all과_별표() {
        assert_eq!(parse_room_name("all", true).unwrap(), "all");
        assert_eq!(parse_room_name("ALL", true).unwrap(), "all");
        assert_eq!(parse_room_name(" * ", true).unwrap(), "all");
        let want = "all 은 '모든 방'을 뜻하는 예약어라 방 이름으로 쓸 수 없습니다";
        assert_eq!(parse_room_name("all", false).unwrap_err(), want);
        assert_eq!(parse_room_name("*", false).unwrap_err(), want);
    }

    #[test]
    fn parse_room_name_예약어와_형식_오류_문구() {
        let msg = |raw: &str| {
            format!(
                "방 이름이 올바르지 않습니다: {raw:?} (영문 소문자·숫자·-_. 로 40자 이내. 한글 설명은 --topic 에 씁니다)"
            )
        };
        for raw in [
            "con", "CON", "nul", "com1", "lpt0", "aux.txt", "com1.log", "", "한글", "...", "-",
        ] {
            assert_eq!(
                parse_room_name(raw, false).unwrap_err(),
                msg(raw),
                "{raw:?}"
            );
        }
        let long = "a".repeat(41);
        assert_eq!(parse_room_name(&long, true).unwrap_err(), msg(&long));
        assert_eq!(
            parse_room_name("한글", false).unwrap_err(),
            "방 이름이 올바르지 않습니다: \"한글\" (영문 소문자·숫자·-_. 로 40자 이내. 한글 설명은 --topic 에 씁니다)"
        );
    }

    #[test]
    fn normalize_token_규칙() {
        assert_eq!(normalize_token("Claude Opus 5.5"), "claude-opus-5.5");
        assert_eq!(normalize_token("  A//B::C\\D "), "a-b-c-d");
        assert_eq!(normalize_token("--x--"), "x");
        assert_eq!(normalize_token("a  b"), "a-b");
        assert_eq!(normalize_token("한글abc"), "abc");
        assert_eq!(normalize_token("abc 한글"), "abc");
        assert_eq!(normalize_token("-.a.-"), "a");
        assert_eq!(normalize_token("a_b"), "a_b");
        assert_eq!(normalize_token("a!b?c"), "abc");
        assert_eq!(normalize_token(""), "");
        assert_eq!(normalize_token("한글"), "");
    }

    #[test]
    fn 참가자_id_형식() {
        for ok in ["claude-opus-5.5@6c382c18", "a@b", "a.b_c-d@e.f_g-h", "1@2"] {
            assert!(is_member_id(ok), "{ok}");
        }
        for bad in [
            "", "@b", "a@", "@", "a@@b", "a@b@c", "A@b", "a@B", "a@b c", "a@b\n", "a b@c", "한@b",
        ] {
            assert!(!is_member_id(bad), "{bad:?}");
        }
    }

    #[test]
    fn 방_이름_형식() {
        let max = "x".repeat(40);
        let over = "x".repeat(41);
        for ok in ["main", "a", "0", "a.b-c_d", max.as_str()] {
            assert!(is_room_name(ok), "{ok}");
        }
        for bad in [
            "",
            "-a",
            ".a",
            "_a",
            "A",
            "a b",
            "한글",
            "a@b",
            over.as_str(),
        ] {
            assert!(!is_room_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn 예약_파일_이름() {
        for ok in ["con", "prn", "aux", "nul", "com0", "com9", "lpt0", "lpt9"] {
            assert!(is_reserved_file_name(ok), "{ok}");
        }
        for bad in [
            "", "com", "com10", "comx", "CON", "console", "lpt", "lpt1x", "xcom1",
        ] {
            assert!(!is_reserved_file_name(bad), "{bad}");
        }
    }

    #[test]
    fn room_of와_family() {
        assert_eq!(room_of(&Message::default()), "main");
        let m = Message {
            room: "seo".into(),
            ..Default::default()
        };
        assert_eq!(room_of(&m), "seo");
        assert_eq!(family("claude-opus-5.5"), "claude");
        assert_eq!(family("gpt-5.1-codex"), "gpt");
        assert_eq!(family("gemini"), "gemini");
        assert_eq!(family("a.b"), "a");
        assert_eq!(family("-x"), "-x");
        assert_eq!(family(".x"), ".x");
        assert_eq!(family(""), "");
    }

    #[test]
    fn member_room_list와_in_room() {
        let none = member("a@1", "claude-opus-5.5", &[]);
        assert_eq!(none.room_list(), vec!["main".to_string()]);
        assert!(none.in_room("main"));
        assert!(!none.in_room("seo"));
        assert!(none.in_room("all"));

        let seo = member("a@1", "claude-opus-5.5", &["main", "seo"]);
        assert!(seo.in_room("seo"));
        assert!(!seo.in_room("dev"));

        let everywhere = member("a@1", "claude-opus-5.5", &["all"]);
        assert!(everywhere.in_room("dev"));
        assert!(everywhere.in_room("all"));
    }

    #[test]
    fn member_matches() {
        let m = member("claude-opus-5.5@6c382c18", "claude-opus-5.5", &[]);
        for ok in [
            "claude-opus-5.5@6c382c18",
            "claude-opus-5.5",
            "claude",
            "CLAUDE",
            "  claude  ",
            "claude-opus",
            "claude-opus-5",
            "all",
            "*",
            "ALL",
        ] {
            assert!(m.matches(ok), "{ok:?}");
        }
        for bad in [
            "",
            "  ",
            "gpt",
            "claude-op",
            "opus",
            "claude-opus-5.5@other",
            "clau",
        ] {
            assert!(!m.matches(bad), "{bad:?}");
        }
    }

    #[test]
    fn reaches_규칙() {
        let me = member("claude-opus-5.5@6c382c18", "claude-opus-5.5", &["main"]);
        let mut m = Message {
            room: "dev".into(),
            ..Default::default()
        };
        // 참가하지 않은 방의 글은 닿지 않는다.
        assert!(!reaches(&m, &me));
        // 대상에 내 ID 가 정확히 있으면 방과 관계없이 닿는다.
        m.to = vec!["claude-opus-5.5@6c382c18".into()];
        assert!(reaches(&m, &me));
        // 모델명·계열 대상은 참가한 방에서만 닿는다.
        m.to = vec!["claude".into()];
        assert!(!reaches(&m, &me));
        m.room = String::new();
        assert!(reaches(&m, &me));
        m.to = vec!["gpt".into()];
        assert!(!reaches(&m, &me));
        m.to = vec!["gpt".into(), "all".into()];
        assert!(reaches(&m, &me));
        // 대상이 없으면 방의 모두에게 간다.
        m.to.clear();
        assert!(reaches(&m, &me));
        // 모든 방 공지는 참가한 방과 관계없이 닿는다.
        m.room = "all".into();
        assert!(reaches(&m, &member("x@1", "x", &["seo"])));
    }

    #[test]
    fn build_index와_is_open_root() {
        let msgs = vec![
            msg(1, 1, 0, KIND_WORK),
            msg(2, 2, 0, KIND_QUESTION),
            msg(3, 1, 1, KIND_FEEDBACK),
            msg(4, 2, 2, KIND_ANSWER),
            msg(5, 2, 2, KIND_REPLY),
            msg(6, 1, 1, KIND_RESOLVE),
            msg(7, 7, 0, KIND_DIRECTIVE),
            msg(8, 1, 1, KIND_WORK),
            msg(9, 9, 0, KIND_NOTE),
            msg(10, 10, 0, KIND_RESOLVE),
        ];
        let ix = build_index(&msgs);
        assert_eq!(ix.by_id.len(), 10);
        assert_eq!(ix.by_id[&4].kind, KIND_ANSWER);
        assert_eq!(ix.resolved.get(&1), Some(&6));
        assert_eq!(ix.resolved.len(), 1);
        assert_eq!(ix.feedback.get(&1), Some(&1));
        assert_eq!(ix.replies.get(&2), Some(&2));
        assert_eq!(ix.replies.get(&1), None);

        let open: Vec<i64> = msgs
            .iter()
            .filter(|m| is_open_root(m, &ix))
            .map(|m| m.id)
            .collect();
        // 1 은 해결됨, 3·4·5·6·10 은 시작 글이 아님, 8 은 답글(reply_to 있음), 9 는 메모.
        assert_eq!(open, vec![2, 7]);
    }

    #[test]
    fn load_member는_형식_오류를_invalid_input으로() {
        let (_d, s) = new_store();
        let e = s.load_member("../x").unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(
            e.to_string(),
            "잘못된 참가자 ID 형식입니다: \"../x\" (예: claude-opus-5.5@6c382c18)"
        );
        let e = s.load_member("a@b").unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn save_member_뒤_load_member가_같은_값() {
        let (_d, s) = new_store();
        let m = Member {
            id: "claude-opus-5.5@6c382c18".into(),
            model: "claude-opus-5.5".into(),
            session: "6c382c18".into(),
            focus: "검색 최적화".into(),
            rooms: vec!["main".into(), "seo".into()],
            joined: "2026-12-09T09:00:00+09:00".into(),
            last_seen: "2026-12-09T09:10:00+09:00".into(),
            state: "active".into(),
            cursor: 12,
        };
        s.save_member(&m).unwrap();
        assert_eq!(s.load_member(&m.id).unwrap(), m);
        assert!(s
            .member_path(&m.id)
            .ends_with("claude-opus-5.5@6c382c18.json"));

        let minimal = member("a@1", "a", &[]);
        s.save_member(&minimal).unwrap();
        let text = fs::read_to_string(s.member_path("a@1")).unwrap();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        let obj = v.as_object().unwrap();
        for omitted in ["focus", "rooms", "state"] {
            assert!(!obj.contains_key(omitted), "{omitted}");
        }
        for present in ["id", "model", "session", "joined", "last_seen", "cursor"] {
            assert!(obj.contains_key(present), "{present}");
        }
    }

    #[test]
    fn 손상된_참가자_파일_문구() {
        let (_d, s) = new_store();
        fs::write(s.member_path("a@1"), "{").unwrap();
        let e = s.load_member("a@1").unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidData);
        assert!(
            e.to_string()
                .starts_with("참가자 파일이 손상되었습니다(a@1): "),
            "{e}"
        );
    }

    #[test]
    fn members는_이름순이고_이상한_항목은_건너뛴다() {
        let (_d, s) = new_store();
        for id in ["c@3", "a@1", "b@2"] {
            s.save_member(&member(id, "m", &[])).unwrap();
        }
        let dir = s.root.join("members");
        fs::write(dir.join(".hidden@1.json"), "{}").unwrap();
        fs::write(dir.join("notes.txt"), "x").unwrap();
        fs::write(dir.join("broken@1.json"), "{").unwrap();
        fs::write(dir.join("BAD@x.json"), "{}").unwrap();
        fs::write(dir.join("noat.json"), "{}").unwrap();
        fs::create_dir(dir.join("dir@1.json")).unwrap();
        let ids: Vec<String> = s.members().unwrap().into_iter().map(|m| m.id).collect();
        assert_eq!(ids, vec!["a@1", "b@2", "c@3"]);
    }

    #[test]
    fn members는_디렉터리가_없으면_오류() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Store::new(dir.path().join("nope")).members().is_err());
    }

    #[test]
    fn load_room과_save_room() {
        let (_d, s) = new_store();
        let r = Room {
            name: "seo".into(),
            topic: "검색 최적화".into(),
            created: "2026-12-09T09:00:00+09:00".into(),
            created_by: "claude-opus-5.5@6c382c18".into(),
        };
        s.save_room(&r).unwrap();
        assert_eq!(s.load_room("seo").unwrap(), r);
        assert!(s.room_exists("seo"));
        assert!(!s.room_exists("none"));
        assert!(!s.room_exists("../x"));
        assert!(s.room_exists("main"));

        let e = s.load_room("none").unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
        let e = s.load_room("Bad Name").unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(e.to_string(), "잘못된 방 이름입니다: \"Bad Name\"");
    }

    #[test]
    fn load_room은_이름을_파일_이름으로_정하고_손상을_알린다() {
        let (_d, s) = new_store();
        fs::write(s.room_path("x"), r#"{"name":"other","topic":"t"}"#).unwrap();
        let r = s.load_room("x").unwrap();
        assert_eq!(r.name, "x");
        assert_eq!(r.topic, "t");
        fs::write(s.room_path("y"), "{").unwrap();
        let e = s.load_room("y").unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidData);
        assert!(
            e.to_string().starts_with("방 파일이 손상되었습니다(y): "),
            "{e}"
        );
    }

    #[test]
    fn main_방_파일이_없어도_load_room은_기본값() {
        let (_d, s) = new_store();
        fs::remove_file(s.room_path("main")).unwrap();
        let r = s.load_room("main").unwrap();
        assert_eq!(r.name, "main");
        assert_eq!(r.topic, "기본 방");
        assert!(r.created.is_empty());
    }

    #[test]
    fn save_room은_rooms_디렉터리가_없어도_만든다() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::new(dir.path().join(".agora"));
        s.save_room(&Room {
            name: "a".into(),
            ..Default::default()
        })
        .unwrap();
        assert!(s.room_path("a").is_file());
    }

    #[test]
    fn rooms는_main이_먼저이고_나머지는_이름순() {
        let (_d, s) = new_store();
        for name in ["zeta", "alpha", "beta"] {
            s.save_room(&Room {
                name: name.into(),
                ..Default::default()
            })
            .unwrap();
        }
        let dir = s.root.join("rooms");
        fs::write(dir.join("Bad.json"), "{}").unwrap();
        fs::write(dir.join(".hidden.json"), "{}").unwrap();
        fs::write(dir.join("note.txt"), "x").unwrap();
        fs::write(dir.join("broken.json"), "{").unwrap();
        fs::create_dir(dir.join("adir.json")).unwrap();
        let names: Vec<String> = s.rooms().unwrap().into_iter().map(|r| r.name).collect();
        assert_eq!(names, vec!["main", "alpha", "beta", "zeta"]);
    }

    #[test]
    fn rooms는_main_파일이나_디렉터리가_없어도_main을_포함한다() {
        let (_d, s) = new_store();
        s.save_room(&Room {
            name: "alpha".into(),
            ..Default::default()
        })
        .unwrap();
        fs::remove_file(s.room_path("main")).unwrap();
        let rooms = s.rooms().unwrap();
        let names: Vec<&str> = rooms.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, vec!["main", "alpha"]);
        assert_eq!(rooms[0].topic, "기본 방");

        fs::remove_dir_all(s.root.join("rooms")).unwrap();
        let rooms = s.rooms().unwrap();
        assert_eq!(rooms.len(), 1);
        assert_eq!(rooms[0].name, "main");
    }
}
