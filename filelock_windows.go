package main

import (
	"errors"
	"syscall"
)

// 다른 프로그램이 파일을 붙잡고 있을 때 Windows 가 돌려주는 오류 코드
const (
	errSharingViolation = syscall.Errno(32)   // ERROR_SHARING_VIOLATION: 공유 모드가 맞지 않게 열려 있음
	errLockViolation    = syscall.Errno(33)   // ERROR_LOCK_VIOLATION: 파일 영역이 잠겨 있음
	errUserMappedFile   = syscall.Errno(1224) // ERROR_USER_MAPPED_FILE: 메모리 매핑된 파일의 길이를 줄이려 함
)

// isFileLockErr 는 다른 프로그램이 파일을 사용 중이어서 생긴 실패인지 알려 준다.
func isFileLockErr(err error) bool {
	return errors.Is(err, errSharingViolation) || errors.Is(err, errLockViolation) || errors.Is(err, errUserMappedFile)
}
