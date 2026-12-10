package main

import (
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"os/signal"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"time"
)

const (
	markerStart = "<!-- agora:start -->"
	markerEnd   = "<!-- agora:end -->"
)

// agentFiles 는 각 AI 도구가 세션 시작 시 자동으로 읽는 지침 파일이다.
// Claude Code → CLAUDE.md, Codex → AGENTS.md, Gemini CLI → GEMINI.md
var agentFiles = []string{"CLAUDE.md", "AGENTS.md", "GEMINI.md"}

func helpOK(err error) error {
	if errors.Is(err, errHelp) {
		return nil
	}
	return err
}

func openStore(o *opts) (*Store, error) { return findStore(o.str("dir")) }

func requireMember(s *Store, o *opts) (*Member, error) {
	id := strings.ToLower(strings.TrimSpace(o.str("as")))
	if id == "" {
		return nil, errors.New("--as <내ID> 가 필요합니다 (agora join 으로 받은 ID, 잊었으면 agora who)")
	}
	m, err := s.loadMember(id)
	if err != nil {
		if errors.Is(err, fs.ErrNotExist) {
			return nil, fmt.Errorf("참가자 %s 를 찾을 수 없습니다. 먼저 agora join 을 실행하세요 (참가자 목록: agora who)", id)
		}
		return nil, err
	}
	return m, nil
}

// touch 는 마지막 활동 시각을 기록한다. 파일을 다시 읽어 저장하므로 그사이 다른 명령이 바꾼 참가 방은 그대로 두고,
// 읽음 위치는 둘 중 큰 값을 남긴다. 명령을 실행하고 있다면 대기 중이 아니므로, 도구 시간 제한·사용자 중단으로
// 끊긴 wait 가 남긴 "대기 중" 상태도 작업 중으로 되돌린다.
func touch(s *Store, m *Member) error {
	fresh, err := s.updateMember(m.ID, func(f *Member) error {
		if m.Cursor > f.Cursor {
			f.Cursor = m.Cursor
		}
		if f.State == "waiting" {
			f.State = "active"
		}
		return nil
	})
	if err != nil {
		return err
	}
	*m = *fresh
	return nil
}

func readBody(o *opts, required bool) (string, error) {
	file, body := o.str("body-file"), o.str("body")
	var text string
	switch {
	case file != "" && body != "":
		return "", errors.New("--body 와 --body-file 은 하나만 쓰세요")
	case file != "":
		data, err := os.ReadFile(file)
		if err != nil {
			return "", fmt.Errorf("본문 파일을 읽지 못했습니다: %w", err)
		}
		if text, err = decodeText(data); err != nil {
			return "", err
		}
	case body == "-":
		data, err := io.ReadAll(os.Stdin)
		if err != nil {
			return "", err
		}
		if text, err = decodeText(data); err != nil {
			return "", err
		}
	default:
		text = strings.TrimRight(strings.ReplaceAll(body, "\r\n", "\n"), " \t\r\n")
	}
	if required && strings.TrimSpace(text) == "" {
		return "", errors.New("본문이 비어 있습니다 (--body \"...\", --body-file <파일>, --body - 중 하나로 넘기세요)")
	}
	return text, nil
}

// normalizeTargets 는 --to 값들을 소문자로 정리한다. all 이 있으면 nil(방의 모두에게)을 돌려준다.
// 아직 참가하지 않은 대상이거나, 대상이 room 방에 없어 글을 받지 못하면 경고만 하고 그대로 둔다
// (나중에 그 방에 참가하면 join 때 안내된다).
func normalizeTargets(s *Store, list []string, room string) []string {
	var out []string
	seen := map[string]bool{}
	for _, t := range list {
		t = strings.ToLower(strings.TrimSpace(t))
		if t == "" {
			continue
		}
		if t == "all" || t == "*" {
			return nil
		}
		if !seen[t] {
			seen[t] = true
			out = append(out, t)
		}
	}
	if len(out) > 0 {
		members, _ := s.members()
		for _, t := range out {
			if t == UserID {
				continue // 사용자에게 보내는 글(사용자 지시의 답)이다. 참가자가 아니어도 경고하지 않는다.
			}
			matched, reached := false, false
			for i := range members {
				mm := &members[i]
				if !mm.Matches(t) {
					continue
				}
				matched = true
				if t == mm.ID || mm.inRoom(room) {
					reached = true
					break
				}
			}
			switch {
			case !matched:
				fmt.Fprintf(stderr, "주의: %q 에 해당하는 참가자가 아직 없습니다. 그 대상이 참가하면 join 때 안내됩니다.\n", t)
			case !reached:
				fmt.Fprintf(stderr, "주의: %q 에 해당하는 참가자가 방 %s 에 없어 이 글을 받지 못합니다. 참가자 ID 를 정확히 쓰면 방과 관계없이 전달됩니다 (agora who).\n", t, room)
			}
		}
	}
	return out
}

func roomNames(s *Store) string {
	rs, err := s.rooms()
	if err != nil {
		return "?"
	}
	names := make([]string, len(rs))
	for i, r := range rs {
		names[i] = r.Name
	}
	return strings.Join(names, ", ")
}

func roomNotFound(s *Store, name string) error {
	return fmt.Errorf("방 %q 이 없습니다 (있는 방: %s). 새로 만들려면: agora room create %s --topic \"주제 한 줄\"", name, roomNames(s), name)
}

// parseRoomList 는 --room 값(쉼표 구분·반복 지정)을 방 이름 목록으로 바꾸고 있는 방인지 확인한다.
func parseRoomList(s *Store, raw []string) ([]string, error) {
	var out []string
	seen := map[string]bool{}
	for _, v := range raw {
		r, err := parseRoomName(v, true)
		if err != nil {
			return nil, err
		}
		if r != RoomAll && !s.roomExists(r) {
			return nil, roomNotFound(s, r)
		}
		if !seen[r] {
			seen[r] = true
			out = append(out, r)
		}
	}
	return out, nil
}

// postRoom 은 새 글을 올릴 방을 정한다. --room 이 없으면 참가한 방이 하나일 때 그 방을 쓴다.
func postRoom(s *Store, o *opts, me *Member) (string, error) {
	if raw := o.str("room"); raw != "" {
		if strings.Contains(raw, ",") {
			return "", errors.New("글은 방 하나에만 올립니다. 모든 방에 알리려면 --room all")
		}
		rs, err := parseRoomList(s, []string{raw})
		if err != nil {
			return "", err
		}
		return rs[0], nil
	}
	rs := me.roomList()
	if len(rs) == 1 && rs[0] != RoomAll {
		return rs[0], nil
	}
	return "", fmt.Errorf("참가한 방이 여러 개라 --room <방> 이 필요합니다 (참가 중: %s · 모든 방에 알리려면 --room all)", strings.Join(rs, ", "))
}

// roomScope 는 목록·보기 명령이 보여 줄 방을 정한다. --room 이 있으면 그 방(과 모든 방 공지),
// --as 가 있으면 그 참가자가 참가한 방, 둘 다 없으면 모든 방이다.
func roomScope(s *Store, o *opts) (func(Message) bool, string, error) {
	if raw := o.str("room"); raw != "" {
		rs, err := parseRoomList(s, []string{raw})
		if err != nil {
			return nil, "", err
		}
		r := rs[0]
		if r == RoomAll {
			return func(Message) bool { return true }, "모든 방", nil
		}
		return func(m Message) bool { rm := roomOf(m); return rm == r || rm == RoomAll }, "방 " + r, nil
	}
	if o.str("as") != "" {
		me, err := requireMember(s, o)
		if err != nil {
			return nil, "", err
		}
		return func(m Message) bool { return me.inRoom(roomOf(m)) }, "방 " + strings.Join(me.roomList(), ","), nil
	}
	return func(Message) bool { return true }, "모든 방", nil
}

