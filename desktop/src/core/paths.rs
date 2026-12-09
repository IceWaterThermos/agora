//! 게시판 경로 처리. Go `path/filepath` 의 Clean·Abs·Base·Dir 를 현재 OS 규칙으로 옮겨,
//! Go CLI 와 같은 경로에서 같은 게시판 ID 가 나오게 한다.

use std::io;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// 게시판 디렉터리 이름.
const BOARD_DIR_NAME: &str = ".agora";

#[cfg(windows)]
const SEPARATOR: u8 = b'\\';
#[cfg(not(windows))]
const SEPARATOR: u8 = b'/';

#[cfg(windows)]
fn is_sep(c: u8) -> bool {
    c == b'\\' || c == b'/'
}

#[cfg(not(windows))]
fn is_sep(c: u8) -> bool {
    c == b'/'
}

/// 경로 맨 앞 볼륨 이름(드라이브 `C:`, UNC `\\server\share`, 장치 경로 `\\?\C:`·`\\.\C:`)의 바이트 길이.
/// 구분자와 ASCII 문자에서만 자르므로 결과는 항상 UTF-8 문자 경계다.
#[cfg(windows)]
fn volume_name_len(path: &[u8]) -> usize {
    if path.len() >= 2 && path[1] == b':' {
        return 2;
    }
    if path.is_empty() || !is_sep(path[0]) {
        return 0;
    }
    if has_prefix_fold(path, b"\\\\.\\UNC") {
        return unc_len(path, b"\\\\.\\UNC\\".len());
    }
    if has_prefix_fold(path, b"\\\\.")
        || has_prefix_fold(path, b"\\\\?")
        || has_prefix_fold(path, b"\\??")
    {
        if path.len() == 3 {
            return 3;
        }
        return match path[4..].iter().position(|&c| is_sep(c)) {
            // 장치 이름 다음 구분자 위치까지가 볼륨이다.
            Some(i) => 4 + i,
            None => path.len(),
        };
    }
    if path.len() >= 2 && is_sep(path[1]) {
        return unc_len(path, 2);
    }
    0
}

#[cfg(not(windows))]
fn volume_name_len(_path: &[u8]) -> usize {
    0
}

/// s 가 prefix 로 시작하는지 대소문자와 구분자 종류를 무시하고 판정한다.
/// s 가 더 길면 s[prefix.len()] 은 구분자여야 한다.
#[cfg(windows)]
fn has_prefix_fold(s: &[u8], prefix: &[u8]) -> bool {
    if s.len() < prefix.len() {
        return false;
    }
    for (i, &p) in prefix.iter().enumerate() {
        if is_sep(p) {
            if !is_sep(s[i]) {
                return false;
            }
        } else if !p.eq_ignore_ascii_case(&s[i]) {
            return false;
        }
    }
    s.len() == prefix.len() || is_sep(s[prefix.len()])
}

/// UNC 경로의 볼륨 접두 길이. prefix_len 은 호스트 이름 앞의 길이(`//host/share` 면 2)다.
#[cfg(windows)]
fn unc_len(path: &[u8], prefix_len: usize) -> usize {
    let mut count = 0;
    for (i, &c) in path.iter().enumerate().skip(prefix_len) {
        if is_sep(c) {
            count += 1;
            if count == 2 {
                return i;
            }
        }
    }
    path.len()
}

/// Go lazybuf: 출력이 입력과 달라지는 순간까지는 버퍼를 만들지 않는다. Windows 의 post_clean 이
/// "출력이 입력 그대로인가"를 구분하므로 같은 방식으로 옮긴다.
struct LazyBuf<'a> {
    path: &'a [u8],
    buf: Option<Vec<u8>>,
    w: usize,
    vol_and_path: &'a [u8],
    vol_len: usize,
}

impl LazyBuf<'_> {
    fn index(&self, i: usize) -> u8 {
        match &self.buf {
            Some(b) => b[i],
            None => self.path[i],
        }
    }

    fn append(&mut self, c: u8) {
        if self.buf.is_none() {
            if self.w < self.path.len() && self.path[self.w] == c {
                self.w += 1;
                return;
            }
            let mut b = vec![0u8; self.path.len()];
            b[..self.w].copy_from_slice(&self.path[..self.w]);
            self.buf = Some(b);
        }
        if let Some(b) = self.buf.as_mut() {
            if self.w < b.len() {
                b[self.w] = c;
            } else {
                b.push(c);
            }
        }
        self.w += 1;
    }

    #[cfg(windows)]
    fn prepend(&mut self, prefix: &[u8]) {
        let b = self.buf.get_or_insert_with(Vec::new);
        b.splice(0..0, prefix.iter().copied());
        self.w += prefix.len();
    }

    fn bytes(&self) -> Vec<u8> {
        match &self.buf {
            None => self.vol_and_path[..self.vol_len + self.w].to_vec(),
            Some(b) => {
                let mut v = self.vol_and_path[..self.vol_len].to_vec();
                v.extend_from_slice(&b[..self.w]);
                v
            }
        }
    }
}

