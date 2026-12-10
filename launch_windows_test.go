//go:build windows

package main

import (
	"os"
	"testing"
)

// NUL 장치와 파이프는 문자 장치이거나 콘솔처럼 보일 수 있지만 콘솔이 아니다. 이런 입출력으로 실행되면 더블클릭으로 보지 않는다.
func TestIsConsoleRejectsNulAndPipe(t *testing.T) {
	nul, err := os.Open(os.DevNull)
	if err != nil {
		t.Fatal(err)
	}
	defer nul.Close()
	if isConsole(nul) {
		t.Fatal("NUL 장치를 콘솔로 판정함")
	}
	r, w, err := os.Pipe()
	if err != nil {
		t.Fatal(err)
	}
	defer r.Close()
	defer w.Close()
	if isConsole(r) || isConsole(w) {
		t.Fatal("파이프를 콘솔로 판정함")
	}
	// go test 는 테스트 실행 파일을 직접 띄우므로 부모가 탐색기일 수 없다.
	if launchedFromExplorer() {
		t.Fatal("go test 실행을 더블클릭으로 판정함")
	}
	if parentExeName() == "" {
		t.Fatal("부모 프로세스 이름을 읽지 못함")
	}
}