// describeRooms 는 방 이름에 주제를 붙여 보여 준다. 예: seo(SEO/GEO 메타데이터), perf(성능)
func describeRooms(s *Store, names []string) string {
	parts := make([]string, len(names))
	for i, n := range names {
		switch r, err := s.loadRoom(n); {
		case n == RoomAll:
			parts[i] = "all(모든 방)"
		case err == nil && r.Topic != "":
			parts[i] = fmt.Sprintf("%s(%s)", n, r.Topic)
		default:
			parts[i] = n
		}
	}
	return strings.Join(parts, ", ")
}

func parseMsgID(s string) (int, error) {
	n, err := strconv.Atoi(strings.TrimPrefix(strings.TrimSpace(s), "#"))
	if err != nil || n <= 0 {
		return 0, fmt.Errorf("글 번호가 올바르지 않습니다: %q", s)
	}
	return n, nil
}

func loadExisting(s *Store, id int) (*Message, error) {
	m, err := s.loadMessage(id)
	if errors.Is(err, fs.ErrNotExist) {
		return nil, fmt.Errorf("글 #%d 이 없습니다 (agora list 로 확인)", id)
	}
	return m, err
}

// parseDur 는 10m·30s 같은 기간 또는 초 단위 숫자를 받는다.
func parseDur(s string, def time.Duration) (time.Duration, error) {
	s = strings.TrimSpace(s)
	if s == "" {
		return def, nil
	}
	if n, err := strconv.Atoi(s); err == nil {
		return time.Duration(n) * time.Second, nil
	}
	d, err := time.ParseDuration(s)
	if err != nil {
		return 0, fmt.Errorf("기간 형식이 올바르지 않습니다: %q (예: 10m, 30s, 600)", s)
	}
	return d, nil
}

// ---------------------------------------------------------------- init

func cmdInit(args []string) error {
	o, err := parseArgs(args, []string{"agent-files", "force"}, nil)
	if err != nil {
		return helpOK(err)
	}
	base := o.str("dir")
	if base == "" {
		if base, err = os.Getwd(); err != nil {
			return err
		}
	}
	rep, err := initBoard(base, InitOptions{AgentFiles: o.flag("agent-files"), Force: o.flag("force")})
	if err != nil {
		return err
	}
	if rep.Created {
		fmt.Fprintf(stdout, "게시판을 만들었습니다: %s\n", rep.Root)
	} else {
		fmt.Fprintf(stdout, "게시판이 이미 있습니다: %s\n", rep.Root)
	}
	fmt.Fprintf(stdout, "  PROTOCOL.md: %s\n", rep.Protocol)
	if rep.Backup != "" {
		fmt.Fprintf(stdout, "  이전 PROTOCOL.md 백업: %s\n", rep.Backup)
	}
	if rep.NeedsUpgrade {
		fmt.Fprintf(stdout, "  형식: %d (최신 %d) — 이전 버전으로 만든 게시판입니다. 패치하려면: agora upgrade\n", rep.FromFormat, latestFormat)
	}
	// 한 파일이 실패해도 나머지 파일은 처리하고, 실패한 파일을 모아 알린다.
	failed := printFileResults(rep.AgentFiles, "안내 블록 ")
	for _, w := range rep.Warnings {
		fmt.Fprintln(stderr, "경고:", w)
	}
	registerBoardBestEffort(filepath.Dir(rep.Root))
	if len(failed) > 0 {
		return errors.Join(failed...)
	}
	fmt.Fprintln(stdout, `
다음 단계
  1. 주제가 여럿이면 방을 나눕니다: agora room create <방> --topic "주제 한 줄"  (기본 방: main)
  2. 각 AI 세션에 "agora 게시판의 <방> 방에 참가해서 .agora/PROTOCOL.md 절차대로 협업해" 라고 지시합니다.
     (--agent-files 로 지침 파일에 블록을 넣었다면 새 세션은 자동으로 알게 됩니다)
  3. 진행 상황은 다른 터미널에서 agora watch [--room <방>] 로 실시간 확인할 수 있습니다.`)
	return nil
}

// printFileResults 는 지침 파일별 결과를 출력하고, 실패한 파일의 오류를 모아 돌려준다.
// statePrefix 는 상태 앞에 붙일 말이다(예: "안내 블록 ").
func printFileResults(results []FileResult, statePrefix string) []error {
	var failed []error
	for _, r := range results {
		if r.Error != "" || r.State == "실패" {
			fmt.Fprintf(stdout, "  %s: 실패 (아래 오류 참고)\n", r.Name)
			failed = append(failed, fmt.Errorf("%s 갱신 실패: %w", r.Name, errors.New(r.Error)))
			continue
		}
		fmt.Fprintf(stdout, "  %s: %s%s\n", r.Name, statePrefix, r.State)
	}
	return failed
}

// registerBoardBestEffort 는 게시판을 목록에 등록한다. 실패해도 명령은 성공으로 두고 경고만 낸다.
func registerBoardBestEffort(base string) {
	if _, _, err := registerBoard(base); err != nil {
		fmt.Fprintf(stderr, "경고: 게시판 목록에 등록하지 못했습니다: %v\n", err)
	}
}

func cmdUpgrade(args []string) error {
	o, err := parseArgs(args, []string{"agent-files", "no-notice", "rekey"}, nil)
	if err != nil {
		return helpOK(err)
	}
	s, err := openStore(o)
	if err != nil {
		return err
	}
	base := filepath.Dir(s.Root)
	mode := AgentFilesExisting
	if o.flag("agent-files") {
		mode = AgentFilesAll
	}
	rep, err := upgradeBoard(base, UpgradeOptions{AgentFiles: mode, Notice: !o.flag("no-notice"), Rekey: o.flag("rekey")})
	if err != nil {
		return err
	}
	fmt.Fprintf(stdout, "게시판 패치: %s\n", s.Root)
	fmt.Fprintf(stdout, "  형식: %d → %d\n", rep.FromFormat, rep.ToFormat)
	if len(rep.Steps) == 0 {
		fmt.Fprintf(stdout, "  이미 최신입니다 (형식 %d). 바꾼 것이 없습니다.\n", rep.ToFormat)
	}
	for _, step := range rep.Steps {
		fmt.Fprintf(stdout, "  - %s\n", step)
	}
	failed := printFileResults(rep.AgentFiles, "")
	if rep.KeyMismatch {
		fmt.Fprintln(stdout, "  서명 키가 이 PC와 다릅니다. 앱에서 사용자 지시를 보내려면: agora upgrade --rekey")
	}
	registerBoardBestEffort(base)
	if len(failed) > 0 {
		return errors.Join(failed...)
	}
	return nil
}

// executablePath 는 안내 블록에 적을 agora 실행 파일 경로를 돌려준다. 테스트가 바꿀 수 있도록 변수로 둔다.
var executablePath = os.Executable

// exeHintPrefix 는 안내 블록에서 실행 파일 경로를 알리는 줄의 앞부분이다. 패치 판정이 이 줄을 알아본다.
const exeHintPrefix = "- `agora` 명령이 PATH에 없으면 `"

func agentBlock() string {
	exe := ""
	if p, err := executablePath(); err == nil {
		exe = p
	}
	return agentBlockFor(exe)
}

