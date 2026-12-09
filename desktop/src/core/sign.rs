//! 사용자 글(앱에서 보낸 지시·해결 처리)의 Ed25519 서명. 서명 키는 이 PC 의 설정 디렉터리에 있고,
//! 게시판에는 공개키만 board.json 으로 남는다. AI 세션이 사용자 지시를 흉내 낸 글을 써도 서명이 맞지 않아
//! 표시가 달라진다. (같은 PC 에서 개인키 파일을 고의로 읽는 프로세스까지는 막지 못한다.)

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::thread::sleep;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};

use crate::core::config::ensure_config_dir;
use crate::core::gojson::push_go_string;
use crate::core::store::Message;

/// 설정 디렉터리 안의 개인키 파일 이름.
pub const USER_KEY_FILE_NAME: &str = "user_ed25519.key";

/// 키 파일을 다른 프로세스가 막 만드는 중이라 내용이 덜 쓰였을 수 있어 재시도하는 횟수와 간격.
const KEY_READ_ATTEMPTS: u32 = 5;
const KEY_READ_INTERVAL: Duration = Duration::from_millis(20);

fn push_string_array(out: &mut String, items: &[String]) {
    out.push('[');
    for (i, s) in items.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        push_go_string(out, s);
    }
    out.push(']');
}

/// 서명 대상 바이트다. 필드 순서가 고정된 JSON 이고 모든 필드를 항상 출력한다(공백 없음).
/// to·files 는 비어 있으면 `[]` 로 쓴다. 저장 뒤 다시 읽어도(빈 값은 생략됨) 같은 바이트가 나오게 하기 위해서다.
pub fn signing_payload(m: &Message) -> Vec<u8> {
    let mut s = String::with_capacity(256 + m.body.len());
    s.push_str("{\"id\":");
    s.push_str(&m.id.to_string());
    s.push_str(",\"thread\":");
    s.push_str(&m.thread.to_string());
    s.push_str(",\"reply_to\":");
    s.push_str(&m.reply_to.to_string());
    s.push_str(",\"room\":");
    push_go_string(&mut s, &m.room);
    s.push_str(",\"from\":");
    push_go_string(&mut s, &m.from);
    s.push_str(",\"to\":");
    push_string_array(&mut s, &m.to);
    s.push_str(",\"kind\":");
    push_go_string(&mut s, &m.kind);
    s.push_str(",\"title\":");
    push_go_string(&mut s, &m.title);
    s.push_str(",\"files\":");
    push_string_array(&mut s, &m.files);
    s.push_str(",\"body\":");
    push_go_string(&mut s, &m.body);
    s.push_str(",\"time\":");
    push_go_string(&mut s, &m.time);
    s.push('}');
    s.into_bytes()
}

/// key 로 글에 서명해 `m.sig` 를 정한다(base64 표준 인코딩, 패딩 포함).
pub fn sign_message(m: &mut Message, key: &SigningKey) {
    let sig = key.sign(&signing_payload(m));
    m.sig = STANDARD.encode(sig.to_bytes());
}

/// 글의 서명이 게시판의 사용자 공개키(base64)로 확인되는지 알려 준다.
/// 공개키가 비었거나 잘못됐거나 서명이 없으면 거짓이다.
pub fn verify_message(m: &Message, user_key: &str) -> bool {
    if user_key.is_empty() || m.sig.is_empty() {
        return false;
    }
    let Ok(pub_bytes) = STANDARD.decode(user_key) else {
        return false;
    };
    let Ok(pub_arr) = <[u8; 32]>::try_from(pub_bytes.as_slice()) else {
        return false;
    };
    let Ok(verifying_key) = VerifyingKey::from_bytes(&pub_arr) else {
        return false;
    };
    let Ok(sig_bytes) = STANDARD.decode(&m.sig) else {
        return false;
    };
    let Ok(sig_arr) = <[u8; 64]>::try_from(sig_bytes.as_slice()) else {
        return false;
    };
    let sig = Signature::from_bytes(&sig_arr);
    verifying_key.verify(&signing_payload(m), &sig).is_ok()
}