/// Clean 결과가 상대 경로를 절대·루트 경로로 바꾸지 않게 고친다(Windows 전용).
#[cfg(windows)]
fn post_clean(out: &mut LazyBuf) {
    if out.vol_len != 0 {
        return;
    }
    let Some(buf) = out.buf.as_ref() else {
        return;
    };
    // 첫 요소에 ':' 가 있으면 앞에 .\ 를 붙여 a/../c: 가 c: 로 바뀌지 않게 한다.
    let colon_in_first = buf.iter().take_while(|&&c| !is_sep(c)).any(|&c| c == b':');
    // \??\ 로 시작하면 앞에 \. 를 붙여 \a\..\??\c:\x 가 \??\c:\x 로 바뀌지 않게 한다.
    let nt_prefix = buf.len() >= 3 && is_sep(buf[0]) && buf[1] == b'?' && buf[2] == b'?';
    if colon_in_first {
        out.prepend(&[b'.', SEPARATOR]);
    } else if nt_prefix {
        out.prepend(&[SEPARATOR, b'.']);
    }
}

#[cfg(not(windows))]
fn post_clean(_out: &mut LazyBuf) {}

/// '/' 를 OS 구분자로 바꾼다(Unix 에서는 그대로).
fn from_slash(b: &[u8]) -> Vec<u8> {
    b.iter()
        .map(|&c| if c == b'/' { SEPARATOR } else { c })
        .collect()
}

fn bytes_to_string(b: Vec<u8>) -> String {
    match String::from_utf8(b) {
        Ok(s) => s,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    }
}

fn clean_bytes(original: &[u8]) -> Vec<u8> {
    let vol_len = volume_name_len(original);
    let path = &original[vol_len..];
    if path.is_empty() {
        if vol_len > 1 && is_sep(original[0]) && is_sep(original[1]) {
            // UNC 루트
            return from_slash(original);
        }
        let mut v = original.to_vec();
        v.push(b'.');
        return v;
    }
    let rooted = is_sep(path[0]);

    // 불변식: r 은 다음에 읽을 위치, out.w 는 다음에 쓸 위치,
    // dotdot 은 `..` 가 더 지울 수 없는 위치(맨 앞 구분자 또는 앞쪽 ../.. 접두 끝)다.
    let n = path.len();
    let mut out = LazyBuf {
        path,
        buf: None,
        w: 0,
        vol_and_path: original,
        vol_len,
    };
    let (mut r, mut dotdot) = (0usize, 0usize);
    if rooted {
        out.append(SEPARATOR);
        r = 1;
        dotdot = 1;
    }

    while r < n {
        if is_sep(path[r]) || (path[r] == b'.' && (r + 1 == n || is_sep(path[r + 1]))) {
            // 빈 요소 또는 . 요소
            r += 1;
        } else if path[r] == b'.' && path[r + 1] == b'.' && (r + 2 == n || is_sep(path[r + 2])) {
            // .. 요소: 마지막 구분자까지 지운다
            r += 2;
            if out.w > dotdot {
                out.w -= 1;
                while out.w > dotdot && !is_sep(out.index(out.w)) {
                    out.w -= 1;
                }
            } else if !rooted {
                // 더 지울 수 없고 루트도 아니므로 .. 를 붙인다
                if out.w > 0 {
                    out.append(SEPARATOR);
                }
                out.append(b'.');
                out.append(b'.');
                dotdot = out.w;
            }
        } else {
            // 실제 요소: 필요하면 구분자를 붙이고 복사한다
            if (rooted && out.w != 1) || (!rooted && out.w != 0) {
                out.append(SEPARATOR);
            }
            while r < n && !is_sep(path[r]) {
                out.append(path[r]);
                r += 1;
            }
        }
    }

    // 빈 결과는 "."
    if out.w == 0 {
        out.append(b'.');
    }

    post_clean(&mut out);
    from_slash(&out.bytes())
}

/// Go `filepath.Clean` 을 현재 OS 규칙으로 옮긴 것이다. 문자열만 다루며 파일 시스템에 접근하지 않는다.
pub fn go_clean(p: &str) -> String {
    bytes_to_string(clean_bytes(p.as_bytes()))
}

#[cfg(windows)]
fn abs_impl(p: &Path) -> io::Result<PathBuf> {
    // std::path::absolute 는 Windows 에서 GetFullPathNameW 를 쓴다(Go syscall.FullPath 와 같다).
    let full = std::path::absolute(p)?;
    Ok(PathBuf::from(go_clean(&full.to_string_lossy())))
}

#[cfg(not(windows))]
fn abs_impl(p: &Path) -> io::Result<PathBuf> {
    let s = p.to_string_lossy();
    if s.starts_with('/') {
        return Ok(PathBuf::from(go_clean(&s)));
    }
    let wd = std::env::current_dir()?;
    Ok(PathBuf::from(go_clean(&format!(
        "{}/{}",
        wd.to_string_lossy(),
        s
    ))))
}