// agentBlockFor 는 실행 파일 경로가 exe 인 안내 블록을 만든다. exe 가 비면 경로 줄을 넣지 않는다.
// 블록 틀은 assets/agent-block.md 이며 마커를 포함한다(assets.go).
func agentBlockFor(exe string) string { return renderAgentBlock(exe) }

// upsertBlock 은 지침 파일에 agora 블록을 넣는다. 블록이 이미 있으면 그 부분만 바꾸고,
// 나머지 내용·BOM·줄바꿈 방식(CRLF/LF)은 그대로 둔다.
func upsertBlock(path, block string) (string, error) {
	return upsertBlockOpt(path, block, false)
}

// upsertBlockOpt 는 upsertBlock 이며, ignoreExe 가 true 면 기존 블록과 실행 파일 경로 줄만 다를 때 "변경 없음"으로 둔다.
func upsertBlockOpt(path, block string, ignoreExe bool) (string, error) {
	unchanged := func(cur, next string) bool {
		return next == cur || (ignoreExe && blockEquivalent(cur, block))
	}
	// 먼저 읽기만 해서 바꿀 것이 없으면 쓰기용으로 열지 않는다(읽기 전용 파일·쓰기 공유를 막는 프로그램이 있어도 "변경 없음").
	data, err := os.ReadFile(path)
	if errors.Is(err, fs.ErrNotExist) {
		return "생성", os.WriteFile(path, []byte(block+"\n"), 0o644)
	}
	if err != nil {
		return "", fileLockHint(err)
	}
	if next, _ := withBlock(string(data), block); unchanged(string(data), next) {
		return "변경 없음", nil
	}
	var f *os.File
	err = retryFileLock(func() (e error) {
		f, e = os.OpenFile(path, os.O_RDWR, 0)
		return e
	})
	if err != nil {
		return "", fileLockHint(err)
	}
	defer f.Close()
	// 처음 읽은 뒤 다른 프로그램이 고쳤을 수 있으므로 쓰기용 핸들로 다시 읽어 계산한다.
	if data, err = io.ReadAll(f); err != nil {
		return "", fileLockHint(err)
	}
	next, state := withBlock(string(data), block)
	if unchanged(string(data), next) {
		return "변경 없음", nil
	}
	if err := rewriteInPlace(f, data, []byte(next)); err != nil {
		return "", fileLockHint(err)
	}
	return state, f.Close()
}

// blockEquivalent 는 지침 파일 내용 s 에 이미 있는 agora 블록이 block 과 실행 파일 경로 줄(exeHintPrefix)만 다르거나
// 완전히 같은지 알려 준다. 블록이 없으면 false 다. 줄바꿈 방식(CRLF/LF)의 차이는 무시한다.
func blockEquivalent(s, block string) bool {
	start := strings.Index(s, markerStart)
	end := strings.Index(s, markerEnd)
	if start < 0 || end <= start {
		return false
	}
	cur := s[start : end+len(markerEnd)]
	return stripExeHint(cur) == stripExeHint(block)
}

// stripExeHint 는 블록에서 줄바꿈 방식을 LF 로 맞추고 실행 파일 경로 줄을 뺀다.
func stripExeHint(block string) string {
	lines := strings.Split(strings.ReplaceAll(block, "\r\n", "\n"), "\n")
	kept := lines[:0]
	for _, l := range lines {
		if !strings.HasPrefix(l, exeHintPrefix) {
			kept = append(kept, l)
		}
	}
	return strings.Join(kept, "\n")
}

// withBlock 은 지침 파일 내용 s 에 agora 블록을 넣거나 바꾼 결과와 그 종류(추가·갱신)를 돌려준다.
// 블록의 줄바꿈은 파일의 방식(CRLF/LF)에 맞춘다.
func withBlock(s, block string) (string, string) {
	nl := "\n"
	if strings.Contains(s, "\r\n") {
		nl = "\r\n"
	}
	blk := strings.ReplaceAll(block, "\n", nl)
	start := strings.Index(s, markerStart)
	end := strings.Index(s, markerEnd)
	if start >= 0 && end > start {
		return s[:start] + blk + s[end+len(markerEnd):], "갱신"
	}
	if len(s) > 0 && !strings.HasSuffix(s, nl) {
		s += nl
	}
	if len(s) > 0 {
		s += nl
	}
	return s + blk + nl, "추가"
}

// rewriteInPlace 는 열린 파일의 내용을 prev 에서 next 로 바꾼다.
// Git·검색 색인·백신 같은 다른 프로그램이 파일을 메모리 매핑해 두면 Windows 는 파일 길이를 줄이는 쓰기
// (os.WriteFile 의 O_TRUNC 포함)를 ERROR_USER_MAPPED_FILE 로 거부하고, 이름 바꾸기 교체도 거부할 수 있다.
// 반면 자르지 않는 덮어쓰기와 늘리기는 허용되므로, 내용이 달라지는 지점부터만 덮어쓰고 짧아질 때만 길이를 줄인다.
// 길이 줄이기를 먼저 해서, 그것이 실패하면 원본이 바뀌지 않은 채로 남는다.
// 덮어쓰기가 실패하면 원본 내용을 다시 써서 되돌리기를 한 번 시도한다.
func rewriteInPlace(f *os.File, prev, next []byte) error {
	p := 0
	for p < len(prev) && p < len(next) && prev[p] == next[p] {
		p++
	}
	if len(next) < len(prev) {
		if err := retryFileLock(func() error { return f.Truncate(int64(len(next))) }); err != nil {
			return err
		}
	}
	if _, err := f.WriteAt(next[p:], int64(p)); err != nil {
		if _, rerr := f.WriteAt(prev[p:], int64(p)); rerr == nil && len(next) > len(prev) {
			f.Truncate(int64(len(prev)))
		}
		return err
	}
	return nil
}

// retryFileLock 은 다른 프로그램이 파일을 잠깐 붙잡아 생긴 실패면 잠시 기다렸다가 다시 시도한다(최대 약 2초).
func retryFileLock(op func() error) error {
	const attempts = 40
	var err error
	for i := 0; i < attempts; i++ {
		if err = op(); err == nil || !isFileLockErr(err) {
			return err
		}
		if i < attempts-1 {
			time.Sleep(50 * time.Millisecond)
		}
	}
	return err
}

// fileLockHint 는 다른 프로그램이 파일을 붙잡고 있어 실패한 경우에 사용자가 할 일을 덧붙인다.
func fileLockHint(err error) error {
	if isFileLockErr(err) {
		return fmt.Errorf("%w\n  다른 프로그램(편집기·Git·백신·검색 색인 등)이 이 파일을 열고 있습니다. 그 프로그램을 닫거나 잠시 뒤 다시 실행하세요", err)
	}
	return err
}

// ---------------------------------------------------------------- join / who

// detectSession 은 AI 도구가 알려 주는 세션 ID 를 찾는다. 다른 도구의 셸에서 상속된 값을 잘못 쓰지 않도록
// 모델 계열이 맞을 때만 사용한다.
func detectSession(model string) (string, string) {
	if family(model) == "claude" {
		if v := os.Getenv("CLAUDE_CODE_SESSION_ID"); v != "" {
			return v, "CLAUDE_CODE_SESSION_ID"
		}
	}
	return "", ""
}

