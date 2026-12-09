//! 실시간 구독. 구독마다 스레드 하나가 게시판을 주기적으로 다시 읽어 `agora://stream` 이벤트를
//! 구독을 시작한 창에만 보낸다. 읽기 로직(`StreamPoller`)은 Tauri 와 분리해 단위 테스트한다.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, EventTarget};

use crate::core::board::board_user_key;
use crate::core::service::{ApiError, ApiResult};
use crate::core::store::Store;
use crate::core::views::{match_room, member_views, MemberView, MessageView, ViewCtx};

/// 화면이 듣는 이벤트 이름.
pub const STREAM_EVENT: &str = "agora://stream";
/// 한 번에 보내는 새 글 이벤트의 최대 개수. 넘는 글은 다음 주기에 보낸다.
pub const MAX_MESSAGES_PER_TICK: usize = 100;
/// 새 글을 확인하는 간격.
const MESSAGES_INTERVAL: Duration = Duration::from_secs(1);
/// 참가자 목록을 다시 읽는 간격.
const MEMBERS_INTERVAL: Duration = Duration::from_secs(5);
/// 구독 종료 요청을 확인하는 간격.
const STOP_CHECK_INTERVAL: Duration = Duration::from_millis(100);

/// 화면으로 보내는 이벤트 페이로드. `type` 은 "message" 또는 "members" 이다.
#[derive(Serialize, Clone, Debug)]
struct StreamEvent<T> {
    sub: u64,
    #[serde(rename = "type")]
    kind: &'static str,
    data: T,
}

/// 구독 하나의 종료 신호와 소속 창.
struct SubHandle {
    window_label: String,
    stop: Arc<AtomicBool>,
}

#[derive(Default)]
struct SubsInner {
    /// 마지막으로 나눠 준 구독 번호. 번호는 1부터 시작한다.
    last: u64,
    map: HashMap<u64, SubHandle>,
    /// 창 label 별 세대 번호. 창의 구독을 모두 멈출 때마다 1씩 오른다. 없는 창은 0이다.
    generations: HashMap<String, u64>,
    /// 모든 창에 더해지는 세대 번호. 모든 구독을 멈출 때 1씩 오른다.
    all_generation: u64,
}

impl SubsInner {
    fn generation_of(&self, label: &str) -> u64 {
        self.generations.get(label).copied().unwrap_or(0) + self.all_generation
    }
}

/// 살아 있는 구독 목록. 앱 상태로 두고 명령과 창 이벤트 처리기가 함께 쓴다.
#[derive(Default)]
pub struct Subscriptions {
    inner: Mutex<SubsInner>,
}

impl Subscriptions {
    fn lock(&self) -> MutexGuard<'_, SubsInner> {
        // 잠금을 쥔 스레드가 죽어도 목록은 일관되므로 그대로 쓴다.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 창의 현재 세대 번호. 구독을 준비하기 전에 읽어 두었다가 `add` 에 넘긴다.
    pub fn generation(&self, label: &str) -> u64 {
        self.lock().generation_of(label)
    }

    /// 구독을 등록하고 새 번호를 돌려준다. `generation` 은 구독 준비를 시작할 때 읽어 둔 창의 세대 번호이다.
    /// 그 사이에 창의 구독이 모두 멈추었으면(새로고침·닫힘) 등록하지 않고 `stop` 을 세운 뒤 None 을 돌려준다.
    /// 세대 확인과 등록은 같은 잠금 안에서 하므로, `stop_window` 가 그 사이에 끼어들 수 없다.
    pub fn add(&self, label: String, generation: u64, stop: Arc<AtomicBool>) -> Option<u64> {
        let mut g = self.lock();
        if g.generation_of(&label) != generation {
            stop.store(true, Ordering::Relaxed);
            return None;
        }
        g.last += 1;
        let sub = g.last;
        g.map.insert(
            sub,
            SubHandle {
                window_label: label,
                stop,
            },
        );
        Some(sub)
    }

    /// 구독을 멈추고 목록에서 뺀다. 모르는 번호는 무시한다.
    pub fn remove(&self, sub: u64) {
        if let Some(h) = self.lock().map.remove(&sub) {
            h.stop.store(true, Ordering::Relaxed);
        }
    }