/// Go `filepath.Abs`: 절대 경로로 만들고 Clean 한다. 빈 경로는 현재 디렉터리(".")로 본다.
/// 파일 시스템 존재 여부는 확인하지 않는다.
pub fn go_abs(p: &Path) -> io::Result<PathBuf> {
    if p.as_os_str().is_empty() {
        return abs_impl(Path::new("."));
    }
    abs_impl(p)
}

/// Go `filepath.Base`.
pub fn go_base(p: &str) -> String {
    if p.is_empty() {
        return ".".to_string();
    }
    let mut b = p.as_bytes();
    // 끝의 구분자를 뗀다.
    while let Some(&last) = b.last() {
        if !is_sep(last) {
            break;
        }
        b = &b[..b.len() - 1];
    }
    // 볼륨 이름을 버린다.
    b = &b[volume_name_len(b)..];
    // 마지막 요소만 남긴다.
    if let Some(i) = b.iter().rposition(|&c| is_sep(c)) {
        b = &b[i + 1..];
    }
    if b.is_empty() {
        // 구분자뿐이었다.
        return bytes_to_string(vec![SEPARATOR]);
    }
    bytes_to_string(b.to_vec())
}

/// Go `filepath.Dir`.
pub fn go_dir(p: &str) -> String {
    let b = p.as_bytes();
    let vol_len = volume_name_len(b);
    let mut i = b.len();
    while i > vol_len && !is_sep(b[i - 1]) {
        i -= 1;
    }
    // i 는 마지막 구분자 다음 위치(구분자가 없으면 볼륨 끝)다.
    let dir = clean_bytes(&b[vol_len..i]);
    // 볼륨 이름의 '/' 는 OS 구분자로 바꿔 돌려준다(Go VolumeName).
    let mut v = from_slash(&b[..vol_len]);
    if dir == b"." && vol_len > 2 {
        // UNC
        return bytes_to_string(v);
    }
    v.extend_from_slice(&dir);
    bytes_to_string(v)
}

/// 경로 끝이 `.agora`(대소문자 무시)면 (상위 경로, true), 아니면 (p, false). 문자열만 다룬다.
pub fn trim_board_dir(p: &str) -> (String, bool) {
    if go_base(p).eq_ignore_ascii_case(BOARD_DIR_NAME) {
        (go_dir(p), true)
    } else {
        (p.to_string(), false)
    }
}

/// `\\?\UNC\server\share\x` 는 `\\server\share\x` 로, `\\?\C:\x` 는 `C:\x` 로 바꾼다. 그 밖의 경로는 그대로 둔다.
pub fn strip_verbatim(p: &Path) -> PathBuf {
    let Some(s) = p.to_str() else {
        return p.to_path_buf();
    };
    if let Some(rest) = s.strip_prefix("\\\\?\\UNC\\") {
        return PathBuf::from(format!("\\\\{rest}"));
    }
    if let Some(rest) = s.strip_prefix("\\\\?\\") {
        let b = rest.as_bytes();
        if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
            return PathBuf::from(rest);
        }
    }
    p.to_path_buf()
}

/// 사용자가 준 프로젝트 디렉터리(또는 .agora 경로)를 절대 경로로 정리하고, 끝이 .agora 면 상위로 바꾼다.
/// 경로가 있으면 심볼릭 링크·Windows 8.3 짧은 이름을 펼친 실제 경로를 쓰고(같은 디렉터리가 같은 게시판 ID 가 되도록),
/// 펼치지 못하면(없는 경로 등) 절대 경로 그대로 쓴다. 8.3 이름(AGORA~1)처럼 펼친 뒤에야 드러나는 .agora 도 상위로 바꾼다.
/// 파일 시스템에 접근하므로(끊긴 네트워크 경로는 오래 걸린다) 이미 정규화되어 저장된 목록 항목에는 쓰지 않는다(entry_id 를 쓴다).
/// Go filepath.EvalSymlinks 가 디렉터리 정션을 펼치는 동작은 go.mod 의 `go 1.22`(GODEBUG winsymlink=0)에 기댄다.
/// go 지시어를 1.23 이상으로 올리면 Go 가 정션을 펼치지 않아 canonicalize 와 게시판 ID 가 달라질 수 있다.
pub fn normalize_board_path(p: &Path) -> io::Result<PathBuf> {
    normalize_board_path_with(p, &|q: &Path| std::fs::canonicalize(q))
}

/// normalize_board_path 의 본체다. 실제 경로를 얻는 함수(canon)를 바꿔 끼워 드라이브 매핑 규칙을 시험할 수 있다.
fn normalize_board_path_with(
    p: &Path,
    canon: &dyn Fn(&Path) -> io::Result<PathBuf>,
) -> io::Result<PathBuf> {
    let abs = go_abs(p)?;
    let (mut abs, trimmed) = trim_board_dir(&go_clean(&abs.to_string_lossy()));
    if let Some(real) = real_path(&abs, canon) {
        abs = real;
        if !trimmed {
            abs = trim_board_dir(&abs).0;
        }
    }
    Ok(PathBuf::from(abs))
}

