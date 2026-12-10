//! 화면에 보여 줄 뷰(게시판 요약, 방·참가자·글 항목)와 이를 만드는 도우미.
//! JSON 필드 이름은 화면 타입(web/src/api.ts)과 같다(camelCase).

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, FixedOffset, Local, TimeDelta};
use serde::Serialize;

use crate::core::board::{
    board_format, board_user_key, plan_upgrade, UpgradeOptions, AGENT_FILES_EXISTING,
    LATEST_FORMAT, REKEY_ACTION,
};
use crate::core::fsutil::{is_dir, parse_rfc3339};
use crate::core::paths::entry_id;
use crate::core::registry::RegistryEntry;
use crate::core::sign::verify_message;
use crate::core::store::{
    build_index, family, is_member_id, is_open_root, room_of, BoardIndex, Member, Message, Store,
    BOARD_DIR_NAME, KIND_ACK, KIND_RESOLVE, ROOM_ALL, USER_ID,
};

/// 마지막 활동이 이 안이면 접속 중으로 본다.
pub const ONLINE_WINDOW: Duration = Duration::from_secs(10 * 60);

/// 게시판 목록에 보여 줄 요약이다. `.agora` 가 없어도 항목은 만들어, 화면에서 목록 제거를 고를 수 있게 한다.
#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct BoardSummary {
    pub id: String,
    pub name: String,
    pub path: String,
    /// `.agora` 가 지금도 있는지.
    pub exists: bool,
    pub format: i64,
    pub latest_format: i64,
    pub needs_upgrade: bool,
    pub upgrade_reasons: Vec<String>,
    /// board.json 의 user_key 가 이 PC 키와 다름.
    pub key_mismatch: bool,
    /// 앱에서 사용자 지시·해결 처리를 받아들일 수 있는 게시판(check_user_key 통과).
    pub can_direct: bool,
    pub rooms: i64,
    pub members: i64,
    pub active_members: i64,
    pub open_posts: i64,
    pub last_activity: Option<String>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RoomView {
    pub name: String,
    pub topic: String,
    pub created: String,
    pub members: i64,
    pub open: i64,
    pub total: i64,
    pub last: Option<String>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MemberView {
    pub id: String,
    pub model: String,
    pub family: String,
    pub focus: String,
    pub rooms: Vec<String>,
    pub state: String,
    pub last_seen: String,
    pub online: bool,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MessageView {
    pub id: i64,
    pub thread: i64,
    pub reply_to: i64,
    pub room: String,
    pub from: String,
    pub to: Vec<String>,
    pub kind: String,
    pub title: String,
    pub body: String,
    pub files: Vec<String>,
    pub time: String,
    pub verified: bool,
    pub resolved: bool,
    pub replies: i64,
}

/// 대기 중이거나 마지막 활동이 10분 안인 참가자를 접속 중으로 본다.
/// 시각을 읽지 못하면 접속 중이 아니다.
pub fn member_online(m: &Member, now: DateTime<FixedOffset>) -> bool {
    if m.state == "waiting" {
        return true;
    }
    let Some(seen) = parse_rfc3339(&m.last_seen) else {
        return false;
    };
    let window = TimeDelta::from_std(ONLINE_WINDOW).unwrap_or(TimeDelta::MAX);
    now.signed_duration_since(seen) < window
}

/// 게시판 요약을 계산한다. 끊긴 경로의 게시판은 파일 접근이 오래 걸릴 수 있으므로 호출하는 쪽이 게시판마다
/// 스레드로 나누어 부른다. 패치 계획의 안내 블록 경로 줄은 `exe`(CLI 경로)를 쓴다.
pub fn summary(
    config_dir: &Path,
    e: &RegistryEntry,
    my_pub: &str,
    exe: Option<&str>,
) -> BoardSummary {
    let mut sum = BoardSummary {
        id: entry_id(&e.path),
        name: e.name.clone(),
        path: e.path.clone(),
        exists: false,
        format: 0,
        latest_format: LATEST_FORMAT,
        needs_upgrade: false,
        upgrade_reasons: Vec::new(),
        key_mismatch: false,
        can_direct: false,
        rooms: 0,
        members: 0,
        active_members: 0,
        open_posts: 0,
        last_activity: None,
    };
    let base = Path::new(&e.path);
    let root = base.join(BOARD_DIR_NAME);
    if !is_dir(&root) {
        return sum;
    }
    sum.exists = true;
    let s = Store::new(root.clone());

    match board_format(&root) {
        Err(err) => {
            sum.needs_upgrade = true;
            sum.upgrade_reasons = vec![err.to_string()];
        }
        Ok(format) => {
            sum.format = format;
            let opt = UpgradeOptions {
                agent_files: AGENT_FILES_EXISTING.to_string(),
                notice: true,
                rekey: false,
                exe: exe.map(String::from),
            };
            match plan_upgrade(config_dir, base, &opt) {
                Err(err) => {
                    sum.needs_upgrade = true;
                    sum.upgrade_reasons = vec![err.to_string()];
                }
                Ok(plan) => {
                    sum.needs_upgrade = !plan.up_to_date;
                    // 서명 키 교체는 선택 행동이라 패치 사유에서 뺀다. 키 불일치는 key_mismatch 가 알린다.
                    sum.upgrade_reasons = plan
                        .actions
                        .into_iter()
                        .filter(|a| a != REKEY_ACTION)
                        .collect();
                }
            }
        }
    }
    let key = board_user_key(&root);
    sum.key_mismatch = !key.is_empty() && key != my_pub;
    sum.can_direct = check_user_key(&root, my_pub).is_none();

    if let Ok(rooms) = s.rooms() {
        sum.rooms = rooms.len() as i64;
    }
    let now = Local::now().fixed_offset();
    if let Ok(members) = s.members() {
        sum.members = members.len() as i64;
        sum.active_members = members.iter().filter(|m| member_online(m, now)).count() as i64;
    }
    if let Ok((msgs, _)) = s.scan(0) {
        let ix = build_index(&msgs);
        sum.open_posts = msgs.iter().filter(|m| is_open_root(m, &ix)).count() as i64;
        sum.last_activity = msgs.last().map(|m| m.time.clone());
    }
    sum
}

/// 게시판의 사용자 서명 공개키가 이 PC 의 키인지 확인한다. 아니면 거절 사유를 돌려준다.
/// AI 세션이 검증할 수 없는 사용자 지시를 보내지 않기 위해서다.
pub fn check_user_key(root: &Path, my_pub: &str) -> Option<String> {
    let key = board_user_key(root);
    if key.is_empty() {
        Some("게시판에 사용자 서명 공개키가 없습니다. 먼저 게시판을 패치하세요".to_string())
    } else if key != my_pub {
        Some("게시판의 사용자 서명 공개키가 이 PC 의 키와 다릅니다".to_string())
    } else {
        None
    }
}

/// 방 목록과 방별 참가자 수·열린 글 수·전체 글 수·마지막 글 시각이다.
/// 참가자 목록을 읽지 못해도 방 목록은 돌려준다(참가자 수만 0).
pub fn room_views(s: &Store) -> io::Result<Vec<RoomView>> {
    let rooms = s.rooms()?;
    let (msgs, _) = s.scan(0)?;
    let members = s.members().unwrap_or_default();
    let ix = build_index(&msgs);

    #[derive(Default)]
    struct Stat {
        total: i64,
        open: i64,
        last: String,
    }
    let mut stats: HashMap<String, Stat> = HashMap::new();
    for m in &msgs {
        let st = stats.entry(room_of(m).to_string()).or_default();
        st.total += 1;
        if is_open_root(m, &ix) {
            st.open += 1;
        }
        st.last = m.time.clone();
    }
    Ok(rooms
        .into_iter()
        .map(|r| {
            let mut v = RoomView {
                members: members.iter().filter(|m| m.in_room(&r.name)).count() as i64,
                name: r.name.clone(),
                topic: r.topic,
                created: r.created,
                open: 0,
                total: 0,
                last: None,
            };
            if let Some(st) = stats.get(&r.name) {
                v.total = st.total;
                v.open = st.open;
                v.last = Some(st.last.clone());
            }
            v
        })
        .collect())
}

/// 글이 방 선택에 해당하는지 알려 준다. 방을 고르면 그 방의 글과 모든 방 공지가, all 이면 공지만 해당한다.
/// 선택이 비어 있으면 전체다.
pub fn match_room(m: &Message, sel: &str) -> bool {
    if sel.is_empty() {
        return true;
    }
    let r = room_of(m);
    if sel == ROOM_ALL {
        return r == ROOM_ALL;
    }
    r == sel || r == ROOM_ALL
}

/// 참가자 목록이다. `sel` 이 비어 있지 않으면 그 방을 보는 참가자만 넣고, 마지막 활동이 최근인 순서로 늘어놓는다
/// (시각을 읽지 못하는 참가자는 가장 뒤). state 는 active·waiting 만 남기고 나머지는 빈 문자열이다.
pub fn member_views(s: &Store, sel: &str) -> io::Result<Vec<MemberView>> {
    let mut ms = s.members()?;
    ms.sort_by_key(|m| std::cmp::Reverse(parse_rfc3339(&m.last_seen)));
    let now = Local::now().fixed_offset();
    Ok(ms
        .iter()
        .filter(|m| sel.is_empty() || m.in_room(sel))
        .map(|m| MemberView {
            id: m.id.clone(),
            model: m.model.clone(),
            family: family(&m.model).to_string(),
            focus: m.focus.clone(),
            rooms: m.room_list(),
            state: match m.state.as_str() {
                "waiting" | "active" => m.state.clone(),
                _ => String::new(),
            },
            last_seen: m.last_seen.clone(),
            online: member_online(m, now),
        })
        .collect())
}

/// 글을 화면용으로 바꿀 때 필요한 게시판 전체의 정보다(해결 상태, 스레드별 글 수, 사용자 서명 공개키).
pub struct ViewCtx {
    key: String,
    ix: BoardIndex,
    /// 스레드 번호 → 해결 처리 글과 확인 응답을 뺀 글 수.
    threads: HashMap<i64, i64>,
}

impl ViewCtx {
    pub fn new(all: &[Message], key: &str) -> ViewCtx {
        let mut threads: HashMap<i64, i64> = HashMap::new();
        // 해결 처리 글과 확인 응답은 답글 수에 넣지 않는다(확인 응답은 화면이 원글 아래에 따로 보여 준다).
        for m in all
            .iter()
            .filter(|m| m.kind != KIND_RESOLVE && m.kind != KIND_ACK)
        {
            *threads.entry(m.thread).or_insert(0) += 1;
        }
        ViewCtx {
            key: key.to_string(),
            ix: build_index(all),
            threads,
        }
    }

    /// 글 하나의 화면용 뷰. verified 는 사용자 글의 서명이 게시판 공개키로 검증될 때만 참이고,
    /// replies 는 스레드 시작 글(해결 글 제외)에만 값이 있으며 자기 자신, 해결 글, 확인 응답은 세지 않는다.
    pub fn view(&self, m: &Message) -> MessageView {
        let replies = if m.reply_to == 0 && m.kind != KIND_RESOLVE {
            let n = self.threads.get(&m.thread).copied().unwrap_or(0) - 1;
            n.max(0)
        } else {
            0
        };
        MessageView {
            id: m.id,
            thread: m.thread,
            reply_to: m.reply_to,
            room: room_of(m).to_string(),
            from: m.from.clone(),
            to: m.to.clone(),
            kind: m.kind.clone(),
            title: m.title.clone(),
            body: m.body.clone(),
            files: m.files.clone(),
            time: m.time.clone(),
            verified: m.from == USER_ID && verify_message(m, &self.key),
            resolved: self.ix.resolved.contains_key(&m.id),
            replies,
        }
    }
}

/// 받는 사람 목록을 소문자로 정리하고 빈 값·중복을 없앤 뒤 실제 참가자인지 확인한다.
/// 오류는 사용자에게 보일 문구다.
pub fn normalize_recipients(s: &Store, raw: &[String]) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for v in raw {
        let id: String = v.trim().chars().flat_map(char::to_lowercase).collect();
        if id.is_empty() || !seen.insert(id.clone()) {
            continue;
        }
        if !is_member_id(&id) || s.load_member(&id).is_err() {
            return Err(format!("참가자가 아닙니다: {id}"));
        }
        out.push(id);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sign::{public_key_string, sign_message};
    use crate::core::store::{
        init_store, KIND_ANSWER, KIND_DIRECTIVE, KIND_NOTE, KIND_WORK, ROOM_MAIN,
    };
    use ed25519_dalek::SigningKey;

    fn at(s: &str) -> DateTime<FixedOffset> {
        parse_rfc3339(s).unwrap()
    }

    fn member(id: &str, rooms: &[&str], state: &str, last_seen: &str) -> Member {
        let (model, session) = id.split_once('@').unwrap();
        Member {
            id: id.to_string(),
            model: model.to_string(),
            session: session.to_string(),
            rooms: rooms.iter().map(|r| r.to_string()).collect(),
            state: state.to_string(),
            last_seen: last_seen.to_string(),
            ..Default::default()
        }
    }

    fn msg(id: i64, thread: i64, reply_to: i64, kind: &str, from: &str, room: &str) -> Message {
        Message {
            id,
            thread,
            reply_to,
            room: room.to_string(),
            from: from.to_string(),
            kind: kind.to_string(),
            time: format!("2026-12-09T09:00:{id:02}+09:00"),
            ..Default::default()
        }
    }

    #[test]
    fn match_room_선택별_해당_여부() {
        let main = msg(1, 1, 0, KIND_WORK, "a@b", "");
        let seo = msg(2, 2, 0, KIND_WORK, "a@b", "seo");
        let all = msg(3, 3, 0, KIND_NOTE, "agora", "all");
        for m in [&main, &seo, &all] {
            assert!(match_room(m, ""), "빈 선택은 전체");
        }
        assert!(!match_room(&main, "all"));
        assert!(!match_room(&seo, "all"));
        assert!(match_room(&all, "all"));
        assert!(match_room(&seo, "seo"));
        assert!(!match_room(&main, "seo"));
        assert!(match_room(&all, "seo"), "방을 고르면 모든 방 공지도 포함");
        assert!(match_room(&main, ROOM_MAIN), "방 이름이 빈 글은 main");
    }

    #[test]
    fn member_online_기준() {
        let now = at("2026-12-09T09:00:00+09:00");
        let waiting = member("claude-opus-5.5@aaaa0001", &[], "waiting", "");
        assert!(
            member_online(&waiting, now),
            "대기 중이면 시각과 무관하게 접속 중"
        );

        let recent = member(
            "claude-opus-5.5@aaaa0002",
            &[],
            "active",
            "2026-12-09T08:55:00+09:00",
        );
        assert!(member_online(&recent, now));
        // 다른 오프셋으로 쓴 시각도 순간 기준으로 비교한다(23:55Z 는 09:00+09:00 의 5분 전).
        let utc = member(
            "claude-opus-5.5@aaaa0003",
            &[],
            "active",
            "2026-12-08T23:55:00+00:00",
        );
        assert!(member_online(&utc, now));
        let utc_old = member(
            "claude-opus-5.5@aaaa0008",
            &[],
            "active",
            "2026-12-08T23:40:00Z",
        );
        assert!(!member_online(&utc_old, now));
        // 시계 차이로 미래 시각이면 Go 와 같이 접속 중으로 본다.
        let future = member(
            "claude-opus-5.5@aaaa0009",
            &[],
            "active",
            "2026-12-09T09:30:00+09:00",
        );
        assert!(member_online(&future, now));

        let old = member(
            "claude-opus-5.5@aaaa0004",
            &[],
            "active",
            "2026-12-09T08:49:00+09:00",
        );
        assert!(!member_online(&old, now), "11분 전은 접속 중이 아님");
        let edge = member(
            "claude-opus-5.5@aaaa0005",
            &[],
            "active",
            "2026-12-09T08:50:00+09:00",
        );
        assert!(!member_online(&edge, now), "정확히 10분 전은 창 밖");

        let none = member("claude-opus-5.5@aaaa0006", &[], "active", "");
        assert!(!member_online(&none, now));
        let bad = member("claude-opus-5.5@aaaa0007", &[], "active", "어제");
        assert!(!member_online(&bad, now));
    }

    #[test]
    fn member_views_정렬_방_필터_상태() {
        let tmp = tempfile::tempdir().unwrap();
        let s = init_store(tmp.path()).unwrap();
        let a = member(
            "claude-opus-5.5@aaaa0001",
            &["seo"],
            "active",
            "2026-12-09T08:00:00+09:00",
        );
        let b = member(
            "gpt-5.1-codex@bbbb0002",
            &[],
            "idle",
            "2026-12-09T09:00:00+09:00",
        );
        let c = member(
            "gemini-2.5-pro@cccc0003",
            &["all"],
            "waiting",
            "읽을 수 없음",
        );
        for m in [&a, &b, &c] {
            s.save_member(m).unwrap();
        }

        let all = member_views(&s, "").unwrap();
        let ids: Vec<&str> = all.iter().map(|v| v.id.as_str()).collect();
        let want_ids = [b.id.as_str(), a.id.as_str(), c.id.as_str()];
        assert_eq!(ids, want_ids, "최근 활동 순, 읽지 못한 시각은 뒤");
        assert_eq!(all[0].state, "", "active·waiting 이 아닌 상태는 빈 문자열");
        assert_eq!(all[1].state, "active");
        assert_eq!(all[2].state, "waiting");
        assert_eq!(all[0].family, "gpt");
        assert_eq!(all[1].family, "claude");
        assert_eq!(all[0].rooms, ["main"], "방이 비면 main");
        assert_eq!(all[2].rooms, ["all"]);
        assert!(all[2].online, "대기 중은 접속 중");

        let seo = member_views(&s, "seo").unwrap();
        assert_eq!(seo.len(), 2, "seo: a 와 모든 방 참가자 c");
        assert_eq!(seo[0].id, a.id);
        assert_eq!(seo[1].id, c.id);
        let main = member_views(&s, "main").unwrap();
        assert_eq!(main[0].id, b.id);
        assert_eq!(main[1].id, c.id);
        assert_eq!(
            member_views(&s, "all").unwrap().len(),
            3,
            "all 은 모든 참가자"
        );
    }

    #[test]
    fn view_ctx_replies_resolved_verified() {
        let key = SigningKey::from_bytes(&[3u8; 32]);
        let pubkey = public_key_string(&key);
        let a = "claude-opus-5.5@aaaa0001";

        let mut root = msg(1, 1, 0, KIND_DIRECTIVE, USER_ID, "seo");
        root.to = vec![a.to_string()];
        root.body = "지시".to_string();
        sign_message(&mut root, &key);
        let answer = msg(2, 1, 1, KIND_ANSWER, a, "seo");
        let mut resolve = msg(3, 1, 1, KIND_RESOLVE, USER_ID, "seo");
        sign_message(&mut resolve, &key);
        let unsigned = msg(4, 4, 0, KIND_DIRECTIVE, USER_ID, "");
        let ack = msg(5, 1, 1, KIND_ACK, a, "seo");
        let all = vec![
            root.clone(),
            answer.clone(),
            resolve.clone(),
            unsigned.clone(),
            ack.clone(),
        ];

        let vc = ViewCtx::new(&all, &pubkey);
        let v1 = vc.view(&root);
        assert!(v1.verified && v1.resolved);
        assert_eq!(v1.replies, 1, "해결 글, 확인 응답, 자기 자신은 세지 않음");
        assert_eq!(v1.to, [a]);
        assert!(v1.files.is_empty());

        let v2 = vc.view(&answer);
        assert!(!v2.verified, "user 글만 검증한다");
        assert!(!v2.resolved);
        assert_eq!(v2.replies, 0, "답글에는 replies 가 없음");

        let v3 = vc.view(&resolve);
        assert!(v3.verified);
        assert_eq!(v3.replies, 0);
        assert_eq!(v3.reply_to, 1);

        let v5 = vc.view(&ack);
        assert_eq!((v5.kind.as_str(), v5.reply_to, v5.replies), ("ack", 1, 0));

        let v4 = vc.view(&unsigned);
        assert!(!v4.verified, "서명이 없으면 검증 실패");
        assert_eq!(v4.room, "main");
        assert!(v4.to.is_empty() && v4.files.is_empty());
        assert_eq!(v4.replies, 0);

        // 다른 공개키로 보면 검증 실패.
        let other = public_key_string(&SigningKey::from_bytes(&[4u8; 32]));
        assert!(!ViewCtx::new(&all, &other).view(&root).verified);
        // 컨텍스트가 비어 있으면 해결·답글 정보가 없다.
        let empty = ViewCtx::new(&[], &pubkey).view(&root);
        assert!(empty.verified && !empty.resolved);
        assert_eq!(empty.replies, 0);
    }

    #[test]
    fn view_json_필드_이름() {
        let v = ViewCtx::new(&[], "").view(&msg(5, 5, 0, KIND_NOTE, "agora", "all"));
        let j = serde_json::to_value(&v).unwrap();
        for k in [
            "id", "thread", "replyTo", "room", "from", "to", "kind", "title", "body", "files",
            "time", "verified", "resolved", "replies",
        ] {
            assert!(j.get(k).is_some(), "MessageView 에 {k} 가 있어야 함");
        }
        assert_eq!(j["replyTo"], 0);
        assert_eq!(j["to"], serde_json::json!([]));
        assert_eq!(j["files"], serde_json::json!([]));

        let mv = MemberView {
            id: "a@b".into(),
            model: "a".into(),
            family: "a".into(),
            focus: String::new(),
            rooms: vec![],
            state: String::new(),
            last_seen: "x".into(),
            online: false,
        };
        let j = serde_json::to_value(&mv).unwrap();
        assert_eq!(j["lastSeen"], "x");
        assert!(j.get("last_seen").is_none());

        let rv = RoomView {
            name: "main".into(),
            topic: String::new(),
            created: String::new(),
            members: 0,
            open: 0,
            total: 0,
            last: None,
        };
        assert!(serde_json::to_value(&rv).unwrap()["last"].is_null());
    }

    #[test]
    fn room_views_집계() {
        let tmp = tempfile::tempdir().unwrap();
        let s = init_store(tmp.path()).unwrap();
        s.save_room(&crate::core::store::Room {
            name: "seo".into(),
            topic: "SEO".into(),
            created: "2026-12-09T09:00:00+09:00".into(),
            created_by: USER_ID.into(),
        })
        .unwrap();
        s.save_member(&member("claude-opus-5.5@aaaa0001", &["seo"], "active", ""))
            .unwrap();
        s.save_member(&member("gpt-5.1-codex@bbbb0002", &["all"], "active", ""))
            .unwrap();

        let mut q = Message {
            from: "claude-opus-5.5@aaaa0001".into(),
            kind: crate::core::store::KIND_QUESTION.into(),
            room: "seo".into(),
            time: "2026-12-09T09:00:01+09:00".into(),
            ..Default::default()
        };
        s.add_message(&mut q).unwrap();
        let mut w = Message {
            from: "claude-opus-5.5@aaaa0001".into(),
            kind: KIND_WORK.into(),
            room: "seo".into(),
            time: "2026-12-09T09:00:02+09:00".into(),
            ..Default::default()
        };
        s.add_message(&mut w).unwrap();
        // w 를 해결 처리하면 열린 글에서 빠진다.
        let mut r = Message {
            from: USER_ID.into(),
            kind: KIND_RESOLVE.into(),
            room: "seo".into(),
            reply_to: w.id,
            thread: w.thread,
            time: "2026-12-09T09:00:03+09:00".into(),
            ..Default::default()
        };
        s.add_message(&mut r).unwrap();

        let rv = room_views(&s).unwrap();
        assert_eq!(rv.len(), 2);
        assert_eq!(rv[0].name, "main");
        assert_eq!(
            (rv[0].members, rv[0].total, rv[0].open),
            (1, 0, 0),
            "main 은 모든 방 참가자만"
        );
        assert!(rv[0].last.is_none());
        assert_eq!(rv[1].name, "seo");
        assert_eq!((rv[1].members, rv[1].total, rv[1].open), (2, 3, 1));
        assert_eq!(rv[1].last.as_deref(), Some("2026-12-09T09:00:03+09:00"));
        assert_eq!(rv[1].topic, "SEO");
    }

    #[test]
    fn normalize_recipients_정리와_검사() {
        let tmp = tempfile::tempdir().unwrap();
        let s = init_store(tmp.path()).unwrap();
        let a = member("claude-opus-5.5@aaaa0001", &[], "active", "");
        s.save_member(&a).unwrap();
        let raw = vec![
            format!("  {}  ", a.id.to_uppercase()),
            a.id.clone(),
            String::new(),
            "   ".to_string(),
        ];
        assert_eq!(
            normalize_recipients(&s, &raw).unwrap(),
            std::slice::from_ref(&a.id)
        );
        assert!(normalize_recipients(&s, &[]).unwrap().is_empty());
        assert_eq!(
            normalize_recipients(&s, &["Ghost@ZZZ".to_string()]).unwrap_err(),
            "참가자가 아닙니다: ghost@zzz"
        );
        assert_eq!(
            normalize_recipients(&s, &["../x".to_string()]).unwrap_err(),
            "참가자가 아닙니다: ../x"
        );
    }
}
