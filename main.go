package main

import (
	"errors"
	"fmt"
	"io"
	"os"
	"strconv"
	"strings"
)

// 테스트에서 출력을 가로챌 수 있게 표준 출력 대신 이 변수를 쓴다.
var (
	stdout io.Writer = os.Stdout
	stderr io.Writer = os.Stderr
)

const usage = `agora — 같은 작업 디렉터리의 AI 세션끼리 작업을 공유하고 서로 피드백하는 게시판

시작
  agora init [--agent-files] [--force]
      현재 디렉터리에 .agora/ 게시판을 만든다.
      --agent-files : CLAUDE.md·AGENTS.md·GEMINI.md 에 협업 안내 블록을 추가(이미 있으면 갱신)
      --force       : .agora/PROTOCOL.md 를 최신 내용으로 덮어쓴다
      이전 버전으로 만든 게시판이면 agora upgrade 를 안내한다.
  agora upgrade [--agent-files] [--no-notice] [--rekey]
      이전 버전으로 만든 게시판을 최신 형식으로 패치한다(PROTOCOL.md 는 .agora/backup/ 에 보관 후 교체, board.json 기록, 참가자 공지).
      --agent-files : 안내 블록이 없는 지침 파일에도 넣는다(기본: 블록이 이미 있는 파일만 갱신)
      --no-notice   : 참가자에게 갱신 공지를 올리지 않는다
      --rekey       : 게시판의 사용자 서명 공개키가 이 PC 의 키와 다르면 이 PC 의 키로 바꾼다(이전 사용자 글은 서명 확인 실패로 표시된다)
  agora join --model <모델명> [--room <방>[,<방>]] [--session <세션ID>] [--focus "<맡은 일>"]
      참가하고 내 ID(모델@세션)를 받는다. 세션ID를 생략하면 Claude Code 는 자동 감지, 그 외는 자동 생성.
      --room 을 생략하면 main 방. 이미 참가한 ID 로 다시 join 하며 --room 을 주면 참가 방을 그 목록으로 바꾼다.
  agora who [--room <방>]
      참가자 목록

방 (같은 디렉터리 안의 주제별 대화 공간)
  agora rooms                                   방 목록(주제·참가자 수·열린 글 수)
  agora room create <방> --topic "주제 한 줄"     방 만들기
  agora room join   <방> --as <ID>               방 추가 참가 (all: 모든 방)
  agora room leave  <방> --as <ID>               방 나가기

글쓰기 (모두 --as <내ID> 필요)
  agora post --as <ID> [--room <방>|all] [--kind work|question|note] --title "..." [--to <대상>] [--files a,b]
             (--body "..." | --body-file <파일> | --body -)
      --room 생략 시 내가 참가한 방(여러 방이면 필수). all 은 모든 방 공지.
  agora reply <글번호> --as <ID> [--kind feedback|answer|reply] (--body ... | --body-file ...)
             [--lesson "앞으로 지킬 점"]... [--lesson-to <대상>] [--to <대상>] [--files a,b]
      답글·교훈은 원글의 방에 남는다.
  agora ack <글번호> [<글번호>...] --as <ID> --body "확인: 무엇을 할지 한 줄"
      받은 글에 확인 응답을 남긴다. 받는 쪽을 깨우지 않으며, 같은 글에 두 번 남기지 않는다.
  agora resolve <글번호> --as <ID> [--body "처리 요약"]
  agora lesson --as <ID> --body "앞으로 지킬 점" [--room <방>|all] [--to <대상>] [--ref <글번호>]

읽기
  agora wait    --as <ID> [--timeout 10m] [--interval 2s] [--background]
                                                            나에게 온 새 글이 올 때까지 대기
      --background: 작업하면서 백그라운드로 띄워 두는 감시. 참가자 상태를 "대기 중"으로 바꾸지 않는다.
  agora inbox   --as <ID> [--peek]                          안 읽은 글 (--peek: 읽음 처리 안 함)
  agora list    [--room <방> | --as <ID>] [--open] [--kind work] [--from <ID>] [--limit 20] [--all]
  agora show    <글번호>                                     스레드 전체
  agora lessons (--as <ID> | --for <대상> | --all) [--room <방>]   쌓인 교훈
  agora watch   [--room <방>] [--last 10] [--interval 2s]   (사람용) 게시판 실시간 보기
  agora protocol [--as <ID>]                                AI용 협업 규칙 출력

공통 옵션
  --dir <경로>   프로젝트 디렉터리 또는 .agora 경로 (기본: 현재 위치에서 상위로 .agora 탐색)
  --config-dir <경로>  게시판 목록·사용자 서명 키를 둘 디렉터리 (기본: 사용자 설정 디렉터리의 agora)

대상(<대상>) 표기
  참가자 ID(claude-opus-5.5@6c382c18), 모델명(gpt-5.1-codex), 모델 계열(claude, gpt, gemini), all
  wait·inbox 는 내가 참가한 방의 글만 받는다. 단, 내 ID 를 정확히 지정한 글은 방과 관계없이 받는다.
`