/// 경로의 볼륨 이름(`C:`, `\\server\share`)이다. Windows 밖에서는 빈 문자열이다.
fn volume_of(p: &str) -> &str {
    &p[..volume_name_len(p.as_bytes())]
}

/// abs 의 실제 경로(심볼릭 링크·8.3 짧은 이름을 펼친 경로)다. 얻지 못하면 None 이다.
/// canonicalize 는 subst 드라이브와 네트워크 드라이브 문자를 원래 위치(다른 드라이브·UNC 경로)로 바꾸지만
/// Go filepath.EvalSymlinks 는 드라이브 문자를 그대로 둔다. 그래서 볼륨이 바뀌었고 결과가 입력 볼륨 루트의
/// 실제 경로 아래에 있으면 그 부분을 입력 볼륨으로 되돌려, Go CLI 와 같은 게시판 ID 가 되게 한다.
/// 다른 볼륨을 가리키는 심볼릭 링크·정션처럼 루트 아래가 아니면 Go 와 같이 펼친 경로를 쓴다.
fn real_path(abs: &str, canon: &dyn Fn(&Path) -> io::Result<PathBuf>) -> Option<String> {
    let real = go_clean(&strip_verbatim(&canon(Path::new(abs)).ok()?).to_string_lossy());
    let vol = volume_of(abs);
    if vol.is_empty() || volume_of(&real).eq_ignore_ascii_case(vol) {
        return Some(real);
    }
    let root = format!("{vol}{}", std::path::MAIN_SEPARATOR);
    let Ok(root_real) = canon(Path::new(&root)) else {
        return Some(real);
    };
    let root_real = go_clean(&strip_verbatim(&root_real).to_string_lossy());
    let n = root_real.len();
    if real.len() < n || !real.is_char_boundary(n) || !real[..n].eq_ignore_ascii_case(&root_real) {
        return Some(real);
    }
    let rest = &real[n..];
    if !root_real.ends_with(is_sep_char) && !rest.is_empty() && !rest.starts_with(is_sep_char) {
        // root_real 이 C:\work 이고 real 이 C:\workspace 인 경우처럼 경로 구성 요소 중간에서 일치한 것이다.
        return Some(real);
    }
    Some(go_clean(&format!(
        "{root}{}",
        rest.trim_start_matches(is_sep_char)
    )))
}

fn is_sep_char(c: char) -> bool {
    c.is_ascii() && is_sep(c as u8)
}

/// Go `strings.ToLower`: 문자마다 소문자로 바꾸되 U+0130 은 'i' 하나로 바꾼다.
/// `str::to_lowercase` 는 끝의 Σ 를 ς 로 바꾸는 등 Go 와 달라서 쓰지 않는다.
pub fn go_to_lower(s: &str) -> String {
    s.chars()
        .flat_map(|c| {
            if c == '\u{130}' {
                'i'.to_lowercase()
            } else {
                c.to_lowercase()
            }
        })
        .collect()
}

/// 경로에서 계산하는 12자 hex 게시판 ID 다. 절대 경로로 정리하고 끝의 .agora 를 떼어 소문자로 바꾼 경로의
/// sha256 앞 6바이트이며, 대소문자만 다른 경로나 끝에 .agora 가 붙은 경로는 같은 ID 가 된다.
/// 파일 시스템에 접근하지 않으므로 목록 항목마다 불러도 된다.
pub fn entry_id(path: &str) -> String {
    let p = match go_abs(Path::new(path)) {
        Ok(abs) => trim_board_dir(&go_clean(&abs.to_string_lossy())).0,
        Err(_) => path.to_string(),
    };
    let sum = Sha256::digest(go_to_lower(&p).as_bytes());
    hex::encode(&sum[..6])
}

