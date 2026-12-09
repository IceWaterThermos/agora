package main

import (
	"os"
	"path/filepath"
)

// configDirFlag 는 --config-dir 로 준 설정 디렉터리다. 비어 있으면 os.UserConfigDir()/agora 를 쓴다.
// 게시판 목록(boards.json)·웹 접근 토큰·사용자 서명 키가 이 디렉터리에 놓인다. 테스트는 TestMain 에서 바꾼다.
var configDirFlag string

// agoraConfigDir 는 설정 디렉터리 경로를 돌려준다. 디렉터리를 만들지는 않는다.
func agoraConfigDir() (string, error) {
	if configDirFlag != "" {
		return filepath.Abs(configDirFlag)
	}
	base, err := os.UserConfigDir()
	if err != nil {
		return "", err
	}
	return filepath.Join(base, "agora"), nil
}

// ensureConfigDir 는 설정 디렉터리를 소유자만 접근하도록(0700) 만들고 경로를 돌려준다.
func ensureConfigDir() (string, error) {
	dir, err := agoraConfigDir()
	if err != nil {
		return "", err
	}
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return "", err
	}
	return dir, nil
}