/// 이 PC 의 사용자 서명 개인키를 읽는다. 파일은 seed 32바이트의 hex(64자)+개행이다.
/// `create` 이면 없을 때 새로 만든다(동시에 만들어 이미 있으면 그 키를 읽는다).
/// `create` 가 아니고 없으면 NotFound 종류의 오류를 돌려준다.
pub fn load_user_key(config_dir: &Path, create: bool) -> io::Result<SigningKey> {
    let path = config_dir.join(USER_KEY_FILE_NAME);
    match read_user_key(&path) {
        Ok(key) => return Ok(key),
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        Err(e) => {
            if !create {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("사용자 서명 키가 아직 없습니다({}): {e}", path.display()),
                ));
            }
        }
    }
    ensure_config_dir(config_dir)?;
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).map_err(|e| io::Error::other(e.to_string()))?;
    let mut f = match create_key_file(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return read_user_key(&path),
        Err(e) => return Err(e),
    };
    let line = format!("{}\n", hex::encode(seed));
    let written = f.write_all(line.as_bytes()).and_then(|()| f.flush());
    drop(f);
    if let Err(e) = written {
        let _ = fs::remove_file(&path);
        return Err(e);
    }
    Ok(SigningKey::from_bytes(&seed))
}

/// 개인키 파일을 새로 만든다. 이미 있으면 AlreadyExists 이고, Unix 에서는 소유자만 읽고 쓰게(0600) 만든다.
fn create_key_file(path: &Path) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
}

/// 키 파일을 읽는다. 내용이 덜 쓰였거나 손상되었으면 잠시 재시도한 뒤 오류를 돌려준다.
fn read_user_key(path: &Path) -> io::Result<SigningKey> {
    let mut last: Option<io::Error> = None;
    for i in 0..KEY_READ_ATTEMPTS {
        let data = fs::read(path)?;
        let text = String::from_utf8_lossy(&data);
        if let Ok(seed) = hex::decode(text.trim()) {
            if let Ok(seed) = <[u8; 32]>::try_from(seed.as_slice()) {
                return Ok(SigningKey::from_bytes(&seed));
            }
        }
        last = Some(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("서명 키 파일이 손상되었습니다: {}", path.display()),
        ));
        if i + 1 < KEY_READ_ATTEMPTS {
            sleep(KEY_READ_INTERVAL);
        }
    }
    Err(last.unwrap_or_else(|| io::Error::other("서명 키 파일을 읽지 못했습니다")))
}

/// 공개키를 board.json 에 쓰는 base64 문자열로 바꾼다.
pub fn public_key_string(key: &SigningKey) -> String {
    STANDARD.encode(key.verifying_key().to_bytes())
}