func cmdJoin(args []string) error {
	o, err := parseArgs(args, nil, []string{"model", "session", "focus", "room"})
	if err != nil {
		return helpOK(err)
	}
	s, err := openStore(o)
	if err != nil {
		return err
	}
	var rooms []string
	if raw := o.list("room"); len(raw) > 0 {
		if rooms, err = parseRoomList(s, raw); err != nil {
			return err
		}
	}
	model := normalizeToken(o.str("model"))
	if model == "" {
		return errors.New("--model <모델명> 이 필요합니다 (예: claude-opus-5.5, gpt-5.1-codex, gemini-2.5-pro)")
	}
	// 받는 사람 계열 매칭(Matches)으로 user·agora 대상 글이 전달되지 않도록 user-bot 같은 계열 이름도 막는다.
	if fam := family(model); fam == UserID || fam == SystemID {
		return fmt.Errorf("%q·%q 는 예약어라 모델명(계열 포함)으로 쓸 수 없습니다", UserID, SystemID)
	}
	sessRaw, source := o.str("session"), "지정"
	if sessRaw == "" {
		if v, name := detectSession(model); v != "" {
			sessRaw, source = v, "자동 감지: "+name
		}
	}
	sess := normalizeToken(sessRaw)
	if len(sess) > 8 {
		sess = strings.Trim(sess[:8], "-.")
	}
	if sess == "" {
		sess, source = randHex(3), "자동 생성"
	}
	id := model + "@" + sess

	all, safe, err := s.scan(0)
	if err != nil {
		return err
	}
	_, err = s.loadMember(id)
	rejoin := err == nil
	if err != nil && !errors.Is(err, fs.ErrNotExist) {
		return err
	}
	focus := strings.TrimSpace(o.str("focus"))
	var m *Member
	if rejoin {
		// 재참가: --room 을 주면 참가 방을 그 목록으로 바꾸고, 주지 않으면 그대로 둔다.
		m, err = s.updateMember(id, func(f *Member) error {
			if focus != "" {
				f.Focus = focus
			}
			if rooms != nil {
				f.Rooms = rooms
			}
			f.State = "active"
			return nil
		})
		if err != nil {
			return err
		}
	} else {
		// 새 참가자는 지금까지의 글을 읽은 것으로 시작한다. 대신 열린 글과 나에게 온 글을 아래에 요약해 준다.
		if rooms == nil {
			rooms = []string{RoomMain}
		}
		now := time.Now().Format(time.RFC3339)
		m = &Member{ID: id, Model: model, Session: sess, Focus: focus, Rooms: rooms, Joined: now, LastSeen: now, State: "active", Cursor: safe}
		if err := s.saveMember(m); err != nil {
			return err
		}
	}

	state := "새 참가"
	if rejoin {
		state = "재참가"
	}
	fmt.Fprintf(stdout, "참가 완료: %s (%s)\n", id, state)
	fmt.Fprintf(stdout, "  세션: %s (%s)\n", sess, source)
	fmt.Fprintf(stdout, "  방: %s\n", describeRooms(s, m.roomList()))
	if m.Focus != "" {
		fmt.Fprintf(stdout, "  맡은 일: %s\n", m.Focus)
	}
	fmt.Fprintf(stdout, "이후 모든 agora 명령에 --as %s 를 붙이세요.\n\n", id)

	members, _ := s.members()
	sortMembers(members)
	var peers []Member
	for i := range members {
		if sharesRoom(m, &members[i]) {
			peers = append(peers, members[i])
		}
	}
	fmt.Fprintf(stdout, "같은 방 참가자 %d명:\n", len(peers))
	for i := range peers {
		printMemberLine(&peers[i])
	}
	if allRooms, err := s.rooms(); err == nil {
		var others []string
		for _, r := range allRooms {
			if !m.inRoom(r.Name) {
				others = append(others, r.Name)
			}
		}
		if len(others) > 0 {
			fmt.Fprintf(stdout, "다른 방: %s (주제는 agora rooms, 다른 방에도 참가하려면 agora room join <방> --as %s)\n", describeRooms(s, others), id)
		}
	}

	ix := buildIndex(all)
	key := s.userKey()
	var open, toMe []Message
	for _, msg := range all {
		if isOpenRoot(msg, ix) && msg.From != id && m.inRoom(roomOf(msg)) && deliverableTo(msg, m) {
			open = append(open, msg)
		}
		if !rejoin && len(msg.To) > 0 && isForMe(msg, m) && msg.Kind != KindLesson {
			toMe = append(toMe, msg)
		}
	}
	if len(open) > 0 {
		fmt.Fprintln(stdout, "\n내 방에서 해결되지 않은 다른 참가자의 글:")
		for _, msg := range lastN(open, 10) {
			printListLine(msg, ix, key)
		}
	}
	if len(toMe) > 0 {
		fmt.Fprintln(stdout, "\n참가 전에 나에게 온 글 (agora show <번호> 로 확인):")
		for _, msg := range lastN(toMe, 10) {
			printListLine(msg, ix, key)
		}
	}
	if n := len(activeLessonsFor(all, ix, m, nil)); n > 0 {
		fmt.Fprintf(stdout, "\n나에게 적용되는 교훈 %d개가 있습니다. 작업 전에 확인하세요: agora lessons --as %s\n", n, id)
	}
	printJoinNext(id)
	return nil
}

// impactHint 는 새 글을 보여 준 뒤 덧붙이는 안내다. 작업 중에 받은 글을 미뤄 두지 않고 영향부터 판단하게 하고,
// 받은 글마다 확인 응답을 남기게 한다.
const impactHint = "하던 작업이 있으면 그 작업에 영향이 있는지 먼저 판단하고, 받은 글마다 agora ack 명령으로 무엇을 할지 한 줄로 알리세요. " +
	"사용자 지시는 우선 처리하고, 계획을 바꿨거나 다른 참가자의 작업과 겹치면 답글로 알리세요(PROTOCOL 4.3절)."

// backgroundTouchEvery 는 백그라운드 감시가 마지막 활동 시각을 갱신하는 간격이다.
// 앱은 마지막 활동이 10분 안이면 접속 중으로 보므로 그보다 충분히 짧게 둔다. 테스트에서 줄일 수 있게 변수로 둔다.
var backgroundTouchEvery = time.Minute

// printJoinNext 는 참가 직후 할 일을 알려 준다. 작업하는 동안에도 새 글을 받도록 감시부터 띄우게 한다.
func printJoinNext(id string) {
	fmt.Fprintln(stdout, "\n지금 할 일:")
	fmt.Fprintln(stdout, "  1. 작업하는 동안에도 새 글을 받도록 감시를 띄우세요(PROTOCOL 4절).")
	fmt.Fprintln(stdout, "     - 백그라운드 명령이 끝나면 알림을 받는 도구(예: Claude Code): 아래 명령을 백그라운드로 실행하고, 끝날 때마다 처리한 뒤 다시 실행")
	fmt.Fprintf(stdout, "       agora wait --as %s --background --timeout 60m\n", id)
	fmt.Fprintln(stdout, "     - 그 밖의 도구: 다음 단계로 넘어가기 전, 긴 명령이 끝난 뒤, 커밋·게시·보고 전, 응답을 마치기 전에 실행")
	fmt.Fprintf(stdout, "       agora inbox --as %s\n", id)
	fmt.Fprintln(stdout, "  2. 새 글을 받으면 하던 작업에 영향이 있는지 먼저 판단하세요(PROTOCOL 4.3절).")
	fmt.Fprintf(stdout, "  3. 작업을 마치면 게시: agora post --as %s --kind work ...\n", id)
	fmt.Fprintf(stdout, "     할 일이 없고 백그라운드 감시도 없으면 대기: agora wait --as %s\n", id)
}

func sortMembers(ms []Member) {
	sort.Slice(ms, func(i, j int) bool { return ms[i].LastSeen > ms[j].LastSeen })
}