/// 사용자가 준 경로의 게시판 ID 다. normalize_board_path 로 펼친 뒤 계산하므로 8.3 짧은 경로·심볼릭 링크·긴 경로가
/// 같은 ID 가 된다. 정규화에 실패하면 원래 경로로 계산한다. 파일 시스템에 접근하므로 목록 항목에는 entry_id 를 쓴다.
pub fn board_id(path: &str) -> String {
    match normalize_board_path(Path::new(path)) {
        Ok(p) => entry_id(&p.to_string_lossy()),
        Err(_) => entry_id(path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (입력, Clean, Base, Dir): Go 1.26 Windows 의 filepath 결과를 그대로 옮긴 것이다.
    #[cfg(windows)]
    const GO_PATH_CASES: &[(&str, &str, &str, &str)] = &[
        ("", ".", ".", "."),
        (".", ".", ".", "."),
        ("..", "..", "..", "."),
        ("C:", "C:.", "\\", "C:."),
        ("C:\\", "C:\\", "\\", "C:\\"),
        ("C:/", "C:\\", "\\", "C:\\"),
        ("C:/a//b/../c/", "C:\\a\\c", "c", "C:\\a\\c"),
        ("C:\\a\\..\\..\\b", "C:\\b", "b", "C:\\"),
        ("a/../b", "b", "b", "."),
        ("a/..", ".", "..", "a"),
        ("../a", "..\\a", "a", ".."),
        ("..\\..\\a", "..\\..\\a", "a", "..\\.."),
        ("ab:c", "ab:c", "ab:c", "."),
        ("a/../ab:c", ".\\ab:c", "ab:c", "."),
        (
            "\\\\server\\share",
            "\\\\server\\share",
            "\\",
            "\\\\server\\share",
        ),
        (
            "\\\\server\\share\\",
            "\\\\server\\share\\",
            "\\",
            "\\\\server\\share\\",
        ),
        (
            "\\\\server\\share\\..\\x",
            "\\\\server\\share\\x",
            "x",
            "\\\\server\\share\\",
        ),
        (
            "\\\\server\\share\\a\\..",
            "\\\\server\\share\\",
            "..",
            "\\\\server\\share\\a",
        ),
        ("\\\\?\\C:\\a\\..\\b", "\\\\?\\C:\\b", "b", "\\\\?\\C:\\"),
        ("\\\\?\\C:\\", "\\\\?\\C:\\", "\\", "\\\\?\\C:\\"),
        ("\\\\.\\C:\\x", "\\\\.\\C:\\x", "x", "\\\\.\\C:\\"),
        (
            "\\\\.\\UNC\\s\\sh\\x\\..",
            "\\\\.\\UNC\\s\\sh\\",
            "..",
            "\\\\.\\UNC\\s\\sh\\x",
        ),
        ("\\a\\b\\", "\\a\\b", "b", "\\a\\b"),
        ("/", "\\", "\\", "\\"),
        ("//", "\\\\", "\\", "\\\\."),
        ("\\\\", "\\\\", "\\", "\\\\."),
        ("\\\\server", "\\\\server", "\\", "\\\\server"),
        ("C:a\\b", "C:a\\b", "b", "C:a"),
        ("C:..\\x", "C:..\\x", "x", "C:.."),
        ("\\??\\C:\\x", "\\??\\C:\\x", "x", "\\??\\C:\\"),
        ("\\a\\..\\??\\c:\\x", "\\.\\??\\c:\\x", "x", "\\.\\??\\c:"),
        (
            "C:\\Project\\.\\Other\\..\\Agora",
            "C:\\Project\\Agora",
            "Agora",
            "C:\\Project",
        ),
        (
            "\\\\Server\\Share\\Project\\.AGORA",
            "\\\\Server\\Share\\Project\\.AGORA",
            ".AGORA",
            "\\\\Server\\Share\\Project",
        ),
        ("홍길동\\..\\x\\ÄÖ\\", "x\\ÄÖ", "ÄÖ", "x\\ÄÖ"),
        (".agora", ".agora", ".agora", "."),
        ("C:\\.agora", "C:\\.agora", ".agora", "C:\\"),
        (
            "C:\\Project\\Agora\\.agora\\",
            "C:\\Project\\Agora\\.agora",
            ".agora",
            "C:\\Project\\Agora\\.agora",
        ),
        ("x\\y.", "x\\y.", "y.", "x"),
        ("C:x", "C:x", "x", "C:."),
        ("\\\\a\\b\\c\\d", "\\\\a\\b\\c\\d", "d", "\\\\a\\b\\c"),
        (
            "\\\\?\\UNC\\srv\\sh\\p\\..\\q",
            "\\\\?\\UNC\\srv\\sh\\q",
            "q",
            "\\\\?\\UNC\\srv\\sh",
        ),
        ("C:\\a\\.\\.\\b", "C:\\a\\b", "b", "C:\\a"),
    ];

    #[cfg(windows)]
    #[test]
    fn go_clean_base_dir_match_go_on_windows() {
        for &(input, clean, base, dir) in GO_PATH_CASES {
            assert_eq!(go_clean(input), clean, "Clean({input:?})");
            assert_eq!(go_base(input), base, "Base({input:?})");
            assert_eq!(go_dir(input), dir, "Dir({input:?})");
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn go_clean_base_dir_basic_unix() {
        assert_eq!(go_clean(""), ".");
        assert_eq!(go_clean("/a//b/../c/"), "/a/c");
        assert_eq!(go_clean("a/../.."), "..");
        assert_eq!(go_clean("/../a"), "/a");
        assert_eq!(go_base("/a/b/"), "b");
        assert_eq!(go_base("/"), "/");
        assert_eq!(go_dir("/a/b"), "/a");
        assert_eq!(go_dir("a"), ".");
    }

    #[test]
    fn go_clean_is_idempotent() {
        for s in ["", ".", "a/b/../c", "../x/./y/", "/a/b//c", "x/.agora/"] {
            let once = go_clean(s);
            assert_eq!(go_clean(&once), once, "{s:?}");
        }
    }

    #[test]
    fn trim_board_dir_cases() {
        let sep = std::path::MAIN_SEPARATOR;
        let proj = format!("{sep}tmp{sep}proj");
        for suffix in [".agora", ".AGORA", ".Agora"] {
            let p = format!("{proj}{sep}{suffix}");
            assert_eq!(trim_board_dir(&p), (proj.clone(), true), "{p}");
        }
        let plain = format!("{proj}{sep}x.agora");
        assert_eq!(trim_board_dir(&plain), (plain.clone(), false));
        assert_eq!(trim_board_dir(&proj), (proj.clone(), false));
        // 한 번만 뗀다.
        let twice = format!("{proj}{sep}.agora{sep}.agora");
        assert_eq!(trim_board_dir(&twice), (format!("{proj}{sep}.agora"), true));
    }

    #[test]
    fn strip_verbatim_cases() {
        assert_eq!(
            strip_verbatim(Path::new("\\\\?\\UNC\\server\\share\\x")),
            PathBuf::from("\\\\server\\share\\x")
        );
        assert_eq!(
            strip_verbatim(Path::new("\\\\?\\C:\\x\\y")),
            PathBuf::from("C:\\x\\y")
        );
        assert_eq!(
            strip_verbatim(Path::new("\\\\?\\Volume{1234}\\x")),
            PathBuf::from("\\\\?\\Volume{1234}\\x")
        );
        assert_eq!(
            strip_verbatim(Path::new("C:\\plain")),
            PathBuf::from("C:\\plain")
        );
        assert_eq!(
            strip_verbatim(Path::new("\\\\server\\share")),
            PathBuf::from("\\\\server\\share")
        );
    }

    #[test]
    fn go_to_lower_matches_go() {
        // 끝의 Σ 도 문맥 없이 σ 로 바뀐다(str::to_lowercase 는 ς).
        assert_eq!(go_to_lower("ΑΣ"), "ασ");
        // U+0130 은 'i' 하나다.
        assert_eq!(go_to_lower("\u{130}A"), "ia");
        assert_eq!(go_to_lower("Ünï Code 홍길동"), "ünï code 홍길동");
        assert_eq!(go_to_lower("ABC.agora"), "abc.agora");
    }

    /// vectors.json entryId 의 Windows 항목(이름, 경로, ID).
    #[cfg(windows)]
    const WINDOWS_ENTRY_ID_CASES: &[(&str, &str, &str)] = &[
        ("win-plain", "C:\\Project\\Agora", "ffb66f568b47"),
        ("win-lowercase", "c:\\project\\agora", "ffb66f568b47"),
        (
            "win-agora-suffix",
            "C:\\Project\\Agora\\.agora",
            "ffb66f568b47",
        ),
        (
            "win-AGORA-suffix",
            "C:\\Project\\Agora\\.AGORA",
            "ffb66f568b47",
        ),
        (
            "win-trailing-separator",
            "C:\\Project\\Agora\\",
            "ffb66f568b47",
        ),
        (
            "win-agora-suffix-trailing-separator",
            "C:\\Project\\Agora\\.agora\\",
            "ffb66f568b47",
        ),
        (
            "win-double-separator",
            "C:\\Project\\\\Agora\\.agora",
            "ffb66f568b47",
        ),
        (
            "win-dot-dotdot",
            "C:\\Project\\.\\Other\\..\\Agora",
            "ffb66f568b47",
        ),
        (
            "win-forward-slashes",
            "C:/Project/Agora/.agora",
            "ffb66f568b47",
        ),
        (
            "win-only-one-suffix-trimmed",
            "C:\\Project\\.agora\\.agora",
            "dd8168b57802",
        ),
        (
            "win-suffix-is-part-of-name",
            "C:\\Project\\my.agora",
            "b6d9b23e7f7c",
        ),
        ("win-drive-root-agora", "C:\\.agora", "3dc8472eaebe"),
        (
            "win-unc",
            "\\\\Server\\Share\\Project\\.AGORA",
            "818c395a62da",
        ),
        (
            "win-unicode-lowercase",
            "C:\\Users\\홍길동\\Ünï Code\\ΑΣ",
            "e3e564eda20a",
        ),
    ];

    #[cfg(windows)]
    #[test]
    fn entry_id_windows_vectors() {
        assert_eq!(WINDOWS_ENTRY_ID_CASES.len(), 14);
        for &(name, path, id) in WINDOWS_ENTRY_ID_CASES {
            assert_eq!(entry_id(path), id, "{name}: {path}");
        }
    }

    /// 상수 표가 vectors.json 과 어긋나지 않는지 확인한다.
    #[cfg(windows)]
    #[test]
    fn entry_id_table_matches_vectors_file() {
        let v: serde_json::Value =
            serde_json::from_str(include_str!("../../../testdata/conformance/vectors.json"))
                .unwrap();
        let mut n = 0;
        for c in v["entryId"].as_array().unwrap() {
            if c["os"].as_str() != Some("windows") {
                continue;
            }
            n += 1;
            let name = c["name"].as_str().unwrap();
            let row = WINDOWS_ENTRY_ID_CASES
                .iter()
                .find(|r| r.0 == name)
                .unwrap_or_else(|| panic!("표에 없는 사례: {name}"));
            assert_eq!(row.1, c["path"].as_str().unwrap(), "{name} 경로");
            assert_eq!(row.2, c["id"].as_str().unwrap(), "{name} ID");
        }
        assert_eq!(n, WINDOWS_ENTRY_ID_CASES.len());
    }

    #[test]
    fn entry_id_ignores_case_and_agora_suffix_for_real_paths() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().to_string_lossy().into_owned();
        let sep = std::path::MAIN_SEPARATOR;
        let id = entry_id(&base);
        assert_eq!(id.len(), 12);
        for suffix in [".agora", ".AGORA", ".Agora"] {
            assert_eq!(entry_id(&format!("{base}{sep}{suffix}")), id, "{suffix}");
        }
        assert_eq!(entry_id(&base.to_uppercase()), id);
        assert_ne!(entry_id(&format!("{base}{sep}x.agora")), id);
    }

    #[test]
    fn normalize_board_path_trims_board_dir() {
        let dir = tempfile::tempdir().unwrap();
        let proj = dir.path().join("proj");
        std::fs::create_dir_all(proj.join(".agora")).unwrap();
        let want = normalize_board_path(&proj).unwrap();
        assert_eq!(normalize_board_path(&proj.join(".agora")).unwrap(), want);
        assert_eq!(normalize_board_path(&proj.join(".AGORA")).unwrap(), want);
        assert!(!want.to_string_lossy().ends_with(".agora"));
        assert!(!want.to_string_lossy().starts_with("\\\\?\\"));
    }

    #[test]
    fn normalize_board_path_keeps_missing_path_absolute() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("no-such-dir").join("proj");
        let got = normalize_board_path(&missing).unwrap();
        assert_eq!(got, PathBuf::from(go_clean(&missing.to_string_lossy())));
        assert!(got.is_absolute());
        // 없는 경로여도 .agora 접미는 대소문자와 상관없이 뗀다.
        for suffix in [".agora", ".AGORA"] {
            assert_eq!(normalize_board_path(&missing.join(suffix)).unwrap(), got);
        }
    }

    #[test]
    fn normalize_board_path_has_no_verbatim_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let got = normalize_board_path(dir.path()).unwrap();
        let s = got.to_string_lossy();
        assert!(!s.starts_with("\\\\?\\"), "{s}");
        assert!(got.is_absolute());
    }

    /// 표에 있는 경로만 실제 경로로 바꿔 주는 가짜 canonicalize 다(\\?\ 접두를 붙여 std 결과를 흉내 낸다).
    #[cfg(windows)]
    fn fake_canon(
        table: &'static [(&'static str, &'static str)],
    ) -> impl Fn(&Path) -> io::Result<PathBuf> {
        move |p: &Path| {
            let s = p.to_string_lossy();
            table
                .iter()
                .find(|(from, _)| from.eq_ignore_ascii_case(&s))
                .map(|(_, to)| PathBuf::from(*to))
                .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
        }
    }

    #[cfg(windows)]
    #[test]
    fn normalize_keeps_subst_and_mapped_drive_letters_like_go() {
        // subst S: C:\work → Go 는 S:\proj 그대로, canonicalize 는 C:\work\proj
        let subst = fake_canon(&[(r"S:\proj", r"\\?\C:\work\proj"), (r"S:\", r"\\?\C:\work\")]);
        let got = normalize_board_path_with(Path::new(r"S:\proj"), &subst).unwrap();
        assert_eq!(got, PathBuf::from(r"S:\proj"));
        let got = normalize_board_path_with(Path::new(r"S:\proj\.agora"), &subst).unwrap();
        assert_eq!(got, PathBuf::from(r"S:\proj"));

        // 네트워크 드라이브 Z: = \\srv\share → canonicalize 는 UNC 로 바꾼다
        let mapped = fake_canon(&[
            (r"Z:\team\proj", r"\\?\UNC\srv\share\team\proj"),
            (r"Z:\", r"\\?\UNC\srv\share\"),
        ]);
        let got = normalize_board_path_with(Path::new(r"Z:\team\proj"), &mapped).unwrap();
        assert_eq!(got, PathBuf::from(r"Z:\team\proj"));

        // 드라이브 루트 자체
        let got = normalize_board_path_with(Path::new(r"S:\"), &subst).unwrap();
        assert_eq!(got, PathBuf::from(r"S:\"));
    }

    #[cfg(windows)]
    #[test]
    fn normalize_follows_cross_volume_links_like_go() {
        // C:\link 가 D:\target 을 가리키는 링크면 Go 와 같이 펼친 경로를 쓴다
        let link = fake_canon(&[
            (r"C:\link\proj", r"\\?\D:\target\proj"),
            (r"C:\", r"\\?\C:\"),
        ]);
        let got = normalize_board_path_with(Path::new(r"C:\link\proj"), &link).unwrap();
        assert_eq!(got, PathBuf::from(r"D:\target\proj"));

        // subst 루트 C:\work 와 이름 앞부분만 같은 C:\workspace 는 루트 아래가 아니다
        let partial = fake_canon(&[(r"S:\x", r"\\?\C:\workspace\x"), (r"S:\", r"\\?\C:\work\")]);
        let got = normalize_board_path_with(Path::new(r"S:\x"), &partial).unwrap();
        assert_eq!(got, PathBuf::from(r"C:\workspace\x"));

        // 같은 볼륨이면 canonicalize 결과(8.3 펼침 등)를 그대로 쓴다
        let same = fake_canon(&[(r"C:\PROGRA~1\proj", r"\\?\C:\Program Files\proj")]);
        let got = normalize_board_path_with(Path::new(r"C:\PROGRA~1\proj"), &same).unwrap();
        assert_eq!(got, PathBuf::from(r"C:\Program Files\proj"));
    }

    #[test]
    fn board_id_equals_entry_id_of_normalized_path() {
        let dir = tempfile::tempdir().unwrap();
        let proj = dir.path().join("proj");
        std::fs::create_dir_all(proj.join(".agora")).unwrap();
        let norm = normalize_board_path(&proj).unwrap();
        let id = board_id(&proj.to_string_lossy());
        assert_eq!(id, entry_id(&norm.to_string_lossy()));
        assert_eq!(board_id(&proj.join(".AGORA").to_string_lossy()), id);
    }

    /// Windows 8.3 짧은 경로를 돌려준다. 실패하면 None.
    #[cfg(windows)]
    fn short_path(p: &Path) -> Option<String> {
        use std::os::windows::ffi::OsStrExt;

        #[link(name = "kernel32")]
        extern "system" {
            fn GetShortPathNameW(long: *const u16, short: *mut u16, len: u32) -> u32;
        }

        let wide: Vec<u16> = p
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut buf = vec![0u16; 1024];
        // SAFETY: wide 는 NUL 로 끝나는 유효한 버퍼이고, buf 는 지정한 길이만큼 쓸 수 있다.
        let n = unsafe { GetShortPathNameW(wide.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
        if n == 0 || n as usize > buf.len() {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..n as usize]))
    }

    #[cfg(windows)]
    #[test]
    fn short_and_long_path_are_same_board() {
        let dir = tempfile::tempdir().unwrap();
        // 8.3 이름이 생기도록 긴 이름의 디렉터리를 쓴다.
        let proj = dir.path().join("agora-long-directory-name");
        std::fs::create_dir_all(proj.join(".agora")).unwrap();
        let long = normalize_board_path(&proj).unwrap();
        let Some(short) = short_path(&long) else {
            eprintln!("GetShortPathNameW 실패: 건너뜀");
            return;
        };
        if short.eq_ignore_ascii_case(&long.to_string_lossy()) {
            eprintln!("이 볼륨은 8.3 짧은 이름을 만들지 않음: 건너뜀");
            return;
        }
        assert_eq!(board_id(&short), board_id(&long.to_string_lossy()));
        let n = normalize_board_path(Path::new(&short)).unwrap();
        assert!(
            n.to_string_lossy()
                .eq_ignore_ascii_case(&long.to_string_lossy()),
            "{short} → {}",
            n.display()
        );
        // .agora 의 8.3 이름(AGORA~1)처럼 펼친 뒤에야 드러나는 .agora 도 상위로 바꾼다.
        if let Some(short_root) = short_path(&long.join(".agora")) {
            if !go_base(&short_root).eq_ignore_ascii_case(".agora") {
                let n = normalize_board_path(Path::new(&short_root)).unwrap();
                assert!(
                    n.to_string_lossy()
                        .eq_ignore_ascii_case(&long.to_string_lossy()),
                    "{short_root} → {}",
                    n.display()
                );
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn go_abs_windows_handles_forward_slashes_and_empty() {
        let got = go_abs(Path::new("C:/Project/Agora/")).unwrap();
        assert_eq!(got, PathBuf::from("C:\\Project\\Agora"));
        let cwd = std::env::current_dir().unwrap();
        assert_eq!(
            go_abs(Path::new("")).unwrap(),
            PathBuf::from(go_clean(&cwd.to_string_lossy()))
        );
    }

    #[test]
    fn go_abs_relative_joins_current_dir() {
        let cwd = std::env::current_dir().unwrap();
        let got = go_abs(Path::new("some/../rel")).unwrap();
        assert_eq!(
            got,
            PathBuf::from(go_clean(&cwd.join("rel").to_string_lossy()))
        );
    }
}