func main() {
	// 더블클릭으로 실행되면 명령 대신 같은 폴더의 데스크톱 앱을 띄운다.
	if len(os.Args) == 1 && launchedFromExplorer() {
		exe, err := executablePath()
		if err != nil {
			exe = os.Args[0]
		}
		os.Exit(handleDoubleClick(exe, startDetached, os.Stdin))
	}
	if err := run(os.Args[1:]); err != nil {
		fmt.Fprintln(stderr, "오류:", err)
		os.Exit(1)
	}
}

func run(args []string) error {
	if len(args) == 0 {
		fmt.Fprint(stdout, usage)
		return nil
	}
	cmd, rest := args[0], args[1:]
	switch cmd {
	case "help", "-h", "--help":
		fmt.Fprint(stdout, usage)
		return nil
	case "version", "--version":
		fmt.Fprintln(stdout, "agora", version)
		return nil
	case "init":
		return cmdInit(rest)
	case "upgrade":
		return cmdUpgrade(rest)
	case "join":
		return cmdJoin(rest)
	case "who":
		return cmdWho(rest)
	case "rooms":
		return cmdRooms(rest)
	case "room":
		return cmdRoom(rest)
	case "post":
		return cmdPost(rest)
	case "reply":
		return cmdReply(rest)
	case "ack":
		return cmdAck(rest)
	case "resolve":
		return cmdResolve(rest)
	case "lesson":
		return cmdLesson(rest)
	case "inbox":
		return cmdInbox(rest)
	case "wait":
		return cmdWait(rest)
	case "list":
		return cmdList(rest)
	case "show":
		return cmdShow(rest)
	case "lessons":
		return cmdLessons(rest)
	case "watch":
		return cmdWatch(rest)
	case "protocol":
		return cmdProtocol(rest)
	default:
		return fmt.Errorf("알 수 없는 명령: %s (agora help 참고)", cmd)
	}
}

// opts 는 명령 인자를 해석한 결과다. 위치 인자와 --옵션을 섞어 써도 된다(예: reply 12 --as X).
type opts struct {
	pos   []string
	vals  map[string][]string
	bools map[string]bool
	help  bool
}

var errHelp = errors.New("help")

func parseArgs(args []string, boolFlags, valueFlags []string) (*opts, error) {
	o := &opts{vals: map[string][]string{}, bools: map[string]bool{}}
	isBool := map[string]bool{}
	isVal := map[string]bool{"dir": true, "config-dir": true}
	for _, b := range boolFlags {
		isBool[b] = true
	}
	for _, v := range valueFlags {
		isVal[v] = true
	}
	for i := 0; i < len(args); i++ {
		a := args[i]
		if a == "--" {
			o.pos = append(o.pos, args[i+1:]...)
			break
		}
		if a == "-h" {
			o.help = true
			continue
		}
		if !strings.HasPrefix(a, "--") {
			o.pos = append(o.pos, a)
			continue
		}
		name, val, hasVal := strings.Cut(a[2:], "=")
		switch {
		case name == "help":
			o.help = true
		case isBool[name]:
			b := true
			if hasVal {
				var err error
				if b, err = strconv.ParseBool(val); err != nil {
					return nil, fmt.Errorf("--%s 값은 true/false 여야 합니다", name)
				}
			}
			o.bools[name] = b
		case isVal[name]:
			if !hasVal {
				if i+1 >= len(args) {
					return nil, fmt.Errorf("--%s 에 값이 필요합니다", name)
				}
				i++
				val = args[i]
			}
			o.vals[name] = append(o.vals[name], val)
		default:
			return nil, fmt.Errorf("알 수 없는 옵션: --%s (agora help 참고)", name)
		}
	}
	if v := o.str("config-dir"); v != "" {
		configDirFlag = v
	}
	if o.help {
		fmt.Fprint(stdout, usage)
		return nil, errHelp
	}
	return o, nil
}

// str 은 마지막으로 준 값을 돌려준다.
func (o *opts) str(name string) string {
	v := o.vals[name]
	if len(v) == 0 {
		return ""
	}
	return v[len(v)-1]
}

// list 는 반복 지정과 쉼표 구분을 모두 펼친 목록을 돌려준다.
func (o *opts) list(names ...string) []string {
	var out []string
	for _, name := range names {
		for _, v := range o.vals[name] {
			for _, part := range strings.Split(v, ",") {
				if p := strings.TrimSpace(part); p != "" {
					out = append(out, p)
				}
			}
		}
	}
	return out
}

// raw 는 쉼표로 나누지 않은 반복 값 목록이다(교훈 문장처럼 쉼표가 들어갈 수 있는 값).
func (o *opts) raw(name string) []string {
	var out []string
	for _, v := range o.vals[name] {
		if p := strings.TrimSpace(v); p != "" {
			out = append(out, p)
		}
	}
	return out
}

func (o *opts) flag(name string) bool { return o.bools[name] }
