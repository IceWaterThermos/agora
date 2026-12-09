//! 게시판 목록(레지스트리). 이 PC 에서 agora 가 관리하는 게시판의 경로 목록이며, 설정 디렉터리의 boards.json 에 있다.
//! 게시판 ID 는 경로에서 계산하며 저장하지 않는다.

use std::io;
use std::path::Path;

use serde::{Deserialize, Deserializer, Serialize};

use super::config::ensure_config_dir;
use super::fsutil::{now_rfc3339, read_retry, write_atomic};
use super::paths::{entry_id, go_base, normalize_board_path};

pub const REGISTRY_FILE_NAME: &str = "boards.json";

/// 목록 항목. 누락·null 필드는 Go `json.Unmarshal` 처럼 빈 문자열로 받는다.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct RegistryEntry {
    /// 정규화한 프로젝트 디렉터리 절대 경로(.agora 의 상위)
    #[serde(default, deserialize_with = "null_as_default")]
    pub path: String,
    /// 경로의 마지막 요소(go_base)
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    /// RFC3339
    #[serde(default, deserialize_with = "null_as_default")]
    pub added: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Registry {
    #[serde(default, deserialize_with = "entries_or_empty")]
    pub boards: Vec<RegistryEntry>,
}

fn null_as_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// `"boards": null` 은 빈 목록, 목록 안의 null 항목은 빈 항목으로 받는다(Go 와 같다).
fn entries_or_empty<'de, D>(d: D) -> Result<Vec<RegistryEntry>, D::Error>
where
    D: Deserializer<'de>,
{
    let v = Option::<Vec<Option<RegistryEntry>>>::deserialize(d)?.unwrap_or_default();
    Ok(v.into_iter().map(Option::unwrap_or_default).collect())
}

/// 게시판 목록을 읽는다. 파일이 없으면 빈 목록이며, 같은 ID 의 항목은 먼저 나온 것 하나로 합친다.
pub fn load_registry(config_dir: &Path) -> io::Result<Registry> {
    let path = config_dir.join(REGISTRY_FILE_NAME);
    let data = match read_retry(&path) {
        Ok(d) => d,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Registry::default()),
        Err(e) => return Err(e),
    };
    // JSON null 은 Go 처럼 빈 목록으로 받는다.
    let parsed: Option<Registry> = serde_json::from_slice(&data).map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("게시판 목록 파일이 손상되었습니다({}): {e}", path.display()),
        )
    })?;
    let mut r = parsed.unwrap_or_default();
    r.boards = dedupe_entries(r.boards);
    Ok(r)
}

/// 같은 게시판 ID 를 가진 항목(대소문자만 다른 경로 등)을 먼저 나온 항목 하나로 합친다.
/// ID 는 entry_id 로만 계산하므로 파일 시스템에 접근하지 않는다.
pub fn dedupe_entries(v: Vec<RegistryEntry>) -> Vec<RegistryEntry> {
    let mut seen = std::collections::HashSet::with_capacity(v.len());
    let mut out = Vec::with_capacity(v.len());
    for e in v {
        if seen.insert(entry_id(&e.path)) {
            out.push(e);
        }
    }
    out
}

/// 게시판 목록을 저장한다. 설정 디렉터리가 없으면 만든다.
pub fn save_registry(config_dir: &Path, r: &Registry) -> io::Result<()> {
    ensure_config_dir(config_dir)?;
    let data = serde_json::to_vec_pretty(r).map_err(io::Error::other)?;
    write_atomic(&config_dir.join(REGISTRY_FILE_NAME), &data)
}

/// 게시판을 목록에 넣는다. 같은 ID 의 항목이 이미 있으면 그 항목과 false 를 돌려준다.
pub fn register_board(config_dir: &Path, path: &Path) -> io::Result<(RegistryEntry, bool)> {
    let norm = normalize_board_path(path)?.to_string_lossy().into_owned();
    let mut r = load_registry(config_dir)?;
    let id = entry_id(&norm);
    if let Some(e) = r.boards.iter().find(|e| entry_id(&e.path) == id) {
        return Ok((e.clone(), false));
    }
    let e = RegistryEntry {
        name: go_base(&norm),
        path: norm,
        added: now_rfc3339(),
    };
    r.boards.push(e.clone());
    save_registry(config_dir, &r)?;
    Ok((e, true))
}

/// 목록에서 게시판을 뺀다. .agora 는 건드리지 않는다. 뺐으면 true.
pub fn unregister_board(config_dir: &Path, id: &str) -> io::Result<bool> {
    let mut r = load_registry(config_dir)?;
    let before = r.boards.len();
    r.boards.retain(|e| entry_id(&e.path) != id);
    if r.boards.len() == before {
        return Ok(false);
    }
    save_registry(config_dir, &r)?;
    Ok(true)
}

