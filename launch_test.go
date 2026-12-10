package main

import (
	"bytes"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// 더블클릭으로 실행되면 같은 폴더의 데스크톱 앱을 띄우고, 앱이 없거나 띄우지 못하면 안내를 보여 준 뒤 Enter 를 기다린다.
func TestHandleDoubleClick(t *testing.T) {
	defer func() { stdout = os.Stdout }()
	dir := t.TempDir()
	exe := filepath.Join(dir, "agora.exe")

	// 앱이 없으면 명령줄 도구라는 안내와 앱 이름, 찾아본 폴더를 보여 주고 Enter 를 기다린다.
	var out bytes.Buffer
	stdout = &out
	started := ""
	start := func(p string) error { started = p; return nil }
	in := strings.NewReader("\n")
	if code := handleDoubleClick(exe, start, in); code != 0 {
		t.Fatalf("앱이 없을 때 종료 코드: %d", code)
	}
	if started != "" {
		t.Fatalf("앱이 없는데 실행을 시도함: %s", started)
	}
	mustContain(t, "앱 없음 안내", out.String(), "명령줄 도구", desktopAppName, dir, "Enter 키를 누르면 창이 닫힙니다.")
	if in.Len() != 0 {
		t.Fatal("Enter 를 읽지 않고 끝남(창이 바로 닫힘)")
	}

	// 같은 폴더에 앱이 있으면 그 경로로 띄우고, 아무것도 출력하지 않고 바로 끝낸다.
	app := filepath.Join(dir, desktopAppName)
	if err := os.WriteFile(app, []byte("x"), 0o755); err != nil {
		t.Fatal(err)
	}
	out.Reset()
	in = strings.NewReader("\n")
	if code := handleDoubleClick(exe, start, in); code != 0 || started != app {
		t.Fatalf("앱 실행: code=%d started=%q", code, started)
	}
	if out.Len() != 0 || in.Len() == 0 {
		t.Fatalf("앱을 띄웠으면 출력하거나 기다리지 않아야 함: %q", out.String())
	}

	// 띄우지 못하면 앱 경로를 알려 주고 Enter 를 기다린다.
	out.Reset()
	in = strings.NewReader("\n")
	fail := func(string) error { return errors.New("access denied") }
	if code := handleDoubleClick(exe, fail, in); code != 1 {
		t.Fatalf("실행 실패 종료 코드: %d", code)
	}
	mustContain(t, "실행 실패 안내", out.String(), "데스크톱 앱을 열지 못했습니다: "+app, "Enter 키를 누르면 창이 닫힙니다.")
	mustNotContain(t, "실행 실패 안내", out.String(), "access denied")

	// 같은 이름의 폴더는 앱으로 보지 않는다.
	if err := os.Remove(app); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(app, 0o755); err != nil {
		t.Fatal(err)
	}
	started = ""
	handleDoubleClick(exe, start, strings.NewReader("\n"))
	if started != "" {
		t.Fatal("폴더를 앱으로 실행하려 함")
	}
}
