//! 지침 파일(CLAUDE.md·AGENTS.md·GEMINI.md)의 agora 안내 블록 처리.
//! 지침 파일은 UTF-8 이 아닐 수 있으므로 내용은 항상 바이트로 다루고, 블록 밖의 내용·BOM·줄바꿈 방식을 그대로 둔다.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use super::assets::{render_agent_block, EXE_HINT_PREFIX};
use super::fsutil::{file_lock_hint, retry_file_lock};

pub const MARKER_START: &str = "<!-- agora:start -->";
pub const MARKER_END: &str = "<!-- agora:end -->";
pub const AGENT_FILES: [&str; 3] = ["CLAUDE.md", "AGENTS.md", "GEMINI.md"];

/// 실행 파일 경로가 exe 인 안내 블록을 만든다. exe 가 없거나 비어 있으면 경로 줄을 넣지 않는다.
pub fn agent_block_for(exe: Option<&str>) -> String {
    render_agent_block(exe.unwrap_or(""))
}

/// 바이트열 h 안에서 n 이 처음 나오는 위치. n 이 비어 있으면 0.
fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    if n.is_empty() {
        return Some(0);
    }
    h.windows(n.len()).position(|w| w == n)
}

/// h 안의 from 을 모두 to 로 바꾼다(겹치지 않게 앞에서부터).
fn replace_all(h: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    if from.is_empty() {
        return h.to_vec();
    }
    let mut out = Vec::with_capacity(h.len());
    let mut rest = h;
    while let Some(i) = find(rest, from) {
        out.extend_from_slice(&rest[..i]);
        out.extend_from_slice(to);
        rest = &rest[i + from.len()..];
    }
    out.extend_from_slice(rest);
    out
}

/// 시작 마커와 그 뒤의 끝 마커 위치. 둘 다 있고 끝이 시작보다 뒤여야 한다.
fn block_span(s: &[u8]) -> Option<(usize, usize)> {
    let start = find(s, MARKER_START.as_bytes())?;
    let end = find(s, MARKER_END.as_bytes())?;
    (end > start).then_some((start, end))
}

/// 지침 파일 내용에 agora 블록(시작·끝 마커 쌍)이 있는지 알려 준다.
pub fn has_block(content: &[u8]) -> bool {
    block_span(content).is_some()
}

/// 지침 파일 내용 s 에 agora 블록을 넣거나 바꾼 결과와 그 종류("추가"·"갱신")를 돌려준다.
/// 블록의 줄바꿈은 파일의 방식(CRLF/LF)에 맞춘다.
pub fn with_block(s: &[u8], block: &str) -> (Vec<u8>, &'static str) {
    let nl: &[u8] = if find(s, b"\r\n").is_some() {
        b"\r\n"
    } else {
        b"\n"
    };
    let blk = replace_all(block.as_bytes(), b"\n", nl);
    if let Some((start, end)) = block_span(s) {
        let tail = &s[end + MARKER_END.len()..];
        let mut out = Vec::with_capacity(start + blk.len() + tail.len());
        out.extend_from_slice(&s[..start]);
        out.extend_from_slice(&blk);
        out.extend_from_slice(tail);
        return (out, "갱신");
    }
    let mut out = s.to_vec();
    if !out.is_empty() && !out.ends_with(nl) {
        out.extend_from_slice(nl);
    }
    if !out.is_empty() {
        out.extend_from_slice(nl);
    }
    out.extend_from_slice(&blk);
    out.extend_from_slice(nl);
    (out, "추가")
}

/// 블록에서 줄바꿈 방식을 LF 로 맞추고 실행 파일 경로 줄(EXE_HINT_PREFIX 로 시작하는 줄)을 뺀다.
pub fn strip_exe_hint(block: &[u8]) -> Vec<u8> {
    let lf = replace_all(block, b"\r\n", b"\n");
    let prefix = EXE_HINT_PREFIX.as_bytes();
    let kept: Vec<&[u8]> = lf
        .split(|&b| b == b'\n')
        .filter(|l| !l.starts_with(prefix))
        .collect();
    kept.join(&b'\n')
}

