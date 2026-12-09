package main

import (
	"fmt"
	"os"
	"testing"
)

// TestMain 은 모든 테스트가 실제 사용자 설정 디렉터리(게시판 목록·서명 키)를 건드리지 않게 임시 디렉터리를 쓴다.
func TestMain(m *testing.M) {
	dir, err := os.MkdirTemp("", "agora-config-test-")
	if err != nil {
		fmt.Fprintln(os.Stderr, "임시 설정 디렉터리를 만들지 못했습니다:", err)
		os.Exit(1)
	}
	configDirFlag = dir
	code := m.Run()
	os.RemoveAll(dir)
	os.Exit(code)
}