/// 이 PC 사용자 서명 키의 공개키 문자열을 돌려준다.
pub fn user_public_key(config_dir: &Path, create: bool) -> io::Result<String> {
    let key = load_user_key(config_dir, create)?;
    Ok(public_key_string(&key))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 적합성 벡터(testdata/conformance/vectors.json)의 시드 00 01 .. 1f.
    fn vector_key() -> SigningKey {
        let seed: [u8; 32] = std::array::from_fn(|i| i as u8);
        SigningKey::from_bytes(&seed)
    }

    const VECTOR_PUBLIC_KEY: &str = "A6EHv/POEL4dcN0Y50vAmWfk1jCbpQ1fHdyGZBJVMbg=";

    fn vector_message() -> Message {
        Message {
            id: 7,
            thread: 7,
            room: "main".into(),
            from: "user".into(),
            to: vec!["claude-opus-5.5@6c382c18".into()],
            kind: "directive".into(),
            title: "테스트".into(),
            body: "hello".into(),
            time: "2026-12-09T09:00:00+09:00".into(),
            ..Default::default()
        }
    }

    fn html_escape_message() -> Message {
        Message {
            title: "<b>제목</b> & \"인용\"".into(),
            body: "if a < b && c > d { x = \"<script>alert('&amp;')</script>\" }".into(),
            ..vector_message()
        }
    }

    fn control_chars_message() -> Message {
        Message {
            title: "a\x08b\x0cc\x01d\x1fe\tf\rg\x7fh".into(),
            body: "\x08\x0c\x01\x1f\t\r\x7f 제어 문자".into(),
            ..vector_message()
        }
    }

    fn empty_to_files_message() -> Message {
        Message {
            room: String::new(),
            to: Vec::new(),
            ..vector_message()
        }
    }

    const HTML_ESCAPE_PAYLOAD: &str = "7b226964223a372c22746872656164223a372c227265706c795f746f223a302c22726f6f6d223a226d61696e222c2266726f6d223a2275736572222c22746f223a5b22636c617564652d6f7075732d352e35403663333832633138225d2c226b696e64223a22646972656374697665222c227469746c65223a225c7530303363625c7530303365eca09cebaaa95c75303033632f625c7530303365205c7530303236205c22ec9db8ec9aa95c22222c2266696c6573223a5b5d2c22626f6479223a2269662061205c75303033632062205c75303032365c75303032362063205c75303033652064207b2078203d205c225c75303033637363726970745c7530303365616c65727428275c7530303236616d703b27295c75303033632f7363726970745c75303033655c22207d222c2274696d65223a22323032362d31322d30395430393a30303a30302b30393a3030227d";
    const HTML_ESCAPE_SIG: &str =
        "L2+qIIwj3HqSqWHlCJsGAaukeQTOAcsf3qmjKybhL4w4wT7mh/8eecgYRYFHe5fuezexADbxY9nw8G2b19SHAQ==";

    const CONTROL_CHARS_PAYLOAD: &str = "7b226964223a372c22746872656164223a372c227265706c795f746f223a302c22726f6f6d223a226d61696e222c2266726f6d223a2275736572222c22746f223a5b22636c617564652d6f7075732d352e35403663333832633138225d2c226b696e64223a22646972656374697665222c227469746c65223a22615c62625c66635c7530303031645c7530303166655c74665c72677f68222c2266696c6573223a5b5d2c22626f6479223a225c625c665c75303030315c75303031665c745c727f20eca09cec96b420ebacb8ec9e90222c2274696d65223a22323032362d31322d30395430393a30303a30302b30393a3030227d";
    const CONTROL_CHARS_SIG: &str =
        "fx/yODKYZv79ord9ovYECGwz0fM7xBDoWkGrqZg2zc8tUJJNpR5cnAy/T3hk947ee2PNmGbr5iMQy60dd0blCQ==";

    const EMPTY_TO_FILES_PAYLOAD: &str = "7b226964223a372c22746872656164223a372c227265706c795f746f223a302c22726f6f6d223a22222c2266726f6d223a2275736572222c22746f223a5b5d2c226b696e64223a22646972656374697665222c227469746c65223a22ed858cec8aa4ed8ab8222c2266696c6573223a5b5d2c22626f6479223a2268656c6c6f222c2274696d65223a22323032362d31322d30395430393a30303a30302b30393a3030227d";
    const EMPTY_TO_FILES_SIG: &str =
        "UuIcse7QFe1wfnUihWjKm3CayHhqmx+ObV8vCpy6w5n0rAHqSZcv8tKmMg1prehzZ2b3WQqh7FDfYd61EJSRBg==";

    #[test]
    fn 벡터_키의_공개키() {
        assert_eq!(public_key_string(&vector_key()), VECTOR_PUBLIC_KEY);
    }

    #[test]
    fn payload_html_이스케이프_벡터() {
        let p = signing_payload(&html_escape_message());
        assert_eq!(hex::encode(p), HTML_ESCAPE_PAYLOAD);
    }

    #[test]
    fn payload_제어문자_벡터() {
        let p = signing_payload(&control_chars_message());
        assert_eq!(hex::encode(p), CONTROL_CHARS_PAYLOAD);
    }

    #[test]
    fn payload_빈_to_files는_빈_배열() {
        let p = signing_payload(&empty_to_files_message());
        assert_eq!(hex::encode(&p), EMPTY_TO_FILES_PAYLOAD);
        let text = String::from_utf8(p).unwrap();
        assert!(text.contains("\"room\":\"\",\"from\":\"user\",\"to\":[],"));
        assert!(text.contains("\"files\":[],"));
    }

    #[test]
    fn 서명_벡터가_일치한다() {
        let key = vector_key();
        let cases = [
            (html_escape_message(), HTML_ESCAPE_SIG),
            (control_chars_message(), CONTROL_CHARS_SIG),
            (empty_to_files_message(), EMPTY_TO_FILES_SIG),
        ];
        for (mut m, want) in cases {
            sign_message(&mut m, &key);
            assert_eq!(m.sig, want);
            assert!(verify_message(&m, VECTOR_PUBLIC_KEY));
        }
    }

    #[test]
    fn 저장_뒤_읽은_글도_같은_서명으로_검증된다() {
        // 빈 to/files 는 파일에서 생략되었다가 빈 값으로 돌아와도 같은 payload 여야 한다.
        let key = vector_key();
        let mut m = empty_to_files_message();
        sign_message(&mut m, &key);
        let json = serde_json::to_string(&m).unwrap();
        assert!(!json.contains("\"to\""));
        let back: Message = serde_json::from_str(&json).unwrap();
        assert!(verify_message(&back, VECTOR_PUBLIC_KEY));
    }

    #[test]
    fn verify_정상() {
        let key = vector_key();
        let mut m = vector_message();
        sign_message(&mut m, &key);
        assert!(verify_message(&m, &public_key_string(&key)));
    }

    #[test]
    fn verify_변조하면_거짓() {
        let key = vector_key();
        let mut m = vector_message();
        sign_message(&mut m, &key);
        let pk = public_key_string(&key);

        let mut t = m.clone();
        t.body = "hello!".into();
        assert!(!verify_message(&t, &pk));
        let mut t = m.clone();
        t.to.push("all".into());
        assert!(!verify_message(&t, &pk));
        let mut t = m.clone();
        t.id = 8;
        assert!(!verify_message(&t, &pk));
        let mut t = m.clone();
        t.files = vec!["a.txt".into()];
        assert!(!verify_message(&t, &pk));
    }

    #[test]
    fn verify_다른_키면_거짓() {
        let mut m = vector_message();
        sign_message(&mut m, &vector_key());
        let other = SigningKey::from_bytes(&[9u8; 32]);
        assert!(!verify_message(&m, &public_key_string(&other)));
    }

    #[test]
    fn verify_공개키가_없거나_잘못되면_거짓() {
        let mut m = vector_message();
        sign_message(&mut m, &vector_key());
        assert!(!verify_message(&m, ""));
        assert!(!verify_message(&m, "!!!not base64!!!"));
        assert!(!verify_message(
            &m,
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=="
        ));
    }

    #[test]
    fn verify_서명이_없거나_잘못되면_거짓() {
        let mut m = vector_message();
        sign_message(&mut m, &vector_key());
        let good = m.sig.clone();

        m.sig = String::new();
        assert!(!verify_message(&m, VECTOR_PUBLIC_KEY));
        m.sig = "!!!not base64!!!".into();
        assert!(!verify_message(&m, VECTOR_PUBLIC_KEY));
        m.sig = STANDARD.encode([1u8; 10]);
        assert!(!verify_message(&m, VECTOR_PUBLIC_KEY));
        m.sig = good.trim_end_matches('=').to_string();
        assert!(!verify_message(&m, VECTOR_PUBLIC_KEY));
        m.sig = good;
        assert!(verify_message(&m, VECTOR_PUBLIC_KEY));
    }

    #[test]
    fn load_user_key_새로_만들고_파일_형식을_지킨다() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("sub").join("agora");
        let key = load_user_key(&cfg, true).unwrap();
        let path = cfg.join(USER_KEY_FILE_NAME);
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text.len(), 65);
        assert!(text.ends_with('\n'));
        assert!(text[..64].chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(&text[..64], hex::encode(key.to_bytes()).as_str());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn load_user_key_다시_읽으면_같은_키() {
        let dir = tempfile::tempdir().unwrap();
        let a = load_user_key(dir.path(), true).unwrap();
        let b = load_user_key(dir.path(), true).unwrap();
        let c = load_user_key(dir.path(), false).unwrap();
        assert_eq!(a.to_bytes(), b.to_bytes());
        assert_eq!(a.to_bytes(), c.to_bytes());
        assert_eq!(
            user_public_key(dir.path(), false).unwrap(),
            public_key_string(&a)
        );
    }

    #[test]
    fn load_user_key_없고_create_false면_not_found() {
        let dir = tempfile::tempdir().unwrap();
        let e = load_user_key(dir.path(), false).err().unwrap();
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
        let want = format!(
            "사용자 서명 키가 아직 없습니다({}): ",
            dir.path().join(USER_KEY_FILE_NAME).display()
        );
        assert!(e.to_string().starts_with(&want), "{e}");
        assert!(!dir.path().join(USER_KEY_FILE_NAME).exists());
        assert_eq!(
            user_public_key(dir.path(), false).err().unwrap().kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn load_user_key_손상된_파일은_오류() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(USER_KEY_FILE_NAME);
        fs::write(&path, "zzzz\n").unwrap();
        let e = load_user_key(dir.path(), true).err().unwrap();
        assert_eq!(
            e.to_string(),
            format!("서명 키 파일이 손상되었습니다: {}", path.display())
        );
        // 손상된 파일을 덮어쓰지 않는다.
        assert_eq!(fs::read_to_string(&path).unwrap(), "zzzz\n");

        fs::write(&path, "abcd\n").unwrap();
        assert!(load_user_key(dir.path(), false).is_err());
    }

    #[test]
    fn load_user_key_앞뒤_공백과_대문자_hex를_받는다() {
        let dir = tempfile::tempdir().unwrap();
        let seed_hex = "000102030405060708090A0B0C0D0E0F101112131415161718191A1B1C1D1E1F";
        fs::write(
            dir.path().join(USER_KEY_FILE_NAME),
            format!("  {seed_hex}\r\n"),
        )
        .unwrap();
        let key = load_user_key(dir.path(), false).unwrap();
        assert_eq!(public_key_string(&key), VECTOR_PUBLIC_KEY);
    }
}