func printMemberLine(m *Member) {
	focus := m.Focus
	if focus == "" {
		focus = "-"
	}
	st := m.State
	if st == "" {
		st = "active"
	}
	fmt.Fprintf(stdout, "  - %s [%s] 방:%s · 맡은 일: %s · 마지막 활동 %s\n", m.ID, st, strings.Join(m.roomList(), ","), focus, ago(m.LastSeen))
}

func cmdWho(args []string) error {
	o, err := parseArgs(args, nil, []string{"room"})
	if err != nil {
		return helpOK(err)
	}
	s, err := openStore(o)
	if err != nil {
		return err
	}
	room := ""
	if raw := o.str("room"); raw != "" {
		rs, err := parseRoomList(s, []string{raw})
		if err != nil {
			return err
		}
		room = rs[0]
	}
	members, err := s.members()
	if err != nil {
		return err
	}
	var shown []Member
	for i := range members {
		if room == "" || members[i].inRoom(room) {
			shown = append(shown, members[i])
		}
	}
	if len(shown) == 0 {
		fmt.Fprintln(stdout, "참가자가 없습니다. agora join --model <모델명> --room <방> 으로 참가하세요.")
		return nil
	}
	sortMembers(shown)
	if room != "" {
		fmt.Fprintf(stdout, "방 %s 참가자 %d명:\n", room, len(shown))
	} else {
		fmt.Fprintf(stdout, "참가자 %d명:\n", len(shown))
	}
	for i := range shown {
		printMemberLine(&shown[i])
	}
	return nil
}

// ---------------------------------------------------------------- 글쓰기

func cmdPost(args []string) error {
	o, err := parseArgs(args, nil, []string{"as", "to", "kind", "title", "files", "file", "body", "body-file", "room"})
	if err != nil {
		return helpOK(err)
	}
	s, err := openStore(o)
	if err != nil {
		return err
	}
	me, err := requireMember(s, o)
	if err != nil {
		return err
	}
	room, err := postRoom(s, o, me)
	if err != nil {
		return err
	}
	kind := strings.ToLower(strings.TrimSpace(o.str("kind")))
	if kind == "" {
		kind = KindWork
	}
	if kind != KindWork && kind != KindQuestion && kind != KindNote {
		return errors.New("post 의 --kind 는 work, question, note 중 하나입니다 (피드백은 agora reply 를 쓰세요)")
	}
	title := strings.TrimSpace(o.str("title"))
	if title == "" && kind != KindNote {
		return errors.New("--title \"한 줄 요약\" 이 필요합니다")
	}
	body, err := readBody(o, kind != KindNote || title == "")
	if err != nil {
		return err
	}
	m := &Message{
		Room:  room,
		From:  me.ID,
		To:    normalizeTargets(s, o.list("to"), room),
		Kind:  kind,
		Title: title,
		Files: o.list("files", "file"),
		Body:  body,
	}
	if err := s.addMessage(m); err != nil {
		return err
	}
	if err := touch(s, me); err != nil {
		return err
	}
	fmt.Fprintf(stdout, "게시 완료: #%d [%s] 방:%s → %s\n", m.ID, m.Kind, room, toLabel(m.To))
	if kind == KindWork || kind == KindQuestion {
		fmt.Fprintf(stdout, "응답을 기다리려면: agora wait --as %s\n", me.ID)
	}
	return nil
}

func cmdReply(args []string) error {
	o, err := parseArgs(args, nil, []string{"as", "kind", "to", "files", "file", "body", "body-file", "lesson", "lesson-to"})
	if err != nil {
		return helpOK(err)
	}
	if len(o.pos) != 1 {
		return errors.New("사용법: agora reply <글번호> --as <내ID> [--kind feedback|answer|reply] --body \"...\"")
	}
	id, err := parseMsgID(o.pos[0])
	if err != nil {
		return err
	}
	s, err := openStore(o)
	if err != nil {
		return err
	}
	me, err := requireMember(s, o)
	if err != nil {
		return err
	}
	parent, err := loadExisting(s, id)
	if err != nil {
		return err
	}
	kind := strings.ToLower(strings.TrimSpace(o.str("kind")))
	if kind == "" {
		switch {
		case parent.Kind == KindWork && parent.From != me.ID:
			kind = KindFeedback
		case (parent.Kind == KindQuestion || parent.Kind == KindDirective) && parent.From != me.ID:
			kind = KindAnswer
		default:
			kind = KindReply
		}
	}
	if kind != KindFeedback && kind != KindAnswer && kind != KindReply {
		return errors.New("reply 의 --kind 는 feedback, answer, reply 중 하나입니다")
	}
	body, err := readBody(o, true)
	if err != nil {
		return err
	}
	// 답글·교훈은 원글의 방에 남는다.
	room := roomOf(*parent)
	var to []string
	if len(o.vals["to"]) > 0 {
		to = normalizeTargets(s, o.list("to"), room)
	} else if parent.From != me.ID {
		to = []string{parent.From}
	}
	m := &Message{
		Room:    room,
		From:    me.ID,
		To:      to,
		Kind:    kind,
		ReplyTo: parent.ID,
		Thread:  parent.Thread,
		Files:   o.list("files", "file"),
		Body:    body,
	}
	if err := s.addMessage(m); err != nil {
		return err
	}
	fmt.Fprintf(stdout, "답글 완료: #%d [%s] → %s (대상 #%d)\n", m.ID, m.Kind, toLabel(m.To), parent.ID)

	// 교훈은 기본적으로 원글 작성자의 모델 계열(claude, gpt, gemini …)에 쌓여 다음 세션에도 전달된다.
	if lessons := o.raw("lesson"); len(lessons) > 0 {
		var lessonTo []string
		if len(o.vals["lesson-to"]) > 0 {
			lessonTo = normalizeTargets(s, o.list("lesson-to"), room)
		} else if parent.From != me.ID {
			lessonTo = []string{family(modelOf(parent.From))}
		}
		var ids []string
		for _, text := range lessons {
			lm := &Message{Room: room, From: me.ID, To: lessonTo, Kind: KindLesson, ReplyTo: m.ID, Thread: parent.Thread, Body: text}
			if err := s.addMessage(lm); err != nil {
				return err
			}
			ids = append(ids, "#"+strconv.Itoa(lm.ID))
		}
		fmt.Fprintf(stdout, "교훈 %d개 등록 (방:%s) → %s: %s\n", len(ids), room, toLabel(lessonTo), strings.Join(ids, ", "))
	}
	return touch(s, me)
}

func cmdResolve(args []string) error {
	o, err := parseArgs(args, nil, []string{"as", "body", "body-file"})
	if err != nil {
		return helpOK(err)
	}
	if len(o.pos) != 1 {
		return errors.New("사용법: agora resolve <글번호> --as <내ID> [--body \"처리 요약\"]")
	}
	id, err := parseMsgID(o.pos[0])
	if err != nil {
		return err
	}
	s, err := openStore(o)
	if err != nil {
		return err
	}
	me, err := requireMember(s, o)
	if err != nil {
		return err
	}
	target, err := loadExisting(s, id)
	if err != nil {
		return err
	}
	all, _, err := s.scan(0)
	if err != nil {
		return err
	}
	if r := buildIndex(all).resolved[id]; r != nil {
		fmt.Fprintf(stdout, "이미 해결 처리된 글입니다: #%d (#%d, %s)\n", id, r.ID, r.From)
		return nil
	}
	body, err := readBody(o, false)
	if err != nil {
		return err
	}
	m := &Message{Room: roomOf(*target), From: me.ID, Kind: KindResolve, ReplyTo: id, Thread: target.Thread, Body: body}
	if err := s.addMessage(m); err != nil {
		return err
	}
	if target.Kind == KindLesson {
		fmt.Fprintf(stdout, "교훈 #%d 을 폐기했습니다 (#%d)\n", id, m.ID)
	} else {
		fmt.Fprintf(stdout, "해결 처리: #%d 「%s」 (#%d)\n", id, summaryOf(*target), m.ID)
	}
	return touch(s, me)
}

