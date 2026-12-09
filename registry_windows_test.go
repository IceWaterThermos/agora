package main

import (
	"path/filepath"
	"strings"
	"syscall"
	"testing"
	"unsafe"
)

// shortPath 는 Windows 8.3 짧은 경로를 돌려준다. 짧은 이름이 없는 볼륨이면 원래 경로와 같다.
func shortPath(t *testing.T, p string) string {
	t.Helper()
	proc := syscall.NewLazyDLL("kernel32.dll").NewProc("GetShortPathNameW")
	in, err := syscall.UTF16PtrFromString(p)
	if err != nil {
		t.Fatal(err)
	}
	buf := make([]uint16, syscall.MAX_PATH*2)
	n, _, callErr := proc.Call(uintptr(unsafe.Pointer(in)), uintptr(unsafe.Pointer(&buf[0])), uintptr(len(buf)))
	if n == 0 {
		t.Skipf("GetShortPathNameW 실패: %v", callErr)
	}
	return syscall.UTF16ToString(buf[:n])
}

func TestShortAndLongPathAreSameBoard(t *testing.T) {
	useConfigDir(t)
	captureStderr(t)
	// 8.3 이름이 생기도록 긴 이름의 디렉터리를 쓴다.
	proj := filepath.Join(t.TempDir(), "agora-long-directory-name")
	if _, err := initBoard(proj, InitOptions{}); err != nil {
		t.Fatal(err)
	}
	long, err := normalizeBoardPath(proj)
	if err != nil {
		t.Fatal(err)
	}
	short := shortPath(t, long)
	if strings.EqualFold(short, long) {
		t.Skip("이 볼륨은 8.3 짧은 이름을 만들지 않음")
	}
	if boardID(short) != boardID(long) {
		t.Fatalf("짧은 경로와 긴 경로의 게시판 ID 가 같아야 함: %s(%s) %s(%s)", boardID(short), short, boardID(long), long)
	}
	if n, _ := normalizeBoardPath(short); !strings.EqualFold(n, long) {
		t.Errorf("짧은 경로가 긴 경로로 펼쳐져야 함: %s → %s", short, n)
	}

	// 긴 경로로 등록한 게시판을 짧은 경로로 다시 등록해도 중복되지 않는다.
	if _, added, err := registerBoard(long); err != nil || !added {
		t.Fatalf("첫 등록: %v %v", added, err)
	}
	if _, added, err := registerBoard(short); err != nil || added {
		t.Fatalf("짧은 경로 등록은 기존 항목이어야 함: added=%v err=%v", added, err)
	}
	if r, _ := loadRegistry(); len(r.Boards) != 1 {
		t.Fatalf("한 항목이어야 함: %+v", r.Boards)
	}

	// 목록을 읽을 때는 경로를 펼치지 않고 문자열로만 비교하므로, 대소문자만 다른 항목을 먼저 나온 항목 하나로 합친다.
	saveRaw := &Registry{Boards: []RegistryEntry{
		{Path: long, Name: filepath.Base(long), Added: "2026-01-01T00:00:00Z"},
		{Path: strings.ToUpper(long), Name: filepath.Base(long), Added: "2026-01-02T00:00:00Z"},
	}}
	if err := saveRegistry(saveRaw); err != nil {
		t.Fatal(err)
	}
	r, err := loadRegistry()
	if err != nil || len(r.Boards) != 1 || r.Boards[0].Path != long {
		t.Fatalf("대소문자만 다른 항목은 먼저 나온 항목으로 합쳐져야 함: %+v %v", r, err)
	}
	if _, found, _ := findBoard(boardID(short)); !found {
		t.Error("짧은 경로로 만든 ID 로도 찾아져야 함")
	}
}

func TestShortAgoraDirNameIsSameBoard(t *testing.T) {
	useConfigDir(t)
	captureStderr(t)
	proj := filepath.Join(t.TempDir(), "agora-short-suffix-test")
	if _, err := initBoard(proj, InitOptions{}); err != nil {
		t.Fatal(err)
	}
	long, err := normalizeBoardPath(proj)
	if err != nil {
		t.Fatal(err)
	}
	shortRoot := shortPath(t, filepath.Join(long, boardDirName))
	if strings.EqualFold(filepath.Base(shortRoot), boardDirName) {
		t.Skip("이 볼륨은 .agora 의 8.3 짧은 이름을 만들지 않음")
	}
	if n, _ := normalizeBoardPath(shortRoot); !strings.EqualFold(n, long) {
		t.Errorf("8.3 이름의 .agora 경로는 프로젝트 디렉터리로 바뀌어야 함: %s → %s (기대 %s)", shortRoot, n, long)
	}
	if boardID(shortRoot) != boardID(long) {
		t.Errorf("8.3 이름의 .agora 경로는 프로젝트와 같은 ID 여야 함: %s %s", shortRoot, long)
	}
	if _, added, err := registerBoard(long); err != nil || !added {
		t.Fatalf("첫 등록: %v %v", added, err)
	}
	if _, added, err := registerBoard(shortRoot); err != nil || added {
		t.Errorf("8.3 이름의 .agora 경로로 다시 등록해도 중복되면 안 됨: added=%v err=%v", added, err)
	}
}
