//! 게시판 파일 입출력 도우미(원자적 쓰기, 재시도 읽기, 파일 잠금 재시도, 난수·시각 문자열).

use std::fs;
use std::io;
use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, FixedOffset, Local, SecondsFormat};

/// 이름 바꾸기가 실패했을 때의 재시도 횟수와 간격. Windows 에서는 다른 프로세스가
/// 대상 파일을 읽는 순간 이름 바꾸기가 실패할 수 있다.
const RENAME_ATTEMPTS: u32 = 40;
const RENAME_INTERVAL: Duration = Duration::from_millis(25);

/// 읽기 실패 시의 재시도 횟수와 간격.
const READ_ATTEMPTS: u32 = 20;
const READ_INTERVAL: Duration = Duration::from_millis(20);

/// 파일 잠금 재시도 횟수와 간격(최대 약 2초).
const LOCK_ATTEMPTS: u32 = 40;
const LOCK_INTERVAL: Duration = Duration::from_millis(50);

/// 임시 파일에 다 쓴 뒤 이름을 바꿔, 읽는 쪽이 반쯤 쓰인 파일을 보지 않게 한다.
/// 이름 바꾸기가 끝내 실패하면 임시 파일을 지우고 마지막 오류를 돌려준다.
pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "파일 이름이 없는 경로입니다"))?
        .to_string_lossy();
    let tmp = path.with_file_name(format!(".tmp-{}-{}", name, rand_hex(4)));
    fs::write(&tmp, data)?;
    let mut last: Option<io::Error> = None;
    for i in 0..RENAME_ATTEMPTS {
        match fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(e) => last = Some(e),
        }
        if i + 1 < RENAME_ATTEMPTS {
            sleep(RENAME_INTERVAL);
        }
    }
    let _ = fs::remove_file(&tmp);
    Err(last.unwrap_or_else(|| io::Error::other("파일 이름을 바꾸지 못했습니다")))
}

/// 다른 프로세스가 파일을 잠깐 붙잡고 있어도 읽을 수 있게 재시도하며 읽는다.
/// 파일이 없으면(NotFound) 재시도 없이 바로 돌려준다.
pub fn read_retry(path: &Path) -> io::Result<Vec<u8>> {
    let mut last: Option<io::Error> = None;
    for i in 0..READ_ATTEMPTS {
        match fs::read(path) {
            Ok(data) => return Ok(data),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(e),
            Err(e) => last = Some(e),
        }
        if i + 1 < READ_ATTEMPTS {
            sleep(READ_INTERVAL);
        }
    }
    Err(last.unwrap_or_else(|| io::Error::other("파일을 읽지 못했습니다")))
}

/// 다른 프로그램이 파일을 사용 중이어서 생긴 실패인지 알려 준다.
/// Windows 의 공유 위반(32)·잠금 위반(33)·매핑된 파일(1224)만 해당한다.
#[cfg(windows)]
pub fn is_file_lock_err(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(32 | 33 | 1224))
}

/// Windows 가 아닌 OS 에서는 파일 잠금 오류가 없다.
#[cfg(not(windows))]
pub fn is_file_lock_err(_e: &io::Error) -> bool {
    false
}

/// 다른 프로그램이 파일을 잠깐 붙잡아 생긴 실패면 잠시 기다렸다가 다시 시도한다(최대 약 2초).
/// 마지막 시도 뒤에는 쉬지 않는다.
pub fn retry_file_lock<T>(mut op: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut attempt = 0;
    loop {
        match op() {
            Ok(v) => return Ok(v),
            Err(e) => {
                attempt += 1;
                if !is_file_lock_err(&e) || attempt >= LOCK_ATTEMPTS {
                    return Err(e);
                }
            }
        }
        sleep(LOCK_INTERVAL);
    }
}

/// 다른 프로그램이 파일을 붙잡고 있어 실패한 경우에 사용자가 할 일을 덧붙인다.
/// 오류 종류(kind)는 그대로 유지한다.
pub fn file_lock_hint(e: io::Error) -> io::Error {
    if is_file_lock_err(&e) {
        return io::Error::new(
            e.kind(),
            format!(
                "{e}\n  다른 프로그램(편집기·Git·백신·검색 색인 등)이 이 파일을 열고 있습니다. 그 프로그램을 닫거나 잠시 뒤 다시 실행하세요"
            ),
        );
    }
    e
}

/// 난수 n 바이트의 16진수 문자열. 난수를 얻지 못하면 현재 시각(나노초)의 16진수를 쓴다.
pub fn rand_hex(n_bytes: usize) -> String {
    let mut buf = vec![0u8; n_bytes];
    match getrandom::fill(&mut buf) {
        Ok(()) => hex::encode(buf),
        Err(_) => {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            format!("{nanos:x}")
        }
    }
}

