package main

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"path/filepath"
	"strings"
	"time"
)

// 게시판 목록(레지스트리)은 이 PC 에서 agora 앱이 관리하는 게시판의 경로 목록이다.
// 설정 디렉터리의 boards.json 에 있으며, 게시판 ID 는 경로에서 계산해 저장하지 않는다.

const registryFileName = "boards.json"

type RegistryEntry struct {
	Path  string `json:"path"`  // 정규화한 프로젝트 디렉터리 절대 경로(.agora 의 상위)
	Name  string `json:"name"`  // filepath.Base(Path)
	Added string `json:"added"` // RFC3339
}

type Registry struct {
	Boards []RegistryEntry `json:"boards"`
}

// evalSymlinks 는 normalizeBoardPath 가 쓰는 경로 펼치기 함수다. 파일 시스템에 접근하므로
// (연결할 수 없는 네트워크 경로는 수십 초가 걸린다) 사용자가 준 입력 경로에만 쓴다. 테스트가 호출을 관찰하려고 변수로 둔다.
var evalSymlinks = filepath.EvalSymlinks

// trimBoardDir 는 경로 끝이 .agora(대소문자 무시)면 상위 경로를 돌려준다. 문자열만 다루며 파일 시스템에 접근하지 않는다.
func trimBoardDir(p string) (string, bool) {
	if strings.EqualFold(filepath.Base(p), boardDirName) {
		return filepath.Dir(p), true
	}
	return p, false
}

// normalizeBoardPath 는 사용자가 준 프로젝트 디렉터리(또는 .agora 경로)를 절대 경로로 정리하고, 끝이 .agora 면 상위로 바꾼다.
// 경로가 있으면 심볼릭 링크·Windows 8.3 짧은 이름을 펼친 실제 경로를 쓰고(같은 디렉터리가 같은 게시판 ID 가 되도록),
// 펼치지 못하면(없는 경로 등) 절대 경로 그대로 쓴다. .agora 판정은 대소문자를 구분하지 않으며,
// 8.3 이름(AGORA~1)처럼 펼친 뒤에야 드러나는 .agora 도 상위로 바꾼다.
// 파일 시스템에 접근하므로 이미 정규화되어 저장된 목록 항목에는 쓰지 않는다(entryID 를 쓴다).
func normalizeBoardPath(p string) (string, error) {
	abs, err := filepath.Abs(p)
	if err != nil {
		return "", err
	}
	abs, trimmed := trimBoardDir(filepath.Clean(abs))
	if real, err := evalSymlinks(abs); err == nil {
		abs = filepath.Clean(real)
		if !trimmed {
			abs, _ = trimBoardDir(abs)
		}
	}
	return abs, nil
}

// entryID 는 경로에서 계산하는 12자 hex 게시판 ID 다. 절대 경로로 정리하고 끝의 .agora 를 떼어 소문자로 바꾼 경로의
// sha256 앞 6바이트이며, 대소문자만 다른 경로나 끝에 .agora 가 붙은 경로는 같은 ID 가 된다.
// 파일 시스템에 접근하지 않으므로 목록 항목마다 불러도 된다.
// 목록 항목은 저장할 때 이미 normalizeBoardPath 를 거친 경로이므로 entryID(저장 경로) == boardID(원래 입력) 이다.
func entryID(path string) string {
	p := path
	if abs, err := filepath.Abs(path); err == nil {
		p, _ = trimBoardDir(filepath.Clean(abs))
	}
	sum := sha256.Sum256([]byte(strings.ToLower(p)))
	return hex.EncodeToString(sum[:6])
}

// boardID 는 사용자가 준 경로의 게시판 ID 다. 경로를 normalizeBoardPath 로 펼친 뒤 계산하므로
// 8.3 짧은 경로·심볼릭 링크·긴 경로가 같은 ID 가 된다. 파일 시스템에 접근하므로 목록 항목에는 entryID 를 쓴다.
func boardID(path string) string {
	p, err := normalizeBoardPath(path)
	if err != nil {
		p = path
	}
	return entryID(p)
}

