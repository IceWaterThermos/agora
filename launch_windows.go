//go:build windows

package main

import (
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"syscall"
	"unsafe"
)

var procGetConsoleProcessList = syscall.NewLazyDLL("kernel32.dll").NewProc("GetConsoleProcessList")

// launchedFromExplorer 는 탐색기에서 더블클릭해(또는 바로 가기·Win+R 로) 실행됐는지 알려 준다. 세 가지를 모두 본다.
//   - 표준 입력과 표준 출력이 콘솔이다. AI 도구가 출력을 받아 가는 파이프, NUL 로 돌린 입출력은 콘솔이 아니다.
//   - 콘솔에 붙은 프로세스가 이 프로세스 하나뿐이다. 터미널에서 실행하면 셸이 같은 콘솔에 붙어 있다.
//   - 부모 프로세스가 탐색기다. 다른 프로그램이 의사 콘솔(ConPTY)에 셸 없이 바로 띄운 경우도 위 두 조건을
//     만족하므로, 이 조건이 없으면 그 프로그램 대신 앱을 띄우거나 Enter 를 기다리며 멈추게 된다.
func launchedFromExplorer() bool {
	if !isConsole(os.Stdin) || !isConsole(os.Stdout) {
		return false
	}
	if procGetConsoleProcessList.Find() != nil {
		return false
	}
	var ids [2]uint32
	n, _, _ := procGetConsoleProcessList.Call(uintptr(unsafe.Pointer(&ids[0])), uintptr(len(ids)))
	if n != 1 {
		return false
	}
	return strings.EqualFold(parentExeName(), "explorer.exe")
}

// isConsole 은 f 가 콘솔 입출력인지 알려 준다. NUL 장치도 문자 장치라 파일 종류로는 구별할 수 없어 콘솔 모드를 읽어 본다.
func isConsole(f *os.File) bool {
	var mode uint32
	return syscall.GetConsoleMode(syscall.Handle(f.Fd()), &mode) == nil
}

// parentExeName 은 이 프로세스를 띄운 프로세스의 실행 파일 이름이다. 알 수 없으면 빈 문자열이다.
func parentExeName() string {
	snap, err := syscall.CreateToolhelp32Snapshot(syscall.TH32CS_SNAPPROCESS, 0)
	if err != nil {
		return ""
	}
	defer syscall.CloseHandle(snap)
	names := map[uint32]string{}
	self, parent := uint32(os.Getpid()), uint32(0)
	var e syscall.ProcessEntry32
	e.Size = uint32(unsafe.Sizeof(e))
	for err = syscall.Process32First(snap, &e); err == nil; err = syscall.Process32Next(snap, &e) {
		names[e.ProcessID] = syscall.UTF16ToString(e.ExeFile[:])
		if e.ProcessID == self {
			parent = e.ParentProcessID
		}
	}
	if parent == 0 {
		return ""
	}
	return names[parent]
}

// startDetached 는 데스크톱 앱을 이 콘솔과 떼어 띄운다. agora.exe 가 끝나 콘솔 창이 닫혀도 앱은 남는다.
func startDetached(path string) error {
	const detachedProcess = 0x00000008 // DETACHED_PROCESS: 부모 콘솔을 물려받지 않는다
	cmd := exec.Command(path)
	cmd.Dir = filepath.Dir(path)
	cmd.SysProcAttr = &syscall.SysProcAttr{CreationFlags: detachedProcess | syscall.CREATE_NEW_PROCESS_GROUP}
	if err := cmd.Start(); err != nil {
		return err
	}
	return cmd.Process.Release()
}