// cmdAck 는 받은 글에 확인 응답을 남긴다. 본문에는 무엇을 할지 한 줄로 적는다(예: "확인: 바로 시작합니다").
// 확인 응답은 받는 쪽을 깨우지 않으며(isForMe), 같은 글에 두 번 남기지 않는다.
func cmdAck(args []string) error {
	o, err := parseArgs(args, nil, []string{"as", "body", "body-file"})
	if err != nil {
		return helpOK(err)
	}
	const usage = "사용법: agora ack <글번호> [<글번호> ...] --as <내ID> --body \"확인: 무엇을 할지 한 줄\""
	if len(o.pos) == 0 {
		return errors.New(usage)
	}
	var ids []int
	for _, p := range o.pos {
		id, err := parseMsgID(p)
		if err != nil {
			return err
		}
		ids = append(ids, id)
	}
	s, err := openStore(o)
	if err != nil {
		return err
	}
	me, err := requireMember(s, o)
	if err != nil {
		return err
	}
	body, err := readBody(o, false)
	if err != nil {
		return err
	}
	if strings.TrimSpace(body) == "" {
		return errors.New("--body에 무엇을 할지 한 줄로 적으세요 (예: --body \"확인: 바로 시작합니다\")\n" + usage)
	}
	// 대상을 모두 확인한 뒤에 쓴다. 일부만 남기고 실패하면 어디까지 남겼는지 알기 어렵다.
	all, _, err := s.scan(0)
	if err != nil {
		return err
	}
	acked := map[int]int{} // 내가 이미 확인 응답한 글 → 확인 응답 글 번호
	for _, m := range all {
		if m.Kind == KindAck && m.From == me.ID {
			acked[m.ReplyTo] = m.ID
		}
	}
	var targets []*Message
	seen := map[int]bool{}
	for _, id := range ids {
		if seen[id] {
			continue
		}
		seen[id] = true
		t, err := loadExisting(s, id)
		if err != nil {
			return err
		}
		switch {
		case t.From == me.ID:
			return fmt.Errorf("내가 쓴 글(#%d)에는 확인 응답을 남기지 않습니다. 확인 응답은 받은 글에만 남깁니다", id)
		case t.Kind == KindAck || t.Kind == KindResolve:
			return fmt.Errorf("확인 응답·해결 처리 글(#%d, %s)에는 확인 응답을 남기지 않습니다", id, t.Kind)
		case !reaches(*t, me):
			// 다른 참가자에게 온 글(받는 사람을 고른 사용자 지시 등)에 남기면, 받지 않은 지시를 받았다고 표시하게 된다.
			return fmt.Errorf("나에게 온 글이 아닙니다(#%d). 확인 응답은 받은 글에만 남깁니다", id)
		}
		if prev, ok := acked[id]; ok {
			fmt.Fprintf(stdout, "이미 확인 응답을 남긴 글입니다: #%d (#%d). 할 말이 더 있으면 답글을 쓰세요: agora reply %d --as %s --body \"...\"\n", id, prev, id, me.ID)
			continue
		}
		targets = append(targets, t)
	}
	for _, t := range targets {
		m := &Message{Room: roomOf(*t), From: me.ID, To: []string{t.From}, Kind: KindAck, ReplyTo: t.ID, Thread: t.Thread, Body: body}
		if err := s.addMessage(m); err != nil {
			return err
		}
		fmt.Fprintf(stdout, "확인 응답: #%d → #%d 「%s」 (%s)\n", m.ID, t.ID, summaryOf(*t), t.From)
	}
	return touch(s, me)
}

func cmdLesson(args []string) error {
	o, err := parseArgs(args, nil, []string{"as", "to", "body", "body-file", "ref", "room"})
	if err != nil {
		return helpOK(err)
	}
	s, err := openStore(o)
	if err != nil {
		return err
	}
	me, err := requireMember(s, o)
	if err != nil {
		return err
	}
	body, err := readBody(o, true)
	if err != nil {
		return err
	}
	m := &Message{From: me.ID, Kind: KindLesson, Body: body}
	if ref := o.str("ref"); ref != "" {
		rid, err := parseMsgID(ref)
		if err != nil {
			return err
		}
		rm, err := loadExisting(s, rid)
		if err != nil {
			return err
		}
		m.ReplyTo, m.Thread, m.Room = rm.ID, rm.Thread, roomOf(*rm)
	}
	// 방: --room > 참조한 글의 방 > 내가 참가한 방(하나일 때)
	if o.str("room") != "" || m.Room == "" {
		if m.Room, err = postRoom(s, o, me); err != nil {
			return err
		}
	}
	m.To = normalizeTargets(s, o.list("to"), m.Room)
	if err := s.addMessage(m); err != nil {
		return err
	}
	fmt.Fprintf(stdout, "교훈 등록: #%d 방:%s → %s\n", m.ID, m.Room, toLabel(m.To))
	return touch(s, me)
}

// ---------------------------------------------------------------- 읽기

func cmdInbox(args []string) error {
	o, err := parseArgs(args, []string{"peek"}, []string{"as"})
	if err != nil {
		return helpOK(err)
	}
	s, err := openStore(o)
	if err != nil {
		return err
	}
	me, err := requireMember(s, o)
	if err != nil {
		return err
	}
	msgs, safe, err := s.scan(me.Cursor)
	if err != nil {
		return err
	}
	var mine []Message
	for _, m := range msgs {
		if isForMe(m, me) {
			mine = append(mine, m)
		}
	}
	if len(mine) == 0 {
		fmt.Fprintln(stdout, "새 글 없음")
	} else {
		fmt.Fprintf(stdout, "나에게 온 새 글 %d개\n\n", len(mine))
		find := s.lookup()
		key := s.userKey()
		for _, m := range mine {
			printMessage(m, me, find, "", key)
		}
		fmt.Fprintln(stdout, impactHint)
	}
	if !o.flag("peek") && safe > me.Cursor {
		me.Cursor = safe
	}
	return touch(s, me)
}