/// 지침 파일 내용 s 에 이미 있는 agora 블록이 block 과 실행 파일 경로 줄만 다르거나 완전히 같은지 알려 준다.
/// 블록이 없으면 false 다. 줄바꿈 방식(CRLF/LF)의 차이는 무시한다.
pub fn block_equivalent(s: &[u8], block: &str) -> bool {
    let Some((start, end)) = block_span(s) else {
        return false;
    };
    let cur = &s[start..end + MARKER_END.len()];
    strip_exe_hint(cur) == strip_exe_hint(block.as_bytes())
}

/// 열린 파일의 위치 p 부터 data 를 덮어쓴다(길이는 늘 수 있다).
fn write_at(f: &mut File, data: &[u8], p: u64) -> io::Result<()> {
    f.seek(SeekFrom::Start(p))?;
    f.write_all(data)
}

/// 열린 파일의 내용을 prev 에서 next 로 바꾼다.
/// Git·검색 색인·백신 같은 다른 프로그램이 파일을 메모리 매핑해 두면 Windows 는 파일 길이를 줄이는 쓰기
/// (O_TRUNC 포함)를 ERROR_USER_MAPPED_FILE 로 거부하고, 이름 바꾸기 교체도 거부할 수 있다.
/// 반면 자르지 않는 덮어쓰기와 늘리기는 허용되므로, 내용이 달라지는 지점부터만 덮어쓰고 짧아질 때만 길이를 줄인다.
/// 길이 줄이기를 먼저 해서, 그것이 실패하면 원본이 바뀌지 않은 채로 남는다.
/// 덮어쓰기가 실패하면 원본 내용을 다시 써서 되돌리기를 한 번 시도한다.
pub fn rewrite_in_place(f: &mut File, prev: &[u8], next: &[u8]) -> io::Result<()> {
    let p = prev.iter().zip(next).take_while(|(a, b)| a == b).count();
    if next.len() < prev.len() {
        retry_file_lock(|| f.set_len(next.len() as u64))?;
    }
    if let Err(e) = write_at(f, &next[p..], p as u64) {
        if write_at(f, &prev[p..], p as u64).is_ok() && next.len() > prev.len() {
            let _ = f.set_len(prev.len() as u64);
        }
        return Err(e);
    }
    Ok(())
}

/// 지침 파일에 agora 블록을 넣는다. 블록이 이미 있으면 그 부분만 바꾸고,
/// 나머지 내용·BOM·줄바꿈 방식(CRLF/LF)은 그대로 둔다.
/// 결과는 "생성"·"변경 없음"·"추가"·"갱신" 중 하나다.
pub fn upsert_block(path: &Path, block: &str) -> io::Result<&'static str> {
    upsert_block_opt(path, block, false)
}

