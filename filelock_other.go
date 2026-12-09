//go:build !windows

package main

// isFileLockErr 는 다른 프로그램이 파일을 사용 중이어서 생긴 실패인지 알려 준다.
// Windows 가 아닌 운영체제는 다른 프로그램이 연 파일도 쓰고 자를 수 있으므로 해당 사항이 없다.
func isFileLockErr(error) bool { return false }
