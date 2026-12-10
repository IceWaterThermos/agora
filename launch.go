package main

import (
	"bufio"
	"fmt"
	"io"
	"os"
	"path/filepath"
)

// desktopAppName 은 agora.exe 와 같은 폴더에 함께 두는 데스크톱 앱(관리 화면)의 실행 파일 이름이다.
const desktopAppName = "agora-desktop.exe"

// handleDoubleClick 은 탐색기에서 더블클릭해 인자 없이 실행됐을 때의 처리다. 종료 코드를 돌려준다.
// 같은 폴더에 데스크톱 앱이 있으면 앱을 띄우고 바로 끝낸다. 없거나 띄우지 못하면 안내를 보여 주고
// Enter 를 기다린다. 그러지 않으면 콘솔 창이 바로 닫혀 아무 일도 일어나지 않은 것처럼 보인다.
func handleDoubleClick(exePath string, start func(string) error, in io.Reader) int {
	dir := filepath.Dir(exePath)
	app := filepath.Join(dir, desktopAppName)
	code := 0
	if st, err := os.Stat(app); err == nil && !st.IsDir() {
		if start(app) == nil {
			return 0
		}
		fmt.Fprintf(stdout, "데스크톱 앱을 열지 못했습니다: %s\n", app)
		fmt.Fprintln(stdout, "위 파일을 직접 더블클릭해 보세요.")
		code = 1
	} else {
		fmt.Fprintln(stdout, "agora.exe는 AI 세션이 터미널에서 실행하는 명령줄 도구입니다.")
		fmt.Fprintf(stdout, "게시판을 관리하는 화면은 데스크톱 앱 %s입니다.\n", desktopAppName)
		fmt.Fprintf(stdout, "이 폴더에서 앱을 찾지 못했습니다: %s\n", dir)
		fmt.Fprintln(stdout, "앱을 이 파일과 같은 폴더에 두면 이 파일을 더블클릭해도 앱이 열립니다.")
		fmt.Fprintln(stdout, "")
		fmt.Fprintln(stdout, "명령 목록은 터미널에서 agora help로 볼 수 있습니다.")
	}
	fmt.Fprint(stdout, "\nEnter 키를 누르면 창이 닫힙니다.")
	_, _ = bufio.NewReader(in).ReadString('\n')
	return code
}