func cmdWait(args []string) error {
	o, err := parseArgs(args, []string{"background"}, []string{"as", "timeout", "interval"})
	if err != nil {
		return helpOK(err)
	}
	s, err := openStore(o)
	if err != nil {
		return err
	}
	me, err := requireMember(s, o)
	if err != nil {
		return err
	}
	timeout, err := parseDur(o.str("timeout"), 10*time.Minute)
	if err != nil {
		return err
	}
	interval, err := parseDur(o.str("interval"), 2*time.Second)
	if err != nil {
		return err
	}
	if interval < 200*time.Millisecond {
		interval = 200 * time.Millisecond
	}

	// --background 는 작업하면서 띄워 두는 감시다. 참가자 상태를 "대기 중"으로 바꾸지 않아 작업 중 표시가 남는다.
	background := o.flag("background")
	if background && timeout <= 0 {
		// 바로 끝나면 다시 띄우라는 안내를 따라 감시를 끝없이 다시 띄우게 된다.
		return errors.New("--background 감시에는 --timeout 값이 0보다 커야 합니다 (예: --timeout 60m)")
	}
	// 끝날 때 다시 띄울 명령. 같은 방식으로 이어 가도록 --background·--timeout·--interval·--dir 을 옮긴다.
	again := "agora wait --as " + me.ID
	if background {
		again += " --background"
	}
	for _, name := range []string{"timeout", "interval"} {
		if v := strings.TrimSpace(o.str(name)); v != "" {
			again += " --" + name + " " + v
		}
	}
	if d := strings.TrimSpace(o.str("dir")); d != "" {
		again += ` --dir "` + d + `"`
	}

	switch {
	case !background:
		if me, err = s.updateMember(me.ID, func(f *Member) error { f.State = "waiting"; return nil }); err != nil {
			return err
		}
	case me.State == "waiting":
		// 끊긴 대기가 남긴 "대기 중" 상태를 되돌린다. 감시를 띄웠다면 작업 중이다.
		me, err = s.updateMember(me.ID, func(f *Member) error {
			if f.State == "waiting" {
				f.State = "active"
			}
			return nil
		})
		if err != nil {
			return err
		}
	}
	cursor := me.Cursor
	finish := func() error {
		_, err := s.updateMember(me.ID, func(f *Member) error {
			if !background {
				f.State = "active"
			}
			if cursor > f.Cursor {
				f.Cursor = cursor
			}
			return nil
		})
		return err
	}
	sig := make(chan os.Signal, 1)
	signal.Notify(sig, os.Interrupt)
	defer signal.Stop(sig)

	deadline := time.Now().Add(timeout)
	lastTouch := time.Now()
	find := s.lookup()
	for {
		// 백그라운드 감시는 상태를 "대기 중"으로 두지 않으므로, 감시가 살아 있는 동안 접속 중으로 보이게 마지막 활동 시각을 갱신한다.
		// 참가자 파일은 잠금 없이 다시 읽어 쓰므로 같은 참가자의 다른 명령이 그사이 쓴 내용을 덮을 수 있다.
		// 파일이 최근에 바뀌었으면(다른 명령이 이미 활동 시각을 남겼으면) 쓰지 않아 겹칠 기회를 줄인다.
		if background && time.Since(lastTouch) >= backgroundTouchEvery {
			if st, err := os.Stat(s.memberPath(me.ID)); err == nil && time.Since(st.ModTime()) < backgroundTouchEvery {
				lastTouch = st.ModTime()
			} else if _, err := s.updateMember(me.ID, nil); err == nil {
				lastTouch = time.Now()
			}
		}
		// 대기 중에 같은 참가자가 다른 명령(room join, inbox)으로 바꾼 참가 방·읽음 위치를 반영한다.
		if fresh, err := s.loadMember(me.ID); err == nil {
			me = fresh
			if fresh.Cursor > cursor {
				cursor = fresh.Cursor
			}
		}
		msgs, safe, err := s.scan(cursor)
		if err != nil {
			finish()
			return err
		}
		var mine []Message
		for _, m := range msgs {
			if isForMe(m, me) {
				mine = append(mine, m)
			}
		}
		if safe > cursor {
			cursor = safe
		}
		if len(mine) > 0 {
			fmt.Fprintf(stdout, "NEW %d — 나에게 온 새 글 %d개\n\n", len(mine), len(mine))
			key := s.userKey() // 대기 중에 패치로 공개키가 기록될 수 있어 출력할 때 읽는다
			for _, m := range mine {
				printMessage(m, me, find, "", key)
			}
			fmt.Fprintln(stdout, impactHint)
			if background {
				fmt.Fprintf(stdout, "처리한 뒤 감시를 다시 백그라운드로 띄우세요: %s\n", again)
			} else {
				fmt.Fprintf(stdout, "처리한 뒤 다시 대기: %s\n", again)
			}
			return finish()
		}
		if !time.Now().Before(deadline) {
			if background {
				fmt.Fprintf(stdout, "TIMEOUT — %s 동안 새 글 없음. 감시를 다시 백그라운드로 띄우세요: %s\n", timeout, again)
			} else {
				fmt.Fprintf(stdout, "TIMEOUT — %s 동안 새 글 없음. 계속 모니터링하려면: %s\n", timeout, again)
			}
			return finish()
		}
		select {
		case <-sig:
			fmt.Fprintln(stdout, "대기를 중단했습니다.")
			return finish()
		case <-time.After(interval):
		}
	}
}

func lastN(ms []Message, n int) []Message {
	if n > 0 && len(ms) > n {
		return ms[len(ms)-n:]
	}
	return ms
}

func summaryOf(m Message) string {
	if m.Title != "" {
		return m.Title
	}
	return firstLine(m.Body, 60)
}

// deliverableTo 는 열린 글 목록에 이 글을 보여 줄지 정한다. 사용자 지시는 나에게 전달되는 것(받는 사람이 all 이거나
// 나를 포함)만 보여 주고, 다른 참가자에게 온 지시는 내 할 일로 오해하지 않도록 뺀다. 그 밖의 글은 모두 보여 준다.
func deliverableTo(msg Message, me *Member) bool {
	return msg.Kind != KindDirective || reaches(msg, me)
}

func printListLine(m Message, ix *boardIndex, key string) {
	switch m.Kind {
	case KindWork, KindQuestion, KindNote, KindDirective:
		if m.ReplyTo == 0 {
			status := "열림"
			if ix.resolved[m.ID] != nil {
				status = "해결"
			}
			// 사용자 지시는 누구에게 온 것인지 알 수 있게 받는 사람을 함께 보여 준다.
			to := ""
			if m.Kind == KindDirective {
				to = " → " + toLabel(m.To)
			}
			fmt.Fprintf(stdout, "  #%d [%s] 방:%s · %s · 피드백 %d · 답글 %d | %s — %s%s · %s\n",
				m.ID, kindLabel(m, key), roomOf(m), status, ix.feedback[m.ID], ix.replies[m.ID], summaryOf(m), m.From, to, shortTime(m.Time))
			return
		}
	}
	re := ""
	if m.ReplyTo != 0 {
		re = fmt.Sprintf(" (re #%d)", m.ReplyTo)
	}
	fmt.Fprintf(stdout, "  #%d [%s] 방:%s%s %s → %s | %s · %s\n", m.ID, kindLabel(m, key), roomOf(m), re, m.From, toLabel(m.To), summaryOf(m), shortTime(m.Time))
}

func filterMsgs(ms []Message, keep func(Message) bool) []Message {
	var out []Message
	for _, m := range ms {
		if keep(m) {
			out = append(out, m)
		}
	}
	return out
}

func cmdList(args []string) error {
	o, err := parseArgs(args, []string{"open", "all"}, []string{"limit", "kind", "from", "room", "as"})
	if err != nil {
		return helpOK(err)
	}
	s, err := openStore(o)
	if err != nil {
		return err
	}
	keep, _, err := roomScope(s, o)
	if err != nil {
		return err
	}
	limit := 20
	if v := o.str("limit"); v != "" {
		if limit, err = strconv.Atoi(v); err != nil || limit <= 0 {
			return fmt.Errorf("--limit 은 양의 정수여야 합니다: %q", v)
		}
	}
	all, _, err := s.scan(0)
	if err != nil {
		return err
	}
	ix := buildIndex(all) // 해결 상태·답글 수는 모든 방의 글로 계산한다
	key := s.userKey()
	scoped := filterMsgs(all, keep)
	if o.flag("all") {
		if len(scoped) == 0 {
			fmt.Fprintln(stdout, "글이 없습니다.")
		}
		for _, m := range lastN(scoped, limit) {
			printListLine(m, ix, key)
		}
		return nil
	}
	kind := strings.ToLower(o.str("kind"))
	from := strings.ToLower(o.str("from"))
	var roots []Message
	for _, m := range scoped {
		if m.ReplyTo != 0 || (m.Kind != KindWork && m.Kind != KindQuestion && m.Kind != KindNote && m.Kind != KindDirective) {
			continue
		}
		if o.flag("open") && ix.resolved[m.ID] != nil {
			continue
		}
		if kind != "" && m.Kind != kind {
			continue
		}
		if from != "" {
			author := Member{ID: m.From, Model: modelOf(m.From)}
			if !author.Matches(from) {
				continue
			}
		}
		roots = append(roots, m)
	}
	if len(roots) == 0 {
		fmt.Fprintln(stdout, "조건에 맞는 글이 없습니다.")
	}
	for _, m := range lastN(roots, limit) {
		printListLine(m, ix, key)
	}
	lessons := 0
	for _, m := range scoped {
		if m.Kind == KindLesson && ix.resolved[m.ID] == nil {
			lessons++
		}
	}
	if lessons > 0 {
		fmt.Fprintf(stdout, "\n유효한 교훈 %d개 (agora lessons --all)\n", lessons)
	}
	return nil
}

