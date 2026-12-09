//! 설정 디렉터리 경로 처리. 게시판 목록(boards.json)과 사용자 서명 키가 이 디렉터리에 놓인다.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::core::paths::go_abs;

/// 설정 디렉터리 이름을 지정하는 명령행 옵션.
const CONFIG_DIR_FLAG: &str = "--config-dir";

/// 기본 설정 디렉터리(`<사용자 설정 폴더>/agora`)를 돌려준다. 디렉터리를 만들지는 않는다.
pub fn default_config_dir() -> io::Result<PathBuf> {
    dirs::config_dir()
        .map(|d| d.join("agora"))
        .ok_or_else(|| io::Error::other("사용자 설정 디렉터리를 찾을 수 없습니다"))
}

/// `--config-dir` 값이 있으면(비어 있지 않을 때) 절대 경로로, 없으면 기본 설정 디렉터리를 돌려준다.
/// 디렉터리를 만들지는 않는다.
pub fn resolve_config_dir(flag: Option<&str>) -> io::Result<PathBuf> {
    match flag {
        Some(f) if !f.is_empty() => go_abs(Path::new(f)),
        _ => default_config_dir(),
    }
}

/// 설정 디렉터리를 소유자만 접근하도록(Unix 에서 0700) 만든다. 이미 있으면 그대로 둔다.
pub fn ensure_config_dir(dir: &Path) -> io::Result<()> {
    create_private_dir(dir)
}

#[cfg(unix)]
fn create_private_dir(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

#[cfg(not(unix))]
fn create_private_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)
}

/// 명령행 인자에서 `--config-dir <경로>` 또는 `--config-dir=<경로>` 의 값을 찾는다.
/// 첫 인자(실행 파일 이름)를 넘겨도 되고 넘기지 않아도 된다. `--` 뒤는 보지 않는다.
pub fn parse_config_dir_arg<I: IntoIterator<Item = String>>(args: I) -> Option<String> {
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        if a == "--" {
            return None;
        }
        if a == CONFIG_DIR_FLAG {
            return it.next();
        }
        if let Some(v) = a.strip_prefix("--config-dir=") {
            return Some(v.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn 기본_설정_디렉터리는_agora로_끝난다() {
        // 설정 폴더를 찾지 못하는 환경에서는 오류이므로 성공한 경우만 확인한다.
        if let Ok(p) = default_config_dir() {
            assert_eq!(p.file_name().unwrap(), "agora");
        }
    }

    #[test]
    fn resolve_config_dir_지정하면_절대_경로() {
        let dir = tempfile::tempdir().unwrap();
        let got = resolve_config_dir(Some(dir.path().to_str().unwrap())).unwrap();
        assert!(got.is_absolute());
        assert_eq!(got, go_abs(dir.path()).unwrap());
    }

    #[test]
    fn resolve_config_dir_상대_경로도_절대_경로로() {
        let got = resolve_config_dir(Some("some-rel-dir")).unwrap();
        assert!(got.is_absolute());
        assert!(got.ends_with("some-rel-dir"));
    }

    #[test]
    fn resolve_config_dir_없거나_비면_기본값() {
        let want = default_config_dir().ok();
        assert_eq!(resolve_config_dir(None).ok(), want);
        assert_eq!(resolve_config_dir(Some("")).ok(), want);
    }

    #[test]
    fn ensure_config_dir_중첩_디렉터리를_만들고_여러_번_불러도_된다() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a").join("agora");
        ensure_config_dir(&p).unwrap();
        assert!(p.is_dir());
        ensure_config_dir(&p).unwrap();
        assert!(p.is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn ensure_config_dir_유닉스에서_0700() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("agora");
        ensure_config_dir(&p).unwrap();
        let mode = fs::metadata(&p).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[test]
    fn ensure_config_dir_파일이_있으면_오류() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("agora");
        fs::write(&p, "x").unwrap();
        assert!(ensure_config_dir(&p).is_err());
    }

    #[test]
    fn parse_config_dir_arg_공백_형식() {
        let got = parse_config_dir_arg(args(&["agora-desktop", "--config-dir", "C:\\cfg"]));
        assert_eq!(got.as_deref(), Some("C:\\cfg"));
    }

    #[test]
    fn parse_config_dir_arg_등호_형식() {
        let got = parse_config_dir_arg(args(&["--config-dir=/tmp/x y", "other"]));
        assert_eq!(got.as_deref(), Some("/tmp/x y"));
    }

    #[test]
    fn parse_config_dir_arg_실행_파일_이름_없이도_된다() {
        let got = parse_config_dir_arg(args(&["--foo", "--config-dir", "d"]));
        assert_eq!(got.as_deref(), Some("d"));
    }

    #[test]
    fn parse_config_dir_arg_없거나_값이_빠지면_none() {
        assert_eq!(parse_config_dir_arg(args(&["app", "--other", "x"])), None);
        assert_eq!(parse_config_dir_arg(args(&["app", "--config-dir"])), None);
        assert_eq!(parse_config_dir_arg(Vec::<String>::new()), None);
    }

    #[test]
    fn parse_config_dir_arg_이중_대시_뒤는_보지_않는다() {
        assert_eq!(
            parse_config_dir_arg(args(&["app", "--", "--config-dir", "x"])),
            None
        );
    }
}