/// upsert_block 이며, ignore_exe 가 true 면 기존 블록과 실행 파일 경로 줄만 다를 때 "변경 없음"으로 둔다.
pub fn upsert_block_opt(path: &Path, block: &str, ignore_exe: bool) -> io::Result<&'static str> {
    let unchanged =
        |cur: &[u8], next: &[u8]| next == cur || (ignore_exe && block_equivalent(cur, block));

    // 먼저 읽기만 해서 바꿀 것이 없으면 쓰기용으로 열지 않는다(읽기 전용 파일·쓰기 공유를 막는 프로그램이 있어도 "변경 없음").
    let data = match std::fs::read(path) {
        Ok(d) => d,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            std::fs::write(path, format!("{block}\n"))?;
            return Ok("생성");
        }
        Err(e) => return Err(file_lock_hint(e)),
    };
    if unchanged(&data, &with_block(&data, block).0) {
        return Ok("변경 없음");
    }

    let mut f = retry_file_lock(|| OpenOptions::new().read(true).write(true).open(path))
        .map_err(file_lock_hint)?;
    // 처음 읽은 뒤 다른 프로그램이 고쳤을 수 있으므로 쓰기용 핸들로 다시 읽어 계산한다.
    let mut data = Vec::new();
    f.read_to_end(&mut data).map_err(file_lock_hint)?;
    let (next, state) = with_block(&data, block);
    if unchanged(&data, &next) {
        return Ok("변경 없음");
    }
    rewrite_in_place(&mut f, &data, &next).map_err(file_lock_hint)?;
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::time::{Duration, SystemTime};

    fn vectors() -> Value {
        serde_json::from_str(include_str!("../../../testdata/conformance/vectors.json"))
            .expect("vectors.json 을 읽지 못했습니다")
    }

    fn crlf(s: &str) -> String {
        s.replace('\n', "\r\n")
    }

    /// 짧은 시험용 블록(마커 포함).
    fn short_block() -> String {
        format!("{MARKER_START}\n내용\n{MARKER_END}")
    }

    /// 길이가 다른 시험용 블록(마커 포함).
    fn long_block() -> String {
        format!("{MARKER_START}\n더 긴 새 내용\n추가 줄\n{MARKER_END}")
    }

    #[test]
    fn find_basics() {
        assert_eq!(find(b"abcabc", b"ca"), Some(2));
        assert_eq!(find(b"abc", b"x"), None);
        assert_eq!(find(b"abc", b""), Some(0));
        assert_eq!(find(b"", b"a"), None);
        assert_eq!(find(b"ab", b"abc"), None);
        assert_eq!(find(b"\xB0\xA1ab", b"ab"), Some(2));
    }

    #[test]
    fn replace_all_basics() {
        assert_eq!(replace_all(b"a\nb\n", b"\n", b"\r\n"), b"a\r\nb\r\n");
        assert_eq!(replace_all(b"a\r\nb", b"\r\n", b"\n"), b"a\nb");
        assert_eq!(replace_all(b"abc", b"x", b"y"), b"abc");
        assert_eq!(replace_all(b"", b"x", b"y"), b"");
    }

    #[test]
    fn block_equivalent_vectors() {
        let v = vectors();
        let cases = v["blockEquivalent"].as_array().unwrap();
        assert_eq!(cases.len(), 15);
        for c in cases {
            let name = c["name"].as_str().unwrap();
            let file = c["file"].as_str().unwrap().as_bytes();
            let block = c["block"].as_str().unwrap();
            let want = c["equivalent"].as_bool().unwrap();
            assert_eq!(block_equivalent(file, block), want, "{name}");
        }
    }

    #[test]
    fn has_block_cases() {
        let b = agent_block_for(None);
        assert!(has_block(b.as_bytes()));
        assert!(has_block(format!("앞\n{b}\n뒤").as_bytes()));
        assert!(!has_block(b""));
        assert!(!has_block(MARKER_START.as_bytes()));
        assert!(!has_block(
            format!("{MARKER_END}\n{MARKER_START}").as_bytes()
        ));
        assert!(!has_block(b"# plain\n"));
    }

    #[test]
    fn agent_block_for_exe_option() {
        let none = agent_block_for(None);
        assert_eq!(none, agent_block_for(Some("")));
        assert!(!none.contains(EXE_HINT_PREFIX));
        let some = agent_block_for(Some("C:\\a\\agora.exe"));
        assert!(some.contains(&format!("{EXE_HINT_PREFIX}C:\\a\\agora.exe` 로 실행한다.")));
        assert!(block_equivalent(some.as_bytes(), &none));
    }

    #[test]
    fn with_block_append_variants() {
        let blk = short_block();
        // 빈 파일
        let (out, state) = with_block(b"", &blk);
        assert_eq!((out, state), (format!("{blk}\n").into_bytes(), "추가"));
        // 끝 줄바꿈이 없는 LF 파일
        let (out, state) = with_block("# 제목".as_bytes(), &blk);
        assert_eq!(out, format!("# 제목\n\n{blk}\n").into_bytes());
        assert_eq!(state, "추가");
        // 끝 줄바꿈이 있는 LF 파일
        let (out, _) = with_block("# 제목\n".as_bytes(), &blk);
        assert_eq!(out, format!("# 제목\n\n{blk}\n").into_bytes());
        // CRLF 파일은 블록도 CRLF 로 맞춘다.
        let (out, _) = with_block("# 제목\r\n".as_bytes(), &blk);
        assert_eq!(out, crlf(&format!("# 제목\n\n{blk}\n")).into_bytes());
        let (out, _) = with_block("# 제목\r\n끝".as_bytes(), &blk);
        assert_eq!(out, crlf(&format!("# 제목\n끝\n\n{blk}\n")).into_bytes());
    }

    #[test]
    fn with_block_replaces_only_block() {
        let old = short_block();
        let new = long_block();
        let s = format!("앞\n{old}\n뒤\n");
        let (out, state) = with_block(s.as_bytes(), &new);
        assert_eq!(state, "갱신");
        assert_eq!(out, format!("앞\n{new}\n뒤\n").into_bytes());
        // CRLF 파일의 블록 교체
        let s = crlf(&format!("앞\n{old}\n뒤\n"));
        let (out, state) = with_block(s.as_bytes(), &new);
        assert_eq!(state, "갱신");
        assert_eq!(out, crlf(&format!("앞\n{new}\n뒤\n")).into_bytes());
    }

    #[test]
    fn with_block_keeps_non_utf8_bytes() {
        let blk = short_block();
        let mut s = b"\xB0\xA1\n".to_vec();
        s.extend_from_slice(blk.as_bytes());
        s.extend_from_slice(b"\n\xB0\xA1");
        let (out, state) = with_block(&s, &long_block());
        assert_eq!(state, "갱신");
        let mut want = b"\xB0\xA1\n".to_vec();
        want.extend_from_slice(long_block().as_bytes());
        want.extend_from_slice(b"\n\xB0\xA1");
        assert_eq!(out, want);
    }

    #[test]
    fn strip_exe_hint_removes_path_line_and_crlf() {
        let with = agent_block_for(Some("/x/agora"));
        let without = agent_block_for(None);
        assert_eq!(strip_exe_hint(with.as_bytes()), without.as_bytes());
        assert_eq!(strip_exe_hint(crlf(&with).as_bytes()), without.as_bytes());
        assert_eq!(strip_exe_hint(b""), b"");
        assert_eq!(strip_exe_hint(b"a\r\nb"), b"a\nb");
    }

    #[test]
    fn upsert_creates_new_file() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("CLAUDE.md");
        let blk = agent_block_for(None);
        assert_eq!(upsert_block(&p, &blk).unwrap(), "생성");
        assert_eq!(std::fs::read(&p).unwrap(), format!("{blk}\n").into_bytes());
        // 다시 실행하면 변경 없음
        assert_eq!(upsert_block(&p, &blk).unwrap(), "변경 없음");
    }

    #[test]
    fn upsert_appends_to_file_without_block() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("AGENTS.md");
        let blk = agent_block_for(None);
        // 끝 줄바꿈이 없는 파일
        std::fs::write(&p, "# 규칙").unwrap();
        assert_eq!(upsert_block(&p, &blk).unwrap(), "추가");
        assert_eq!(
            std::fs::read(&p).unwrap(),
            format!("# 규칙\n\n{blk}\n").into_bytes()
        );
        // 끝 줄바꿈이 있는 파일
        std::fs::write(&p, "# 규칙\n").unwrap();
        assert_eq!(upsert_block(&p, &blk).unwrap(), "추가");
        assert_eq!(
            std::fs::read(&p).unwrap(),
            format!("# 규칙\n\n{blk}\n").into_bytes()
        );
    }

    #[test]
    fn upsert_updates_crlf_file_and_keeps_surroundings_and_bom() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("CLAUDE.md");
        let old = agent_block_for(Some("C:\\old\\agora.exe"));
        let new = agent_block_for(Some("C:\\new\\agora.exe"));
        let orig = format!("\u{FEFF}# 프로젝트\n\n기존 규칙\n\n{old}\n\n뒤 내용\n");
        std::fs::write(&p, crlf(&orig)).unwrap();
        assert_eq!(upsert_block(&p, &new).unwrap(), "갱신");
        let want = crlf(&format!(
            "\u{FEFF}# 프로젝트\n\n기존 규칙\n\n{new}\n\n뒤 내용\n"
        ));
        assert_eq!(std::fs::read(&p).unwrap(), want.into_bytes());
        // 이미 최신이면 변경 없음
        assert_eq!(upsert_block(&p, &new).unwrap(), "변경 없음");
    }

    #[test]
    fn upsert_up_to_date_does_not_touch_file() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("CLAUDE.md");
        let blk = agent_block_for(None);
        std::fs::write(&p, format!("앞\n\n{blk}\n")).unwrap();
        // 수정 시각을 과거로 돌려 두고, 쓰기가 일어나면 값이 바뀌는지 본다.
        let past = SystemTime::now() - Duration::from_secs(3600);
        let f = OpenOptions::new().write(true).open(&p).unwrap();
        f.set_modified(past).unwrap();
        drop(f);
        let before = std::fs::metadata(&p).unwrap().modified().unwrap();
        assert_eq!(upsert_block(&p, &blk).unwrap(), "변경 없음");
        assert_eq!(upsert_block_opt(&p, &blk, true).unwrap(), "변경 없음");
        let after = std::fs::metadata(&p).unwrap().modified().unwrap();
        assert_eq!(before, after);
    }

    #[test]
    fn upsert_ignore_exe_only_path_line_differs() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("CLAUDE.md");
        let a = agent_block_for(Some("C:\\a\\agora.exe"));
        let b = agent_block_for(Some("C:\\b\\agora.exe"));
        std::fs::write(&p, format!("{a}\n")).unwrap();
        assert_eq!(upsert_block_opt(&p, &b, true).unwrap(), "변경 없음");
        assert_eq!(std::fs::read(&p).unwrap(), format!("{a}\n").into_bytes());
        // ignore_exe 가 false 면 경로 줄이 바뀐다.
        assert_eq!(upsert_block_opt(&p, &b, false).unwrap(), "갱신");
        assert_eq!(std::fs::read(&p).unwrap(), format!("{b}\n").into_bytes());
        // 경로 줄 말고 다른 줄이 다르면 ignore_exe 여도 갱신한다.
        std::fs::write(&p, format!("{MARKER_START}\n옛 내용\n{MARKER_END}\n")).unwrap();
        assert_eq!(upsert_block_opt(&p, &b, true).unwrap(), "갱신");
        assert_eq!(std::fs::read(&p).unwrap(), format!("{b}\n").into_bytes());
    }

    #[test]
    fn upsert_shrinking_update_truncates_file() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("CLAUDE.md");
        let orig = crlf(&format!("앞\n{}\n뒤\n", long_block()));
        std::fs::write(&p, &orig).unwrap();
        assert_eq!(upsert_block(&p, &short_block()).unwrap(), "갱신");
        let want = crlf(&format!("앞\n{}\n뒤\n", short_block()));
        let got = std::fs::read(&p).unwrap();
        assert_eq!(got, want.into_bytes());
        assert!(got.len() < orig.len());
        // 다시 늘리면 원래 내용이 된다.
        assert_eq!(upsert_block(&p, &long_block()).unwrap(), "갱신");
        assert_eq!(std::fs::read(&p).unwrap(), orig.into_bytes());
    }

    #[test]
    fn upsert_keeps_non_utf8_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("CLAUDE.md");
        let blk = agent_block_for(None);
        // 블록이 없는 파일에 추가
        std::fs::write(&p, b"\xB0\xA1\n").unwrap();
        assert_eq!(upsert_block(&p, &blk).unwrap(), "추가");
        let mut want = b"\xB0\xA1\n\n".to_vec();
        want.extend_from_slice(blk.as_bytes());
        want.push(b'\n');
        assert_eq!(std::fs::read(&p).unwrap(), want);
        // 블록 앞뒤에 UTF-8 이 아닌 바이트가 있는 파일의 블록 교체
        let mut orig = b"\xB0\xA1\n".to_vec();
        orig.extend_from_slice(short_block().as_bytes());
        orig.extend_from_slice(b"\n\xB0\xA1\n");
        std::fs::write(&p, &orig).unwrap();
        assert_eq!(upsert_block(&p, &long_block()).unwrap(), "갱신");
        let mut want = b"\xB0\xA1\n".to_vec();
        want.extend_from_slice(long_block().as_bytes());
        want.extend_from_slice(b"\n\xB0\xA1\n");
        assert_eq!(std::fs::read(&p).unwrap(), want);
    }

    #[test]
    fn upsert_missing_parent_dir_fails_without_creating() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("no-such-dir").join("CLAUDE.md");
        assert!(upsert_block(&p, &agent_block_for(None)).is_err());
        assert!(!p.exists());
    }

    #[test]
    fn rewrite_in_place_grows_shrinks_and_keeps_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("f.txt");
        std::fs::write(&p, b"0123456789").unwrap();
        let mut f = OpenOptions::new().read(true).write(true).open(&p).unwrap();
        rewrite_in_place(&mut f, b"0123456789", b"0123xy").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"0123xy");
        rewrite_in_place(&mut f, b"0123xy", b"0123xyzzz-longer").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"0123xyzzz-longer");
        rewrite_in_place(&mut f, b"0123xyzzz-longer", b"").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"");
    }
}