    /// 창 하나의 구독을 모두 멈추고 목록에서 빼며, 그 창의 세대 번호를 올려
    /// 아직 등록되지 않은(준비 중인) 구독이 뒤늦게 등록되지 못하게 한다.
    pub fn stop_window(&self, label: &str) {
        let mut g = self.lock();
        *g.generations.entry(label.to_string()).or_insert(0) += 1;
        g.map.retain(|_, h| {
            if h.window_label == label {
                h.stop.store(true, Ordering::Relaxed);
                false
            } else {
                true
            }
        });
    }

    /// 모든 구독을 멈추고 목록을 비우며, 모든 창의 세대 번호를 올린다(구독이 없는 창도 포함).
    pub fn stop_all(&self) {
        let mut g = self.lock();
        g.all_generation += 1;
        for (_, h) in g.map.drain() {
            h.stop.store(true, Ordering::Relaxed);
        }
    }
}

/// 게시판을 다시 읽어 새로 보낼 것을 가려내는 상태. 구독 하나가 하나씩 가진다.
pub struct StreamPoller {
    store: Store,
    /// 방 선택. 빈 문자열은 전체다.
    sel: String,
    /// 여기까지 확인한 글 번호.
    cursor: i64,
    /// 직전에 보낸 참가자 목록의 JSON. 바뀌었는지 비교하는 데만 쓴다.
    last_members: Option<String>,
}

impl StreamPoller {
    pub fn new(store: Store, sel: String, after: i64) -> Self {
        StreamPoller {
            store,
            sel,
            cursor: after,
            last_members: None,
        }
    }

    /// cursor 이후의 새 글 중 선택한 방의 글을 번호 순서로 돌려준다(최대 `MAX_MESSAGES_PER_TICK` 개).
    /// 읽기에 실패하면 cursor 를 그대로 두고 빈 목록을 돌려주어 다음 주기에 다시 시도한다.
    /// 100개에 이르러 멈추면 cursor 는 마지막으로 처리한 글에, 끝까지 봤으면 빠짐없이 확인한 위치(safe)에 둔다.
    pub fn poll_messages(&mut self) -> Vec<MessageView> {
        let Ok((msgs, safe)) = self.store.scan(self.cursor) else {
            return Vec::new();
        };
        let mut fresh = Vec::new();
        let mut next_cursor = safe;
        for m in msgs {
            if !match_room(&m, &self.sel) {
                continue;
            }
            let id = m.id;
            fresh.push(m);
            if fresh.len() >= MAX_MESSAGES_PER_TICK {
                next_cursor = id;
                break;
            }
        }
        if fresh.is_empty() {
            self.cursor = next_cursor;
            return Vec::new();
        }
        // 해결 상태와 답글 수는 게시판 전체에서 계산한다.
        let Ok((all, _)) = self.store.scan(0) else {
            return Vec::new();
        };
        let vc = ViewCtx::new(&all, &board_user_key(&self.store.root));
        self.cursor = next_cursor;
        fresh.iter().map(|m| vc.view(m)).collect()
    }

    /// 참가자 목록이 직전에 보낸 것과 달라졌을 때(또는 `force`) 새 목록을 돌려준다.
    /// 읽기에 실패하면 빈 목록으로 본다.
    pub fn poll_members(&mut self, force: bool) -> Option<Vec<MemberView>> {
        let views = member_views(&self.store, &self.sel).unwrap_or_default();
        let json = serde_json::to_string(&views).unwrap_or_default();
        if !force && self.last_members.as_deref() == Some(json.as_str()) {
            return None;
        }
        self.last_members = Some(json);
        Some(views)
    }
}

/// 구독 하나를 등록하고 폴링 스레드를 시작한다. 이벤트는 `window_label` 창에만 보낸다.
/// 스레드는 `Subscriptions` 에서 구독이 멈출 때(unsubscribe·창 새로고침·창 닫힘) 끝난다.
/// `generation` 은 구독 준비를 시작할 때 읽은 창의 세대 번호이다. 그 사이에 창이 새로고침되었거나 닫혔으면
/// 스레드를 만들지 않고 오류를 돌려준다.
pub fn start_stream(
    app: AppHandle,
    subs: &Subscriptions,
    window_label: String,
    generation: u64,
    poller: StreamPoller,
) -> ApiResult<u64> {
    let stop = Arc::new(AtomicBool::new(false));
    let Some(sub) = subs.add(window_label.clone(), generation, stop.clone()) else {
        return Err(ApiError::internal("창이 다시 열려 구독을 취소했습니다"));
    };
    let spawned = thread::Builder::new()
        .name(format!("agora-stream-{sub}"))
        .spawn(move || stream_loop(app, window_label, sub, stop, poller));
    if let Err(e) = spawned {
        subs.remove(sub);
        return Err(ApiError::internal(format!(
            "실시간 구독을 시작하지 못했습니다: {e}"
        )));
    }
    Ok(sub)
}

