package main

import (
	"errors"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"syscall"
	"testing"
	"time"
)

// mapView 는 다른 프로그램(Git·편집기 등)이 파일 전체를 메모리 매핑해 둔 상황을 흉내 낸다.
// 돌려준 함수로 매핑을 풀며, 여러 번 불러도 된다.
func mapView(t *testing.T, path string) func() {
	t.Helper()
	p, _ := syscall.UTF16PtrFromString(path)
	share := uint32(syscall.FILE_SHARE_READ | syscall.FILE_SHARE_WRITE | syscall.FILE_SHARE_DELETE)
	h, err := syscall.CreateFile(p, syscall.GENERIC_READ, share, nil, syscall.OPEN_EXISTING, syscall.FILE_ATTRIBUTE_NORMAL, 0)
	if err != nil {
		t.Fatal(err)
	}
	m, err := syscall.CreateFileMapping(h, nil, syscall.PAGE_READONLY, 0, 0, nil)
	if err != nil {
		syscall.CloseHandle(h)
		t.Fatal(err)
	}
	v, err := syscall.MapViewOfFile(m, syscall.FILE_MAP_READ, 0, 0, 0)
	if err != nil {
		syscall.CloseHandle(m)
		syscall.CloseHandle(h)
		t.Fatal(err)
	}
	var once sync.Once
	unmap := func() {
		once.Do(func() {
			syscall.UnmapViewOfFile(v)
			syscall.CloseHandle(m)
			syscall.CloseHandle(h)
		})
	}
	t.Cleanup(unmap)
	return unmap
}

// 다른 프로그램이 지침 파일을 메모리 매핑해 두어도 init --agent-files 가 블록을 넣고 갱신할 수 있어야 하고,
// 길이를 줄일 수 없을 때는 원본을 건드리지 않은 채 실패해야 한다.
func TestUpsertBlockWhileFileIsMapped(t *testing.T) {
	p := filepath.Join(t.TempDir(), "CLAUDE.md")
	orig := "# 프로젝트\r\n\r\n기존 규칙\r\n"
	if err := os.WriteFile(p, []byte(orig), 0o644); err != nil {
		t.Fatal(err)
	}
	short := markerStart + "\n내용\n" + markerEnd
	long := markerStart + "\n더 긴 새 내용\n추가 줄\n" + markerEnd
	crlf := func(s string) string { return strings.ReplaceAll(s, "\n", "\r\n") }
	read := func() string {
		data, err := os.ReadFile(p)
		if err != nil {
			t.Fatal(err)
		}
		return string(data)
	}

	unmap := mapView(t, p)
	if err := os.WriteFile(p, []byte(orig), 0o644); !errors.Is(err, errUserMappedFile) {
		t.Fatalf("매핑된 파일을 O_TRUNC 로 열면 ERROR_USER_MAPPED_FILE 이어야 재현이 맞음: %v", err)
	}
	if st, err := upsertBlock(p, short); err != nil || st != "추가" {
		t.Fatalf("매핑 중 추가: %s %v", st, err)
	}
	unmap()
	if got, want := read(), orig+"\r\n"+crlf(short)+"\r\n"; got != want {
		t.Fatalf("추가 결과: %q (기대 %q)", got, want)
	}

	unmap = mapView(t, p)
	if st, err := upsertBlock(p, long); err != nil || st != "갱신" {
		t.Fatalf("매핑 중 늘어나는 갱신: %s %v", st, err)
	}
	unmap()
	if got, want := read(), orig+"\r\n"+crlf(long)+"\r\n"; got != want {
		t.Fatalf("늘어나는 갱신 결과: %q (기대 %q)", got, want)
	}

	// 매핑이 풀리지 않으면 줄이는 갱신은 원본을 보존한 채 실패하고, 할 일을 알려 준다.
	unmap = mapView(t, p)
	before := read()
	if _, err := upsertBlock(p, short); err == nil || !isFileLockErr(err) || !strings.Contains(err.Error(), "다른 프로그램") {
		t.Fatalf("매핑이 계속되면 줄이는 갱신은 안내와 함께 실패해야 함: %v", err)
	}
	if got := read(); got != before {
		t.Fatalf("실패했는데 원본이 바뀜: %q", got)
	}

	// 매핑이 곧 풀리면 다시 시도해 성공한다.
	go func() {
		time.Sleep(200 * time.Millisecond)
		unmap()
	}()
	if st, err := upsertBlock(p, short); err != nil || st != "갱신" {
		t.Fatalf("매핑이 풀린 뒤 줄이는 갱신: %s %v", st, err)
	}
	if got, want := read(), orig+"\r\n"+crlf(short)+"\r\n"; got != want {
		t.Fatalf("줄이는 갱신 결과: %q (기대 %q)", got, want)
	}
}
