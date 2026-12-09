//! Go 구현과 Rust 구현이 같은 결과를 내는지 공용 시험 벡터(testdata/conformance/vectors.json)로 검사한다.
//! 벡터는 Go 테스트 `TestConformanceVectors` 가 만들며, 이 파일은 읽기만 한다.

use agora_desktop_lib::core::agentfile::{agent_block_for, block_equivalent};
use agora_desktop_lib::core::assets::{render_agent_block, render_upgrade_notice, version};
use agora_desktop_lib::core::paths::entry_id;
use agora_desktop_lib::core::sign::{
    public_key_string, sign_message, signing_payload, verify_message,
};
use agora_desktop_lib::core::store::Message;
use ed25519_dalek::SigningKey;
use serde_json::Value;

const VECTORS_PATH: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../testdata/conformance/vectors.json"
);

/// 벡터 파일을 읽어 JSON 으로 파싱한다. 벡터를 소스에 복사하지 않고 실행할 때마다 읽는다.
fn load_vectors() -> Value {
    let text = std::fs::read_to_string(VECTORS_PATH)
        .unwrap_or_else(|e| panic!("{VECTORS_PATH} 를 읽지 못했습니다: {e}"));
    serde_json::from_str(&text)
        .unwrap_or_else(|e| panic!("{VECTORS_PATH} 가 JSON 이 아닙니다: {e}"))
}

/// 최상위 키의 배열을 돌려준다. 사례가 하나도 없으면 검사가 비어 통과하므로 실패로 본다.
fn cases(v: &Value, key: &str) -> Vec<Value> {
    let arr = v[key]
        .as_array()
        .unwrap_or_else(|| panic!("벡터의 {key} 가 배열이 아닙니다"));
    assert!(!arr.is_empty(), "벡터의 {key} 사례가 0 개입니다");
    arr.clone()
}

/// 사례의 문자열 필드를 읽는다. 없거나 문자열이 아니면 실패한다.
fn str_field<'a>(c: &'a Value, field: &str) -> &'a str {
    c[field]
        .as_str()
        .unwrap_or_else(|| panic!("사례의 {field} 가 문자열이 아닙니다: {c}"))
}

/// 사례의 message 필드를 Message 로 역직렬화한다.
fn message_field(c: &Value, label: &str) -> Message {
    serde_json::from_value(c["message"].clone())
        .unwrap_or_else(|e| panic!("[{label}] message 를 Message 로 읽지 못했습니다: {e}"))
}

#[test]
fn version_matches_cargo_and_version_file() {
    let v = load_vectors();
    let vec_version = str_field(&v, "version");
    assert_eq!(
        vec_version,
        version(),
        "벡터 version 과 VERSION 파일이 다릅니다"
    );
    assert_eq!(
        version(),
        env!("CARGO_PKG_VERSION"),
        "VERSION 파일과 Cargo.toml 버전이 다릅니다"
    );
}

#[test]
fn signing_vectors() {
    let v = load_vectors();
    for c in cases(&v, "signing") {
        let name = str_field(&c, "name");
        let seed: [u8; 32] = hex::decode(str_field(&c, "seedHex"))
            .unwrap_or_else(|e| panic!("[{name}] seedHex 가 hex 가 아닙니다: {e}"))
            .try_into()
            .unwrap_or_else(|_| panic!("[{name}] seedHex 가 32바이트가 아닙니다"));
        let key = SigningKey::from_bytes(&seed);
        let public_key = str_field(&c, "publicKey");
        assert_eq!(public_key_string(&key), public_key, "[{name}] 공개키");

        let mut m = message_field(&c, name);
        assert_eq!(
            hex::encode(signing_payload(&m)),
            str_field(&c, "payloadHex"),
            "[{name}] 서명 대상 바이트"
        );

        // Ed25519 서명은 결정적이므로 Go 가 만든 서명과 같아야 한다.
        sign_message(&mut m, &key);
        assert_eq!(m.sig, str_field(&c, "sig"), "[{name}] 서명");
        assert!(verify_message(&m, public_key), "[{name}] 서명 검증");
    }
}