/// 시작할 때 참가자 목록과 새 글을 보내고, 그 뒤 1초마다 새 글을, 5초마다 바뀐 참가자 목록을 보낸다.
fn stream_loop(
    app: AppHandle,
    label: String,
    sub: u64,
    stop: Arc<AtomicBool>,
    mut poller: StreamPoller,
) {
    let send_members = |poller: &mut StreamPoller, force: bool| {
        if let Some(data) = poller.poll_members(force) {
            emit(&app, &label, sub, "members", data);
        }
    };
    let send_messages = |poller: &mut StreamPoller| {
        for data in poller.poll_messages() {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            emit(&app, &label, sub, "message", data);
        }
    };

    send_members(&mut poller, true);
    send_messages(&mut poller);
    let mut next_messages = Instant::now() + MESSAGES_INTERVAL;
    let mut next_members = Instant::now() + MEMBERS_INTERVAL;
    loop {
        thread::sleep(STOP_CHECK_INTERVAL);
        if stop.load(Ordering::Relaxed) {
            return;
        }
        if Instant::now() >= next_messages {
            send_messages(&mut poller);
            next_messages = Instant::now() + MESSAGES_INTERVAL;
        }
        if stop.load(Ordering::Relaxed) {
            return;
        }
        if Instant::now() >= next_members {
            send_members(&mut poller, false);
            next_members = Instant::now() + MEMBERS_INTERVAL;
        }
    }
}