func cmdShow(args []string) error {
	o, err := parseArgs(args, nil, nil)
	if err != nil {
		return helpOK(err)
	}
	if len(o.pos) != 1 {
		return errors.New("사용법: agora show <글번호>")
	}
	id, err := parseMsgID(o.pos[0])
	if err != nil {
		return err
	}
	s, err := openStore(o)
	if err != nil {
		return err
	}
	target, err := loadExisting(s, id)
	if err != nil {
		return err
	}
	all, _, err := s.scan(0)
	if err != nil {
		return err
	}
	ix := buildIndex(all)
	find := func(id int) *Message { return ix.byID[id] }
	key := s.userKey()
	depth := map[int]int{}
	for _, m := range all {
		if m.Thread != target.Thread {
			continue
		}
		d := 0
		if m.ReplyTo != 0 {
			d = depth[m.ReplyTo] + 1
			if d > 6 {
				d = 6
			}
		}
		depth[m.ID] = d
		printMessage(m, nil, find, strings.Repeat("    ", d), key)
	}
	if root := ix.byID[target.Thread]; root != nil && root.ReplyTo == 0 {
		if r := ix.resolved[root.ID]; r != nil {
			fmt.Fprintf(stdout, "상태: 해결 (#%d, %s)\n", r.ID, r.From)
		} else {
			fmt.Fprintln(stdout, "상태: 열림")
		}
	}
	return nil
}

// activeLessonsFor 는 폐기되지 않은 교훈 중 target 에게 닿는(방·대상이 맞는) 교훈을 고른다.
// target 이 nil 이면 모든 교훈, keep 이 있으면 그 조건(방 필터)도 적용한다.
func activeLessonsFor(all []Message, ix *boardIndex, target *Member, keep func(Message) bool) []Message {
	var out []Message
	for _, m := range all {
		if m.Kind != KindLesson || ix.resolved[m.ID] != nil {
			continue
		}
		if keep != nil && !keep(m) {
			continue
		}
		if target == nil || reaches(m, target) {
			out = append(out, m)
		}
	}
	return out
}

func cmdLessons(args []string) error {
	o, err := parseArgs(args, []string{"all"}, []string{"as", "for", "room"})
	if err != nil {
		return helpOK(err)
	}
	s, err := openStore(o)
	if err != nil {
		return err
	}
	var target *Member
	label := "전체"
	switch {
	case o.flag("all"):
	case o.str("as") != "":
		if target, err = requireMember(s, o); err != nil {
			return err
		}
		label = target.ID
	case o.str("for") != "":
		t := strings.ToLower(strings.TrimSpace(o.str("for")))
		if m, err := s.loadMember(t); err == nil {
			target = m
		} else {
			// 참가자가 아닌 모델·계열 표기는 모든 방의 교훈에서 찾는다(--room 으로 좁힐 수 있다).
			target = &Member{ID: t, Model: modelOf(t), Rooms: []string{RoomAll}}
		}
		label = t
	default:
		return errors.New("--as <내ID>, --for <대상>, --all 중 하나를 지정하세요")
	}
	var keep func(Message) bool
	if o.str("room") != "" {
		var roomLabel string
		if keep, roomLabel, err = roomScope(s, o); err != nil {
			return err
		}
		label += " · " + roomLabel
	}
	all, _, err := s.scan(0)
	if err != nil {
		return err
	}
	ix := buildIndex(all)
	lessons := activeLessonsFor(all, ix, target, keep)
	if len(lessons) == 0 {
		fmt.Fprintf(stdout, "유효한 교훈이 없습니다 (%s)\n", label)
		return nil
	}
	fmt.Fprintf(stdout, "유효한 교훈 %d개 (%s) — 작업할 때 지키세요\n", len(lessons), label)
	for _, m := range lessons {
		src := ""
		if m.ReplyTo != 0 {
			src = fmt.Sprintf(", #%d 에서", m.ReplyTo)
		}
		fmt.Fprintf(stdout, "  - #%d %s\n      (방:%s → %s · %s%s · %s)\n", m.ID, indentLines(m.Body, "        ")[8:], roomOf(m), toLabel(m.To), m.From, src, shortTime(m.Time))
	}
	fmt.Fprintln(stdout, "\n더 이상 맞지 않는 교훈은 agora resolve <번호> --as <내ID> --body \"폐기 이유\" 로 폐기합니다.")
	return nil
}

func cmdWatch(args []string) error {
	o, err := parseArgs(args, nil, []string{"last", "interval", "room"})
	if err != nil {
		return helpOK(err)
	}
	s, err := openStore(o)
	if err != nil {
		return err
	}
	keep, scopeLabel, err := roomScope(s, o)
	if err != nil {
		return err
	}
	last := 10
	if v := o.str("last"); v != "" {
		if last, err = strconv.Atoi(v); err != nil || last < 0 {
			return fmt.Errorf("--last 는 0 이상의 정수여야 합니다: %q", v)
		}
	}
	interval, err := parseDur(o.str("interval"), 2*time.Second)
	if err != nil {
		return err
	}
	if interval < 200*time.Millisecond {
		interval = 200 * time.Millisecond
	}
	all, cursor, err := s.scan(0)
	if err != nil {
		return err
	}
	fmt.Fprintf(stdout, "agora 게시판 보기 — %s · %s (Ctrl+C 로 종료)\n\n", s.Root, scopeLabel)
	find := s.lookup()
	key := s.userKey()
	if last > 0 {
		for _, m := range lastN(filterMsgs(all, keep), last) {
			printMessage(m, nil, find, "", key)
		}
	}
	sig := make(chan os.Signal, 1)
	signal.Notify(sig, os.Interrupt)
	defer signal.Stop(sig)
	for {
		select {
		case <-sig:
			return nil
		case <-time.After(interval):
		}
		msgs, safe, err := s.scan(cursor)
		if err != nil {
			return err
		}
		if shown := filterMsgs(msgs, keep); len(shown) > 0 {
			key = s.userKey() // 오래 켜 둔 동안 패치로 공개키가 기록될 수 있어 새 글마다 다시 읽는다
			for _, m := range shown {
				printMessage(m, nil, find, "", key)
			}
		}
		cursor = safe
	}
}

func cmdProtocol(args []string) error {
	o, err := parseArgs(args, nil, []string{"as"})
	if err != nil {
		return helpOK(err)
	}
	text := protocolText
	if id := strings.TrimSpace(o.str("as")); id != "" {
		text = strings.ReplaceAll(text, "<내ID>", id)
	}
	fmt.Fprint(stdout, text)
	return nil
}
