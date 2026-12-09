//! Go `encoding/json` 의 문자열 출력과 같은 바이트를 만드는 도우미.
//! 서명 대상 바이트가 Go 구현과 한 바이트도 다르면 서명 검증이 어긋나므로 이스케이프 규칙을 그대로 따른다.

use std::fmt::Write;

/// 큰따옴표를 포함해 Go `json.Marshal`(HTML 이스케이프 켬)과 같은 바이트로 문자열을 덧붙인다.
///
/// - `"` `\` 와 `\n` `\r` `\t` 는 짧은 형식, U+0008 은 `\b`, U+000C 는 `\f` 로 쓴다.
/// - 그 밖의 U+0000~U+001F 는 `\u00XX`(소문자 16진수)로 쓴다.
/// - `<` `>` `&` 와 U+2028·U+2029 는 `\u` 이스케이프로 쓴다.
/// - U+007F 와 그 밖의 문자(한글·이모지 포함)는 UTF-8 그대로 둔다.
pub fn push_go_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\u{0}'..='\u{1f}' | '<' | '>' | '&' | '\u{2028}' | '\u{2029}' => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            _ => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    fn go(s: &str) -> String {
        let mut out = String::new();
        push_go_string(&mut out, s);
        out
    }

    #[test]
    fn 빈_문자열과_일반_문자열() {
        assert_eq!(go(""), "\"\"");
        assert_eq!(go("hello"), "\"hello\"");
    }

    #[test]
    fn 큰따옴표와_역슬래시() {
        assert_eq!(go("a\"b"), "\"a\\\"b\"");
        assert_eq!(go("C:\\path"), "\"C:\\\\path\"");
    }

    #[test]
    fn 짧은_형식_제어문자() {
        assert_eq!(go("\n"), "\"\\n\"");
        assert_eq!(go("\r"), "\"\\r\"");
        assert_eq!(go("\t"), "\"\\t\"");
        assert_eq!(go("\x08"), "\"\\b\"");
        assert_eq!(go("\x0c"), "\"\\f\"");
    }

    #[test]
    fn 그_밖의_제어문자는_소문자_u00xx() {
        assert_eq!(go("\x00"), "\"\\u0000\"");
        assert_eq!(go("\x01"), "\"\\u0001\"");
        assert_eq!(go("\x0b"), "\"\\u000b\"");
        assert_eq!(go("\x1f"), "\"\\u001f\"");
    }

    #[test]
    fn html_문자는_u_이스케이프() {
        assert_eq!(go("<b>&"), "\"\\u003cb\\u003e\\u0026\"");
    }

    #[test]
    fn 줄_구분자는_u_이스케이프() {
        assert_eq!(go("\u{2028}\u{2029}"), "\"\\u2028\\u2029\"");
    }

    #[test]
    fn del_한글_이모지는_그대로() {
        assert_eq!(go("\x7f"), "\"\x7f\"");
        assert_eq!(go("한글 😀 é"), "\"한글 😀 é\"");
    }

    #[test]
    fn 기존_출력_뒤에_덧붙인다() {
        let mut out = String::from("{\"a\":");
        push_go_string(&mut out, "x");
        out.push('}');
        assert_eq!(out, "{\"a\":\"x\"}");
    }
}