/// 이벤트 하나를 해당 창에만 보낸다. 창이 이미 없어졌어도 구독은 창 이벤트 처리기가 정리하므로 오류는 무시한다.
fn emit<T: Serialize + Clone>(app: &AppHandle, label: &str, sub: u64, kind: &'static str, data: T) {
    let _ = app.emit_to(
        EventTarget::webview_window(label),
        STREAM_EVENT,
        StreamEvent { sub, kind, data },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::fsutil::now_rfc3339;
    use crate::core::store::{
        fmt_id, init_store, Member, Message, KIND_NOTE, MSG_SUBDIR, ROOM_ALL,
    };

    fn new_store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let s = init_store(dir.path()).unwrap();
        (dir, s)
    }

    fn post(s: &Store, room: &str, body: &str) -> i64 {
        let mut m = Message {
            from: "claude-opus-5.5@6c382c18".into(),
            kind: KIND_NOTE.into(),
            room: room.into(),
            body: body.into(),
            ..Default::default()
        };
        s.add_message(&mut m).unwrap();
        m.id
    }

    fn ids(v: &[MessageView]) -> Vec<i64> {
        v.iter().map(|m| m.id).collect()
    }

    fn member(id: &str) -> Member {
        Member {
            id: id.into(),
            model: "claude-opus-5.5".into(),
            session: "s1".into(),
            joined: now_rfc3339(),
            last_seen: now_rfc3339(),
            ..Default::default()
        }
    }

    #[test]
    fn 방_main_선택은_main과_all_글을_받는다() {
        let (_d, s) = new_store();
        let a = post(&s, "", "기본");
        post(&s, "dev", "다른 방");
        let c = post(&s, ROOM_ALL, "공지");
        let d = post(&s, "main", "main");
        let mut p = StreamPoller::new(s, "main".into(), 0);
        assert_eq!(ids(&p.poll_messages()), vec![a, c, d]);
        assert!(p.poll_messages().is_empty());
    }

    #[test]
    fn 방_all_선택은_all_글만_받는다() {
        let (_d, s) = new_store();
        post(&s, "", "기본");
        let b = post(&s, ROOM_ALL, "공지");
        post(&s, "dev", "다른 방");
        let mut p = StreamPoller::new(s, ROOM_ALL.into(), 0);
        assert_eq!(ids(&p.poll_messages()), vec![b]);
    }

    #[test]
    fn 방_선택이_비면_전체_글을_받는다() {
        let (_d, s) = new_store();
        let a = post(&s, "", "기본");
        let b = post(&s, "dev", "다른 방");
        let c = post(&s, ROOM_ALL, "공지");
        let mut p = StreamPoller::new(s, String::new(), 0);
        assert_eq!(ids(&p.poll_messages()), vec![a, b, c]);
    }

    #[test]
    fn after_이후_글만_받고_이어서_새_글만_받는다() {
        let (_d, s) = new_store();
        post(&s, "", "1");
        let second = post(&s, "", "2");
        let third = post(&s, "", "3");
        let mut p = StreamPoller::new(Store::new(s.root.clone()), String::new(), second - 1);
        assert_eq!(ids(&p.poll_messages()), vec![second, third]);
        assert!(p.poll_messages().is_empty());
        let fourth = post(&s, "", "4");
        assert_eq!(ids(&p.poll_messages()), vec![fourth]);
    }

    #[test]
    fn 한_주기에_100개까지만_보내고_cursor가_이어진다() {
        let (_d, s) = new_store();
        for i in 0..250 {
            post(&s, "", &format!("글 {i}"));
        }
        let mut p = StreamPoller::new(s, String::new(), 0);
        let first = p.poll_messages();
        assert_eq!(first.len(), 100);
        assert_eq!(ids(&first), (1..=100).collect::<Vec<_>>());
        assert_eq!(p.cursor, 100);
        let second = p.poll_messages();
        assert_eq!(ids(&second), (101..=200).collect::<Vec<_>>());
        assert_eq!(p.cursor, 200);
        let third = p.poll_messages();
        assert_eq!(ids(&third), (201..=250).collect::<Vec<_>>());
        assert_eq!(p.cursor, 250);
        assert!(p.poll_messages().is_empty());
    }

    #[test]
    fn 작성_중인_번호_앞에서_멈췄다가_파일이_생기면_받는다() {
        let (_d, s) = new_store();
        let first = post(&s, "", "1");
        let pending = s.reserve_id().unwrap();
        let after = post(&s, "", "3");
        let mut p = StreamPoller::new(Store::new(s.root.clone()), String::new(), 0);
        assert_eq!(ids(&p.poll_messages()), vec![first]);
        assert_eq!(p.cursor, first);
        assert!(p.poll_messages().is_empty());
        assert_eq!(p.cursor, first);

        let m = Message {
            id: pending,
            thread: pending,
            from: "claude-opus-5.5@6c382c18".into(),
            kind: KIND_NOTE.into(),
            body: "늦게 완성".into(),
            time: now_rfc3339(),
            ..Default::default()
        };
        let path = s
            .root
            .join(MSG_SUBDIR)
            .join(format!("{}.json", fmt_id(pending)));
        std::fs::write(path, serde_json::to_vec_pretty(&m).unwrap()).unwrap();
        assert_eq!(ids(&p.poll_messages()), vec![pending, after]);
        assert_eq!(p.cursor, after);
    }

    #[test]
    fn 읽은_글은_해결_상태와_답글_수를_전체에서_계산한다() {
        let (_d, s) = new_store();
        let root = post(&s, "", "질문");
        let mut reply = Message {
            from: "claude-opus-5.5@6c382c18".into(),
            kind: KIND_NOTE.into(),
            reply_to: root,
            thread: root,
            body: "답글".into(),
            ..Default::default()
        };
        s.add_message(&mut reply).unwrap();
        // 답글만 새 글이어도 시작 글의 답글 수는 전체 기준이다.
        let mut p = StreamPoller::new(s, String::new(), 0);
        let v = p.poll_messages();
        assert_eq!(ids(&v), vec![root, reply.id]);
        assert_eq!(v[0].replies, 1);
    }

    #[test]
    fn 참가자_목록은_처음과_변화_force일_때만_보낸다() {
        let (_d, s) = new_store();
        let mut p = StreamPoller::new(Store::new(s.root.clone()), String::new(), 0);
        let first = p
            .poll_members(false)
            .expect("처음에는 빈 목록이라도 보낸다");
        assert!(first.is_empty());
        assert!(p.poll_members(false).is_none());
        assert_eq!(p.poll_members(true).map(|v| v.len()), Some(0));
        assert!(p.poll_members(false).is_none());

        s.save_member(&member("claude-opus-5.5@6c382c18")).unwrap();
        let added = p.poll_members(false).expect("참가자가 늘면 보낸다");
        assert_eq!(added.len(), 1);
        assert_eq!(added[0].id, "claude-opus-5.5@6c382c18");
        assert!(p.poll_members(false).is_none());

        s.save_member(&member("codex-gpt-5@11112222")).unwrap();
        assert_eq!(p.poll_members(false).map(|v| v.len()), Some(2));
    }

    fn flag() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    #[test]
    fn 구독_번호는_1부터_늘고_창_단위로_멈춘다() {
        let subs = Subscriptions::default();
        let (a, b, c) = (flag(), flag(), flag());
        assert_eq!(subs.add("main".into(), 0, a.clone()), Some(1));
        assert_eq!(subs.add("main".into(), 0, b.clone()), Some(2));
        assert_eq!(subs.add("other".into(), 0, c.clone()), Some(3));

        subs.stop_window("main");
        assert!(a.load(Ordering::Relaxed));
        assert!(b.load(Ordering::Relaxed));
        assert!(!c.load(Ordering::Relaxed));

        // 모르는 번호와 이미 뺀 번호는 무시한다.
        subs.remove(1);
        subs.remove(99);
        assert!(!c.load(Ordering::Relaxed));
        subs.remove(3);
        assert!(c.load(Ordering::Relaxed));
        let g = subs.generation("main");
        assert_eq!(subs.add("main".into(), g, flag()), Some(4));
    }

    #[test]
    fn 세대가_같으면_정상_등록된다() {
        let subs = Subscriptions::default();
        assert_eq!(subs.generation("main"), 0);
        let stop = flag();
        assert_eq!(subs.add("main".into(), 0, stop.clone()), Some(1));
        assert!(!stop.load(Ordering::Relaxed));
        assert_eq!(subs.lock().map.len(), 1);

        // 창 구독을 멈춘 뒤에 새로 읽은 세대로는 등록된다.
        subs.stop_window("main");
        let g = subs.generation("main");
        assert_eq!(g, 1);
        let stop2 = flag();
        assert_eq!(subs.add("main".into(), g, stop2.clone()), Some(2));
        assert!(!stop2.load(Ordering::Relaxed));
        assert_eq!(subs.lock().map.len(), 1);
    }

    #[test]
    fn 세대가_바뀐_뒤_등록하면_등록되지_않고_멈춘다() {
        let subs = Subscriptions::default();
        let g = subs.generation("main");
        // 구독 준비 중에 창이 새로고침되어 stop_window 가 먼저 돈다.
        subs.stop_window("main");
        let stop = flag();
        assert_eq!(subs.add("main".into(), g, stop.clone()), None);
        assert!(stop.load(Ordering::Relaxed));
        assert!(subs.lock().map.is_empty());
        // 취소된 구독은 번호도 쓰지 않는다.
        assert_eq!(
            subs.add("main".into(), subs.generation("main"), flag()),
            Some(1)
        );
    }

    #[test]
    fn 세대는_창마다_따로_센다() {
        let subs = Subscriptions::default();
        let g_other = subs.generation("other");
        subs.stop_window("main");
        assert_eq!(subs.generation("main"), 1);
        assert_eq!(subs.generation("other"), 0);
        let stop = flag();
        assert_eq!(subs.add("other".into(), g_other, stop.clone()), Some(1));
        assert!(!stop.load(Ordering::Relaxed));
    }

    #[test]
    fn stop_all은_모든_구독을_멈추고_준비_중인_구독도_막는다() {
        let subs = Subscriptions::default();
        let (a, b) = (flag(), flag());
        subs.add("main".into(), 0, a.clone());
        subs.add("other".into(), 0, b.clone());
        subs.stop_all();
        assert!(a.load(Ordering::Relaxed));
        assert!(b.load(Ordering::Relaxed));
        assert!(subs.lock().map.is_empty());
        let late = flag();
        assert_eq!(subs.add("main".into(), 0, late.clone()), None);
        assert!(late.load(Ordering::Relaxed));
    }

    #[test]
    fn 이벤트_페이로드의_필드_이름() {
        let e = StreamEvent {
            sub: 7,
            kind: "members",
            data: Vec::<MemberView>::new(),
        };
        assert_eq!(
            serde_json::to_string(&e).unwrap(),
            r#"{"sub":7,"type":"members","data":[]}"#
        );
    }
}