/// 로컬 시각의 RFC 3339 문자열(초 단위, 오프셋 `+09:00`, UTC 면 `Z`).
pub fn now_rfc3339() -> String {
    Local::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// RFC 3339 시각을 읽는다. 형식이 틀리면 None.
pub fn parse_rfc3339(s: &str) -> Option<DateTime<FixedOffset>> {
    DateTime::parse_from_rfc3339(s).ok()
}

/// 디렉터리가 있으면 true. 읽을 수 없거나 파일이면 false.
pub fn is_dir(p: &Path) -> bool {
    fs::metadata(p).map(|m| m.is_dir()).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn write_atomic_새_파일을_쓰고_임시_파일을_남기지_않는다() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.json");
        write_atomic(&p, b"hello").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"hello");
        let names: Vec<String> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["a.json".to_string()]);
    }

    #[test]
    fn write_atomic_기존_파일을_덮어쓴다() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.json");
        write_atomic(&p, b"first").unwrap();
        write_atomic(&p, b"second").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"second");
    }

    #[test]
    fn write_atomic_디렉터리가_없으면_실패한다() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("none").join("a.json");
        assert!(write_atomic(&p, b"x").is_err());
    }

    #[test]
    fn read_retry_없는_파일은_바로_not_found() {
        let dir = tempfile::tempdir().unwrap();
        let start = Instant::now();
        let e = read_retry(&dir.path().join("none.json")).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
        assert!(start.elapsed() < Duration::from_millis(300));
    }

    #[test]
    fn read_retry_파일_내용을_읽는다() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.txt");
        fs::write(&p, "안녕").unwrap();
        assert_eq!(read_retry(&p).unwrap(), "안녕".as_bytes());
    }

    #[test]
    fn retry_file_lock_성공하면_한_번만_실행한다() {
        let mut calls = 0;
        let v = retry_file_lock(|| {
            calls += 1;
            Ok(7)
        })
        .unwrap();
        assert_eq!(v, 7);
        assert_eq!(calls, 1);
    }

    #[test]
    fn retry_file_lock_잠금이_아닌_오류는_재시도하지_않는다() {
        let mut calls = 0;
        let e = retry_file_lock::<()>(|| {
            calls += 1;
            Err(io::Error::new(io::ErrorKind::PermissionDenied, "거부"))
        })
        .unwrap_err();
        assert_eq!(calls, 1);
        assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
    }

    #[cfg(windows)]
    #[test]
    fn retry_file_lock_잠금_오류는_재시도해서_성공한다() {
        let mut calls = 0;
        let v = retry_file_lock(|| {
            calls += 1;
            if calls < 3 {
                Err(io::Error::from_raw_os_error(32))
            } else {
                Ok(calls)
            }
        })
        .unwrap();
        assert_eq!(v, 3);
    }

    #[cfg(windows)]
    #[test]
    fn is_file_lock_err_윈도우_코드를_판별한다() {
        for code in [32, 33, 1224] {
            assert!(is_file_lock_err(&io::Error::from_raw_os_error(code)));
        }
        assert!(!is_file_lock_err(&io::Error::from_raw_os_error(5)));
        assert!(!is_file_lock_err(&io::Error::other("x")));
    }

    #[cfg(windows)]
    #[test]
    fn file_lock_hint_잠금_오류에_안내를_붙이고_kind를_유지한다() {
        let src = io::Error::from_raw_os_error(32);
        let kind = src.kind();
        let e = file_lock_hint(src);
        assert_eq!(e.kind(), kind);
        let msg = e.to_string();
        assert!(msg.contains(
            "\n  다른 프로그램(편집기·Git·백신·검색 색인 등)이 이 파일을 열고 있습니다."
        ));
    }

    #[test]
    fn file_lock_hint_다른_오류는_그대로_둔다() {
        let e = file_lock_hint(io::Error::new(io::ErrorKind::NotFound, "없음"));
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
        assert_eq!(e.to_string(), "없음");
    }

    #[test]
    fn rand_hex_길이와_문자를_지킨다() {
        let a = rand_hex(4);
        assert_eq!(a.len(), 8);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(rand_hex(16).len(), 32);
        assert_ne!(rand_hex(16), rand_hex(16));
        assert_eq!(rand_hex(0), "");
    }

    #[test]
    fn now_rfc3339_파싱되고_초_단위다() {
        let s = now_rfc3339();
        let t = parse_rfc3339(&s).expect("파싱 가능해야 한다");
        assert_eq!(t.timestamp_subsec_nanos(), 0);
        assert!(!s.contains('.'));
    }

    #[test]
    fn parse_rfc3339_형식이_틀리면_none() {
        assert!(parse_rfc3339("").is_none());
        assert!(parse_rfc3339("2026-12-09").is_none());
        assert!(parse_rfc3339("2026-12-09T09:00:00").is_none());
        let t = parse_rfc3339("2026-12-09T09:00:00+09:00").unwrap();
        assert_eq!(t.offset().local_minus_utc(), 9 * 3600);
        assert!(parse_rfc3339("2026-12-09T00:00:00Z").is_some());
    }

    #[test]
    fn is_dir_디렉터리만_true() {
        let dir = tempfile::tempdir().unwrap();
        assert!(is_dir(dir.path()));
        let f = dir.path().join("f.txt");
        fs::write(&f, "x").unwrap();
        assert!(!is_dir(&f));
        assert!(!is_dir(&dir.path().join("none")));
    }
}
