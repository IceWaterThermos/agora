//go:build !windows

package main

import "errors"

// launchedFromExplorer 는 Windows 탐색기에서 더블클릭해 실행됐는지 알려 준다. 다른 OS에는 해당하지 않는다.
func launchedFromExplorer() bool { return false }

func startDetached(string) error {
	return errors.New("데스크톱 앱 실행은 Windows에서만 지원한다")
}
