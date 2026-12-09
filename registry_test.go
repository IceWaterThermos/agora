package main

import (
	"path/filepath"
	"strings"
	"sync"
	"testing"
)

// recordEvalSymlinks 는 evalSymlinks 호출 경로를 기록하게 바꾸고, 기록을 돌려주는 함수를 반환한다.
func recordEvalSymlinks(t *testing.T) func() []string {
	t.Helper()
	var mu sync.Mutex
	var calls []string
	orig := evalSymlinks
	evalSymlinks = func(p string) (string, error) {
		mu.Lock()
		calls = append(calls, p)
		mu.Unlock()
		return orig(p)
	}
	t.Cleanup(func() { evalSymlinks = orig })
	return func() []string {
		mu.Lock()
		defer mu.Unlock()
		return append([]string(nil), calls...)
	}
}

// 목록 항목은 이미 정규화된 경로이므로 찾기·등록·해제·읽기에서 항목 경로를 파일 시스템으로 펼치지 않는다.
// (연결할 수 없는 네트워크 경로가 목록에 있으면 모든 요청이 수십 초 걸리는 문제를 막는다.)
func TestRegistryDoesNotResolveEntryPaths(t *testing.T) {
	useConfigDir(t)
	captureStderr(t)
	proj := t.TempDir()
	if _, err := initBoard(proj, InitOptions{}); err != nil {
		t.Fatal(err)
	}
	e, _, err := registerBoard(proj)
	if err != nil {
		t.Fatal(err)
	}
	// 다른 항목: 존재하지 않는 경로(연결할 수 없는 공유 폴더를 대신한다).
	missing := filepath.Join(t.TempDir(), "unreachable-share", "proj")
	r, err := loadRegistry()
	if err != nil {
		t.Fatal(err)
	}
	r.Boards = append(r.Boards, RegistryEntry{Path: missing, Name: filepath.Base(missing), Added: "2026-01-01T00:00:00Z"})
	if err := saveRegistry(r); err != nil {
		t.Fatal(err)
	}

	calls := recordEvalSymlinks(t)

	if r, err := loadRegistry(); err != nil || len(r.Boards) != 2 {
		t.Fatalf("loadRegistry: %+v %v", r, err)
	}
	if got, found, err := findBoard(entryID(e.Path)); err != nil || !found || got.Path != e.Path {
		t.Fatalf("findBoard: %+v %v %v", got, found, err)
	}
	if got, found, err := findBoard(entryID(missing)); err != nil || !found || got.Path != missing {
		t.Fatalf("없는 경로 항목도 찾아져야 함: %+v %v %v", got, found, err)
	}
	// 웹 목록 응답의 ID 도 항목 경로를 펼치지 않고 계산한다(없는 경로 항목은 폴더 확인 뒤 바로 돌아온다).
	if sum := (&webServer{}).summary(RegistryEntry{Path: missing, Name: filepath.Base(missing)}); sum.ID != entryID(missing) {
		t.Fatalf("summary ID 가 entryID 와 다름: %s", sum.ID)
	}
	if n := len(calls()); n != 0 {
		t.Fatalf("loadRegistry·findBoard·summary 는 경로를 펼치면 안 됨: %v", calls())
	}

	// 등록은 입력 경로 하나만 펼친다. 기존 항목 경로는 펼치지 않는다.
	other := t.TempDir()
	if _, added, err := registerBoard(other); err != nil || !added {
		t.Fatalf("registerBoard: %v %v", added, err)
	}
	got := calls()
	if len(got) != 1 || !strings.EqualFold(got[0], other) {
		t.Fatalf("registerBoard 는 입력 경로만 펼쳐야 함(입력 %s): %v", other, got)
	}
	for _, p := range got {
		if strings.EqualFold(p, missing) || strings.EqualFold(p, e.Path) {
			t.Errorf("기존 항목 경로를 펼쳤음: %s", p)
		}
	}

	if ok, err := unregisterBoard(entryID(missing)); err != nil || !ok {
		t.Fatalf("unregisterBoard: %v %v", ok, err)
	}
	if n := len(calls()); n != 1 {
		t.Errorf("unregisterBoard 는 경로를 펼치면 안 됨: %v", calls())
	}
}

// 저장 경로의 entryID 는 원래 입력의 boardID 와 같다.
func TestEntryIDMatchesBoardIDOfInput(t *testing.T) {
	useConfigDir(t)
	captureStderr(t)
	proj := t.TempDir()
	if _, err := initBoard(proj, InitOptions{}); err != nil {
		t.Fatal(err)
	}
	e, _, err := registerBoard(proj)
	if err != nil {
		t.Fatal(err)
	}
	if entryID(e.Path) != boardID(proj) {
		t.Errorf("entryID(저장 경로)=%s boardID(입력)=%s", entryID(e.Path), boardID(proj))
	}
}

// .agora 접미는 대소문자와 상관없이 떼며, 경로가 없어도 같다.
func TestBoardDirSuffixIsCaseInsensitive(t *testing.T) {
	useConfigDir(t)
	proj := t.TempDir()
	for _, base := range []string{proj, filepath.Join(proj, "no-such-dir")} {
		id := boardID(base)
		for _, suffix := range []string{".agora", ".AGORA", ".Agora"} {
			p := filepath.Join(base, suffix)
			if got := boardID(p); got != id {
				t.Errorf("boardID(%s)=%s, 기대 %s", p, got, id)
			}
			if got := entryID(p); got != entryID(base) {
				t.Errorf("entryID(%s)=%s, 기대 %s", p, got, entryID(base))
			}
			n, err := normalizeBoardPath(p)
			want, _ := normalizeBoardPath(base)
			if err != nil || n != want {
				t.Errorf("normalizeBoardPath(%s)=%q %v, 기대 %q", p, n, err, want)
			}
		}
	}
	if boardID(filepath.Join(proj, "x.agora")) == boardID(proj) {
		t.Error(".agora 로 끝나지만 이름이 다른 디렉터리는 상위와 같으면 안 됨")
	}
}