/// ID 로 목록에서 게시판을 찾는다.
pub fn find_board(config_dir: &Path, id: &str) -> io::Result<Option<RegistryEntry>> {
    let r = load_registry(config_dir)?;
    Ok(r.boards.into_iter().find(|e| entry_id(&e.path) == id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// 임시 설정 디렉터리(아직 만들어지지 않은 하위 경로)와 임시 프로젝트 디렉터리 하나.
    struct Fixture {
        _tmp: tempfile::TempDir,
        config: PathBuf,
        root: PathBuf,
    }

    fn fixture() -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        Fixture {
            config: root.join("config").join("agora"),
            root,
            _tmp: tmp,
        }
    }

    impl Fixture {
        fn project(&self, name: &str) -> PathBuf {
            let p = self.root.join(name);
            std::fs::create_dir_all(p.join(".agora")).unwrap();
            p
        }
    }

    #[test]
    fn load_missing_file_is_empty() {
        let f = fixture();
        let r = load_registry(&f.config).unwrap();
        assert!(r.boards.is_empty());
    }

    #[test]
    fn register_new_board_then_existing() {
        let f = fixture();
        let proj = f.project("proj");
        let (e, added) = register_board(&f.config, &proj).unwrap();
        assert!(added);
        assert_eq!(e.name, "proj");
        assert!(!e.added.is_empty());
        assert_eq!(
            e.path,
            normalize_board_path(&proj).unwrap().to_string_lossy()
        );

        // 같은 경로·.agora 경로로 다시 등록하면 기존 항목이고 목록은 늘지 않는다.
        for p in [proj.clone(), proj.join(".agora"), proj.join(".AGORA")] {
            let (again, added) = register_board(&f.config, &p).unwrap();
            assert!(!added, "{}", p.display());
            assert_eq!(again, e);
        }
        assert_eq!(load_registry(&f.config).unwrap().boards, vec![e]);
    }

    #[test]
    fn register_creates_config_dir_and_writes_pretty_json() {
        let f = fixture();
        let proj = f.project("proj");
        assert!(!f.config.exists());
        register_board(&f.config, &proj).unwrap();
        let text = std::fs::read_to_string(f.config.join(REGISTRY_FILE_NAME)).unwrap();
        assert!(
            text.starts_with("{\n  \"boards\": [\n    {\n      \"path\": "),
            "{text}"
        );
        assert!(!text.ends_with('\n'));
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        let b = &v["boards"][0];
        assert!(b["path"].is_string() && b["name"].is_string() && b["added"].is_string());
    }

    #[test]
    fn register_case_only_difference_is_same_board() {
        let f = fixture();
        let proj = f.project("MixedCase");
        let (e, added) = register_board(&f.config, &proj).unwrap();
        assert!(added);
        let upper = PathBuf::from(proj.to_string_lossy().to_uppercase());
        let (again, added) = register_board(&f.config, &upper).unwrap();
        assert!(!added);
        assert_eq!(again, e);
        assert_eq!(load_registry(&f.config).unwrap().boards.len(), 1);
    }

    #[test]
    fn register_two_boards_keeps_order_and_unregister_one() {
        let f = fixture();
        let a = f.project("a");
        let b = f.project("b");
        let (ea, _) = register_board(&f.config, &a).unwrap();
        let (eb, _) = register_board(&f.config, &b).unwrap();
        let names: Vec<String> = load_registry(&f.config)
            .unwrap()
            .boards
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, ["a", "b"]);

        assert!(unregister_board(&f.config, &entry_id(&ea.path)).unwrap());
        let left = load_registry(&f.config).unwrap().boards;
        assert_eq!(left, vec![eb.clone()]);
        // 이미 뺀 ID 와 모르는 ID 는 false 이고 목록은 그대로다.
        assert!(!unregister_board(&f.config, &entry_id(&ea.path)).unwrap());
        assert!(!unregister_board(&f.config, "000000000000").unwrap());
        assert_eq!(load_registry(&f.config).unwrap().boards, vec![eb]);
        // .agora 디렉터리는 지우지 않는다.
        assert!(a.join(".agora").is_dir());
    }

    #[test]
    fn find_board_by_entry_id() {
        let f = fixture();
        let proj = f.project("proj");
        assert_eq!(find_board(&f.config, "abc").unwrap(), None);
        let (e, _) = register_board(&f.config, &proj).unwrap();
        let id = entry_id(&e.path);
        assert_eq!(find_board(&f.config, &id).unwrap(), Some(e.clone()));
        assert_eq!(
            find_board(
                &f.config,
                &crate::core::paths::board_id(&proj.to_string_lossy())
            )
            .unwrap(),
            Some(e)
        );
        assert_eq!(find_board(&f.config, "000000000000").unwrap(), None);
    }

    #[test]
    fn dedupe_keeps_first_of_same_id() {
        let sep = std::path::MAIN_SEPARATOR;
        let base = std::env::temp_dir().to_string_lossy().into_owned();
        let p1 = format!("{base}{sep}Proj");
        let mk = |path: &str, added: &str| RegistryEntry {
            path: path.to_string(),
            name: "Proj".to_string(),
            added: added.to_string(),
        };
        let v = vec![
            mk(&p1, "1"),
            mk(&p1.to_uppercase(), "2"),
            mk(&format!("{p1}{sep}.agora"), "3"),
            mk(&format!("{base}{sep}Other"), "4"),
        ];
        let out = dedupe_entries(v);
        let added: Vec<&str> = out.iter().map(|e| e.added.as_str()).collect();
        assert_eq!(added, ["1", "4"]);
    }

    #[test]
    fn load_dedupes_saved_duplicates() {
        let f = fixture();
        let p = format!("{}{}Proj", f.root.display(), std::path::MAIN_SEPARATOR);
        let r = Registry {
            boards: vec![
                RegistryEntry {
                    path: p.clone(),
                    name: "Proj".into(),
                    added: "2026-01-01T00:00:00Z".into(),
                },
                RegistryEntry {
                    path: p.to_uppercase(),
                    name: "PROJ".into(),
                    added: "2026-01-02T00:00:00Z".into(),
                },
            ],
        };
        save_registry(&f.config, &r).unwrap();
        let got = load_registry(&f.config).unwrap();
        assert_eq!(got.boards.len(), 1);
        assert_eq!(got.boards[0].path, p);
    }

    #[test]
    fn corrupted_file_reports_path() {
        let f = fixture();
        std::fs::create_dir_all(&f.config).unwrap();
        let path = f.config.join(REGISTRY_FILE_NAME);
        std::fs::write(&path, "{ 이건 JSON 이 아니다").unwrap();
        let err = load_registry(&f.config).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        let msg = err.to_string();
        assert!(
            msg.starts_with(&format!(
                "게시판 목록 파일이 손상되었습니다({}): ",
                path.display()
            )),
            "{msg}"
        );
        // 읽기 전용인 find·register 도 같은 오류로 멈춘다.
        assert!(find_board(&f.config, "x").is_err());
        assert!(register_board(&f.config, &f.project("p")).is_err());
        assert!(unregister_board(&f.config, "x").is_err());
    }

    #[test]
    fn null_boards_and_null_document_are_empty() {
        let f = fixture();
        std::fs::create_dir_all(&f.config).unwrap();
        let path = f.config.join(REGISTRY_FILE_NAME);
        for text in ["{\"boards\": null}", "{}", "null", "{\"boards\": []}"] {
            std::fs::write(&path, text).unwrap();
            let r = load_registry(&f.config).unwrap();
            assert!(r.boards.is_empty(), "{text}");
        }
    }

    #[test]
    fn null_and_missing_entry_fields_are_empty_strings() {
        let f = fixture();
        std::fs::create_dir_all(&f.config).unwrap();
        let path = f.config.join(REGISTRY_FILE_NAME);
        std::fs::write(
            &path,
            "{\"boards\": [{\"path\": \"/x/y\", \"name\": null}, null, {\"extra\": 1}]}",
        )
        .unwrap();
        let r = load_registry(&f.config).unwrap();
        // 빈 경로 항목 두 개는 같은 ID 라 하나로 합쳐진다.
        assert_eq!(r.boards.len(), 2);
        assert_eq!(r.boards[0].path, "/x/y");
        assert_eq!(r.boards[0].name, "");
        assert_eq!(r.boards[0].added, "");
        assert_eq!(r.boards[1], RegistryEntry::default());
    }

    #[test]
    fn save_empty_registry_writes_empty_array() {
        let f = fixture();
        save_registry(&f.config, &Registry::default()).unwrap();
        let text = std::fs::read_to_string(f.config.join(REGISTRY_FILE_NAME)).unwrap();
        assert_eq!(text, "{\n  \"boards\": []\n}");
    }

    /// 목록 항목 경로는 이미 정규화되어 있으므로 읽기·찾기·빼기는 파일 시스템 확인 없이 문자열로만 ID 를 계산한다.
    #[test]
    fn entries_with_missing_paths_are_found_without_touching_disk() {
        let f = fixture();
        let missing = f.root.join("unreachable-share").join("proj");
        let entry = RegistryEntry {
            path: missing.to_string_lossy().into_owned(),
            name: "proj".into(),
            added: "2026-01-01T00:00:00Z".into(),
        };
        save_registry(
            &f.config,
            &Registry {
                boards: vec![entry.clone()],
            },
        )
        .unwrap();
        let id = entry_id(&entry.path);
        assert_eq!(find_board(&f.config, &id).unwrap(), Some(entry));
        assert!(unregister_board(&f.config, &id).unwrap());
        assert!(load_registry(&f.config).unwrap().boards.is_empty());
    }

    #[test]
    fn entry_id_of_stored_path_matches_board_id_of_input() {
        let f = fixture();
        let proj = f.project("proj");
        let (e, _) = register_board(&f.config, &proj).unwrap();
        assert_eq!(
            entry_id(&e.path),
            crate::core::paths::board_id(&proj.to_string_lossy())
        );
    }
}
