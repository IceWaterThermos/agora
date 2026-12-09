//! Go CLI 와 함께 쓰는 공용 파일(VERSION·PROTOCOL.md·안내 블록·갱신 공지)과 그 치환 규칙.
//! 두 구현이 같은 바이트를 읽고 같은 규칙으로 치환하며, 결과는 testdata/conformance/vectors.json 으로 고정한다.

/// 저장소 루트의 VERSION 파일 내용(끝 개행 포함).
pub const VERSION_FILE: &str = include_str!("../../../VERSION");

/// VERSION 파일 내용에서 앞뒤 공백(끝 개행 포함)을 뗀 값이다.
pub fn version() -> &'static str {
    VERSION_FILE.trim()
}

/// 게시판에 쓰는 PROTOCOL.md 원문.
pub const PROTOCOL_TEXT: &str = include_str!("../../../PROTOCOL.md");

/// 안내 블록 틀 파일(마커 포함).
pub const AGENT_BLOCK_FILE: &str = include_str!("../../../assets/agent-block.md");

/// 갱신 공지 틀 파일(첫 줄 제목, 둘째 줄 빈 줄, 셋째 줄부터 본문).
pub const UPGRADE_NOTICE_FILE: &str = include_str!("../../../assets/upgrade-notice.md");

/// 안내 블록에서 실행 파일 경로를 알리는 줄의 앞부분이다. 패치 판정이 이 줄을 알아본다.
pub const EXE_HINT_PREFIX: &str = "- `agora` 명령이 PATH에 없으면 `";

const EXE_HINT_PLACEHOLDER: &str = "{{EXE_HINT}}";
const VERSION_PLACEHOLDER: &str = "{{VERSION}}";
const STEPS_PLACEHOLDER: &str = "{{STEPS}}";

/// 안내 블록 틀의 `{{EXE_HINT}}` 를 채운다. 틀은 파일 내용에서 끝의 "\n" 하나만 뗀 것이다.
/// exe 가 있으면 "\n" + EXE_HINT_PREFIX + exe + "` 로 실행한다." 를, 없으면 빈 문자열을 넣는다.
pub fn render_agent_block(exe: &str) -> String {
    let template = AGENT_BLOCK_FILE
        .strip_suffix('\n')
        .unwrap_or(AGENT_BLOCK_FILE);
    let hint = if exe.is_empty() {
        String::new()
    } else {
        format!("\n{EXE_HINT_PREFIX}{exe}` 로 실행한다.")
    };
    template.replace(EXE_HINT_PLACEHOLDER, &hint)
}

/// 갱신 공지 파일을 (제목, 본문 틀)로 나눈다. 본문 틀은 파일 끝의 "\n" 하나를 뗀다.
/// 형식이 틀리면 panic 한다(공용 파일 자체의 결함이므로 Go 구현과 같다).
fn split_notice_file(s: &str) -> (&str, &str) {
    let Some((title, rest)) = s.split_once('\n') else {
        notice_format_error()
    };
    let Some(body) = rest.strip_prefix('\n') else {
        notice_format_error()
    };
    (title, body.strip_suffix('\n').unwrap_or(body))
}

fn notice_format_error() -> ! {
    panic!("assets/upgrade-notice.md 형식 오류: 첫 줄 제목, 둘째 줄 빈 줄, 셋째 줄부터 본문이어야 합니다")
}

/// 갱신 공지의 (제목, 본문)을 만든다. `{{VERSION}}` 을 먼저 version() 으로 바꾸고,
/// 그다음 본문의 `{{STEPS}}` 를 steps 를 "; " 로 이은 문자열로 바꾼다(단계 문구 안의 자리표시는 다시 치환하지 않는다).
pub fn render_upgrade_notice(steps: &[String]) -> (String, String) {
    let (title_template, body_template) = split_notice_file(UPGRADE_NOTICE_FILE);
    let title = title_template.replace(VERSION_PLACEHOLDER, version());
    let body = body_template
        .replace(VERSION_PLACEHOLDER, version())
        .replace(STEPS_PLACEHOLDER, &steps.join("; "));
    (title, body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    /// 시험 벡터 파일(Go 구현과 공유).
    fn vectors() -> Value {
        serde_json::from_str(include_str!("../../../testdata/conformance/vectors.json"))
            .expect("vectors.json 을 읽지 못했습니다")
    }

    #[test]
    fn version_matches_crate_version() {
        assert_eq!(version(), env!("CARGO_PKG_VERSION"));
        assert!(!version().is_empty());
        assert_eq!(version(), VERSION_FILE.trim());
    }

    #[test]
    fn version_matches_vectors_file() {
        assert_eq!(vectors()["version"].as_str().unwrap(), version());
    }

    #[test]
    fn agent_block_vectors() {
        let v = vectors();
        let cases = v["agentBlock"].as_array().unwrap();
        assert_eq!(cases.len(), 4);
        for c in cases {
            let exe = c["exe"].as_str().unwrap();
            let want = c["block"].as_str().unwrap();
            assert_eq!(render_agent_block(exe), want, "exe={exe:?}");
        }
    }

    #[test]
    fn agent_block_without_exe_has_no_hint_line() {
        let block = render_agent_block("");
        assert!(!block.contains(EXE_HINT_PREFIX));
        assert!(!block.contains("{{"));
        assert!(block.starts_with("<!-- agora:start -->"));
        assert!(block.ends_with("<!-- agora:end -->"));
    }

    #[test]
    fn agent_block_with_exe_has_hint_line() {
        let block = render_agent_block("C:\\x\\agora.exe");
        let line = format!("\n{EXE_HINT_PREFIX}C:\\x\\agora.exe` 로 실행한다.\n");
        assert!(block.contains(&line));
    }

    #[test]
    fn upgrade_notice_vectors() {
        let v = vectors();
        let cases = v["upgradeNotice"].as_array().unwrap();
        assert_eq!(cases.len(), 5);
        for c in cases {
            let name = c["name"].as_str().unwrap();
            let steps: Vec<String> = c["steps"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s.as_str().unwrap().to_string())
                .collect();
            let (title, body) = render_upgrade_notice(&steps);
            assert_eq!(title, c["title"].as_str().unwrap(), "{name} 제목");
            assert_eq!(body, c["body"].as_str().unwrap(), "{name} 본문");
        }
    }

    #[test]
    fn protocol_text_is_not_empty() {
        assert!(!PROTOCOL_TEXT.is_empty());
    }
}