func registryPath() (string, error) {
	dir, err := agoraConfigDir()
	if err != nil {
		return "", err
	}
	return filepath.Join(dir, registryFileName), nil
}

// loadRegistry 는 게시판 목록을 읽는다. 파일이 없으면 빈 목록이다.
func loadRegistry() (*Registry, error) {
	path, err := registryPath()
	if err != nil {
		return nil, err
	}
	data, err := readRetry(path)
	if errors.Is(err, fs.ErrNotExist) {
		return &Registry{Boards: []RegistryEntry{}}, nil
	}
	if err != nil {
		return nil, err
	}
	var r Registry
	if err := json.Unmarshal(data, &r); err != nil {
		return nil, fmt.Errorf("게시판 목록 파일이 손상되었습니다(%s): %w", path, err)
	}
	if r.Boards == nil {
		r.Boards = []RegistryEntry{}
	}
	r.Boards = dedupeEntries(r.Boards)
	return &r, nil
}

// dedupeEntries 는 같은 게시판 ID 를 가진 항목(대소문자만 다른 경로 등)을 먼저 나온 항목 하나로 합친다.
// ID 는 entryID 로만 계산하므로 파일 시스템에 접근하지 않는다.
func dedupeEntries(in []RegistryEntry) []RegistryEntry {
	seen := make(map[string]bool, len(in))
	out := make([]RegistryEntry, 0, len(in))
	for _, e := range in {
		id := entryID(e.Path)
		if seen[id] {
			continue
		}
		seen[id] = true
		out = append(out, e)
	}
	return out
}

func saveRegistry(r *Registry) error {
	dir, err := ensureConfigDir()
	if err != nil {
		return err
	}
	if r.Boards == nil {
		r.Boards = []RegistryEntry{}
	}
	data, err := json.MarshalIndent(r, "", "  ")
	if err != nil {
		return err
	}
	return writeAtomic(filepath.Join(dir, registryFileName), data)
}

// registerBoard 는 게시판을 목록에 넣는다. 같은 ID 의 항목이 이미 있으면 그 항목과 false 를 돌려준다.
func registerBoard(path string) (RegistryEntry, bool, error) {
	norm, err := normalizeBoardPath(path)
	if err != nil {
		return RegistryEntry{}, false, err
	}
	r, err := loadRegistry()
	if err != nil {
		return RegistryEntry{}, false, err
	}
	id := entryID(norm)
	for _, e := range r.Boards {
		if entryID(e.Path) == id {
			return e, false, nil
		}
	}
	e := RegistryEntry{Path: norm, Name: filepath.Base(norm), Added: time.Now().Format(time.RFC3339)}
	r.Boards = append(r.Boards, e)
	if err := saveRegistry(r); err != nil {
		return RegistryEntry{}, false, err
	}
	return e, true, nil
}

// unregisterBoard 는 목록에서 게시판을 뺀다. .agora 는 건드리지 않는다. 뺐으면 true.
func unregisterBoard(id string) (bool, error) {
	r, err := loadRegistry()
	if err != nil {
		return false, err
	}
	kept := make([]RegistryEntry, 0, len(r.Boards))
	for _, e := range r.Boards {
		if entryID(e.Path) != id {
			kept = append(kept, e)
		}
	}
	if len(kept) == len(r.Boards) {
		return false, nil
	}
	r.Boards = kept
	return true, saveRegistry(r)
}

func findBoard(id string) (RegistryEntry, bool, error) {
	r, err := loadRegistry()
	if err != nil {
		return RegistryEntry{}, false, err
	}
	for _, e := range r.Boards {
		if entryID(e.Path) == id {
			return e, true, nil
		}
	}
	return RegistryEntry{}, false, nil
}