#[test]
fn verify_vectors() {
    let v = load_vectors();
    for c in cases(&v, "verify") {
        let name = str_field(&c, "name");
        let m = message_field(&c, name);
        let expected = c["valid"]
            .as_bool()
            .unwrap_or_else(|| panic!("[{name}] valid 가 bool 이 아닙니다"));
        assert_eq!(
            verify_message(&m, str_field(&c, "publicKey")),
            expected,
            "[{name}] 검증 결과"
        );
    }
}

#[test]
fn entry_id_vectors() {
    let v = load_vectors();
    let current_os = if cfg!(windows) { "windows" } else { "unix" };
    for c in cases(&v, "entryId") {
        // 각 구현은 자기 OS 의 경로 항목만 검사한다. 해당 항목이 없으면 통과한다.
        if str_field(&c, "os") != current_os {
            continue;
        }
        let name = str_field(&c, "name");
        let path = str_field(&c, "path");
        assert_eq!(
            entry_id(path),
            str_field(&c, "id"),
            "[{name}] path={path:?} 의 entryId"
        );
    }
}

#[test]
fn agent_block_vectors() {
    let v = load_vectors();
    for c in cases(&v, "agentBlock") {
        let exe = str_field(&c, "exe");
        let block = str_field(&c, "block");
        let hint = if exe.is_empty() { None } else { Some(exe) };
        assert_eq!(agent_block_for(hint), block, "agent_block_for exe={exe:?}");
        assert_eq!(
            render_agent_block(exe),
            block,
            "render_agent_block exe={exe:?}"
        );
    }
}

#[test]
fn block_equivalent_vectors() {
    let v = load_vectors();
    for c in cases(&v, "blockEquivalent") {
        let name = str_field(&c, "name");
        let expected = c["equivalent"]
            .as_bool()
            .unwrap_or_else(|| panic!("[{name}] equivalent 가 bool 이 아닙니다"));
        assert_eq!(
            block_equivalent(str_field(&c, "file").as_bytes(), str_field(&c, "block")),
            expected,
            "[{name}] block_equivalent"
        );
    }
}

#[test]
fn message_json_vectors() {
    let v = load_vectors();
    for c in cases(&v, "messageJson") {
        let name = str_field(&c, "name");
        let json = str_field(&c, "json");
        let m: Message = serde_json::from_str(json)
            .unwrap_or_else(|e| panic!("[{name}] 글 JSON 을 읽지 못했습니다: {e}"));
        let original: Value = serde_json::from_str(json)
            .unwrap_or_else(|e| panic!("[{name}] 글 JSON 이 JSON 이 아닙니다: {e}"));

        // 다시 직렬화한 JSON 값이 원본과 같아야 한다. omitempty 필드가 빠지지 않거나 더 생기면 여기서 걸린다.
        let reserialized = serde_json::to_value(&m).expect("Message 직렬화");
        assert_eq!(reserialized, original, "[{name}] 재직렬화한 JSON 값");

        // 들여쓰기 형식으로 저장한 뒤 다시 읽어도 같은 글이어야 한다.
        let pretty = serde_json::to_string_pretty(&m).expect("Message 들여쓰기 직렬화");
        let again: Message = serde_json::from_str(&pretty)
            .unwrap_or_else(|e| panic!("[{name}] 들여쓰기 JSON 을 읽지 못했습니다: {e}"));
        assert_eq!(again, m, "[{name}] 들여쓰기 직렬화 뒤 다시 읽은 글");

        // 서명된 글(publicKey 가 있는 사례)은 서명이 검증되어야 한다.
        if let Some(public_key) = c.get("publicKey").and_then(Value::as_str) {
            assert!(
                verify_message(&m, public_key),
                "[{name}] 저장 형식 글의 서명 검증"
            );
        }
    }
}

#[test]
fn upgrade_notice_vectors() {
    let v = load_vectors();
    for c in cases(&v, "upgradeNotice") {
        let steps: Vec<String> = c["steps"]
            .as_array()
            .unwrap_or_else(|| panic!("사례의 steps 가 배열이 아닙니다: {c}"))
            .iter()
            .map(|s| {
                s.as_str()
                    .unwrap_or_else(|| panic!("steps 항목이 문자열이 아닙니다: {s}"))
                    .to_string()
            })
            .collect();
        let (title, body) = render_upgrade_notice(&steps);
        assert_eq!(title, str_field(&c, "title"), "steps={steps:?} 의 제목");
        assert_eq!(body, str_field(&c, "body"), "steps={steps:?} 의 본문");
    }
}
