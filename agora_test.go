package main

import (
	"bytes"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"sync"
	"testing"
	"time"
)

func newTestStore(t *testing.T) (*Store, string) {
	t.Helper()
	dir := t.TempDir()
	s, err := initStore(dir)
	if err != nil {
		t.Fatal(err)
	}
	return s, dir
}

// 여러 세션이 동시에 글을 써도 번호가 겹치거나 글이 사라지지 않아야 한다.
func TestConcurrentPostsGetUniqueIDs(t *testing.T) {
	s, _ := newTestStore(t)
	const workers, per = 8, 25
	var wg sync.WaitGroup
	errs := make(chan error, workers*per)
	for w := 0; w < workers; w++ {
		wg.Add(1)
		go func(w int) {
			defer wg.Done()
			for i := 0; i < per; i++ {
				m := &Message{From: "a@1", Kind: KindNote, Body: "x"}
				if err := s.addMessage(m); err != nil {
					errs <- err
				}
			}
		}(w)
	}
	wg.Wait()
	close(errs)
	for err := range errs {
		t.Fatal(err)
	}
	all, safe, err := s.scan(0)
	if err != nil {
		t.Fatal(err)
	}
	if len(all) != workers*per || safe != workers*per {
		t.Fatalf("글 %d개·safe %d, 기대 %d", len(all), safe, workers*per)
	}
	for i, m := range all {
		if m.ID != i+1 {
			t.Fatalf("번호가 연속되지 않음: %d번째 글 ID=%d", i, m.ID)
		}
	}
}

// 번호만 예약되고 아직 쓰이지 않은 글 앞에서 멈춰야, 늦게 완성된 글을 읽음 처리로 건너뛰지 않는다.
func TestScanStopsAtPendingGap(t *testing.T) {
	s, _ := newTestStore(t)
	if err := s.addMessage(&Message{From: "a@1", Kind: KindNote, Body: "1"}); err != nil {
		t.Fatal(err)
	}
	gap, err := s.reserveID() // 2번: 작성 중 상태
	if err != nil {
		t.Fatal(err)
	}
	if err := s.addMessage(&Message{From: "a@1", Kind: KindNote, Body: "3"}); err != nil {
		t.Fatal(err)
	}
	msgs, safe, _ := s.scan(0)
	if len(msgs) != 1 || safe != 1 {
		t.Fatalf("작성 중인 글 앞에서 멈춰야 함: 글 %d개, safe=%d", len(msgs), safe)
	}
	// 유예 시간이 지나면 실패한 예약으로 보고 건너뛴다.
	old := time.Now().Add(-2 * pendingGrace)
	if err := os.Chtimes(filepath.Join(s.Root, seqSubdir, fmtID(gap)), old, old); err != nil {
		t.Fatal(err)
	}
	msgs, safe, _ = s.scan(0)
	if len(msgs) != 2 || safe != 3 {
		t.Fatalf("유예 후 건너뛰어야 함: 글 %d개, safe=%d", len(msgs), safe)
	}
}

func TestIsForMe(t *testing.T) {
	a := &Member{ID: "claude-opus-5.5@aaaa", Model: "claude-opus-5.5"}
	b := &Member{ID: "gpt-5.1-codex@bbbb", Model: "gpt-5.1-codex"}
	cases := []struct {
		name string
		msg  Message
		me   *Member
		want bool
	}{
		{"모두에게 간 글은 남이 받음", Message{From: a.ID, Kind: KindWork}, b, true},
		{"내가 쓴 글은 안 받음", Message{From: a.ID, Kind: KindWork}, a, false},
		{"계열 지정", Message{From: b.ID, To: []string{"claude"}, Kind: KindFeedback}, a, true},
		{"정확한 모델 지정", Message{From: b.ID, To: []string{"claude-opus-5.5"}, Kind: KindFeedback}, a, true},
		{"ID 지정", Message{From: a.ID, To: []string{b.ID}, Kind: KindFeedback}, b, true},
		{"다른 대상", Message{From: a.ID, To: []string{"gemini"}, Kind: KindWork}, b, false},
		{"접두어만 겹치는 모델은 아님", Message{From: a.ID, To: []string{"gpt-5"}, Kind: KindWork}, &Member{ID: "gpt-50@x", Model: "gpt-50"}, false},
		{"해결 처리는 깨우지 않음", Message{From: a.ID, Kind: KindResolve}, b, false},
		// 방: 방 정보가 없는 글·참가자는 main 으로 본다(이전 버전 게시판 호환).
		{"다른 방의 글은 안 받음", Message{From: a.ID, Room: "seo", Kind: KindWork}, b, false},
		{"main 방 글은 방 정보 없는 참가자가 받음", Message{From: a.ID, Room: RoomMain, Kind: KindWork}, b, true},
		{"모든 방 공지는 받음", Message{From: a.ID, Room: RoomAll, Kind: KindNote}, b, true},
		{"내 ID 를 정확히 지정하면 다른 방이어도 받음", Message{From: a.ID, Room: "seo", To: []string{b.ID}, Kind: KindAnswer}, b, true},
		{"계열 지정은 방을 넘지 않음", Message{From: a.ID, Room: "seo", To: []string{"gpt"}, Kind: KindFeedback}, b, false},
		{"모든 방 참가자는 어느 방 글이든 받음", Message{From: a.ID, Room: "perf", Kind: KindWork}, &Member{ID: "human@me", Model: "human", Rooms: []string{RoomAll}}, true},
	}
	for _, c := range cases {
		if got := isForMe(c.msg, c.me); got != c.want {
			t.Errorf("%s: got %v want %v", c.name, got, c.want)
		}
	}
}

func TestNormalizeAndFamily(t *testing.T) {
	if got := normalizeToken(" Claude Opus 5.5 "); got != "claude-opus-5.5" {
		t.Errorf("normalizeToken = %q", got)
	}
	if got := normalizeToken("../../etc"); got != "etc" {
		t.Errorf("경로 문자 제거 실패: %q", got)
	}
	for model, want := range map[string]string{"claude-opus-5.5": "claude", "gpt-5.1-codex": "gpt", "gemini-2.5-pro": "gemini", "o3": "o3"} {
		if got := family(model); got != want {
			t.Errorf("family(%q) = %q, want %q", model, got, want)
		}
	}
}

func TestLoadMemberRejectsPathTraversal(t *testing.T) {
	s, _ := newTestStore(t)
	for _, id := range []string{"../x@y", `a@..\..\b`, "noat", "A@B"} {
		if _, err := s.loadMember(id); err == nil || !strings.Contains(err.Error(), "형식") {
			t.Errorf("%q 는 형식 오류여야 함: %v", id, err)
		}
	}
}

func TestDecodeText(t *testing.T) {
	utf16le := []byte{0xFF, 0xFE, 0x5C, 0xD5, 0x00, 0xAE, 0x0D, 0x00, 0x0A, 0x00} // "한글\r\n"
	if got, err := decodeText(utf16le); err != nil || got != "한글" {
		t.Errorf("UTF-16LE: %q %v", got, err)
	}
	if got, err := decodeText(append([]byte{0xEF, 0xBB, 0xBF}, []byte("a\r\nb\r\n")...)); err != nil || got != "a\nb" {
		t.Errorf("UTF-8 BOM/CRLF: %q %v", got, err)
	}
	if _, err := decodeText([]byte{0xC7, 0xD1}); err == nil { // CP949 "한"
		t.Error("UTF-8 이 아닌 입력은 오류여야 함")
	}
}

func TestUpsertBlockKeepsContentAndIsIdempotent(t *testing.T) {
	dir := t.TempDir()
	p := filepath.Join(dir, "CLAUDE.md")
	orig := "# 프로젝트\r\n\r\n기존 규칙\r\n"
	if err := os.WriteFile(p, []byte(orig), 0o644); err != nil {
		t.Fatal(err)
	}
	block := markerStart + "\n내용\n" + markerEnd
	if st, err := upsertBlock(p, block); err != nil || st != "추가" {
		t.Fatalf("첫 추가: %s %v", st, err)
	}
	if st, err := upsertBlock(p, block); err != nil || st != "변경 없음" {
		t.Fatalf("두 번째는 변경 없음이어야 함: %s %v", st, err)
	}
	if st, err := upsertBlock(p, markerStart+"\n새 내용\n"+markerEnd); err != nil || st != "갱신" {
		t.Fatalf("갱신: %s %v", st, err)
	}
	data, _ := os.ReadFile(p)
	s := string(data)
	if !strings.HasPrefix(s, orig) {
		t.Errorf("기존 내용이 보존되지 않음: %q", s)
	}
	if strings.Count(s, markerStart) != 1 || !strings.Contains(s, "새 내용\r\n") || strings.Contains(s, "\n내용") {
		t.Errorf("블록이 하나만, CRLF 로 갱신되어야 함: %q", s)
	}
	if strings.Contains(strings.ReplaceAll(s, "\r\n", ""), "\n") {
		t.Errorf("줄바꿈이 섞임: %q", s)
	}
	// 블록이 짧아지면 파일 끝에 이전 내용이 남지 않아야 한다.
	if st, err := upsertBlock(p, block); err != nil || st != "갱신" {
		t.Fatalf("줄이는 갱신: %s %v", st, err)
	}
	if data, _ := os.ReadFile(p); string(data) != orig+"\r\n"+strings.ReplaceAll(block, "\n", "\r\n")+"\r\n" {
		t.Errorf("줄이는 갱신 결과가 다름: %q", data)
	}
	// 블록이 이미 최신이면 쓰기용으로 열지 않으므로 읽기 전용 파일도 "변경 없음"이어야 한다.
	if err := os.Chmod(p, 0o444); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { os.Chmod(p, 0o644) })
	if st, err := upsertBlock(p, block); err != nil || st != "변경 없음" {
		t.Fatalf("읽기 전용 파일의 최신 블록: %s %v", st, err)
	}
}

// 지침 파일 하나를 갱신하지 못해도 나머지 파일은 처리하고, 실패한 파일을 오류로 알려야 한다.
func TestInitAgentFilesContinuesAfterFailure(t *testing.T) {
	dir := t.TempDir()
	if err := os.Mkdir(filepath.Join(dir, "AGENTS.md"), 0o755); err != nil { // 파일 자리에 디렉터리를 두어 실패를 만든다
		t.Fatal(err)
	}
	var out bytes.Buffer
	stdout = &out
	defer func() { stdout = os.Stdout }()
	err := cmdInit([]string{"--dir", dir, "--agent-files"})
	if err == nil || !strings.Contains(err.Error(), "AGENTS.md 갱신 실패") {
		t.Fatalf("AGENTS.md 실패가 오류로 나와야 함: %v", err)
	}
	for _, name := range []string{"CLAUDE.md", "GEMINI.md"} {
		data, rerr := os.ReadFile(filepath.Join(dir, name))
		if rerr != nil || !strings.Contains(string(data), markerStart) {
			t.Errorf("%s 는 처리되어야 함: %v", name, rerr)
		}
	}
	if !strings.Contains(out.String(), "AGENTS.md: 실패") {
		t.Errorf("실패한 파일이 출력에 표시되어야 함: %s", out.String())
	}
}

func TestParseRoomName(t *testing.T) {
	for raw, want := range map[string]string{"SEO": "seo", "SEO/GEO": "seo-geo", " perf_v2 ": "perf_v2", `..\..\x`: "x"} {
		if got, err := parseRoomName(raw, false); err != nil || got != want {
			t.Errorf("parseRoomName(%q) = %q, %v (기대 %q)", raw, got, err, want)
		}
	}
	for _, raw := range []string{"", "한글방", "..", "all", "*", "con", "nul.txt", strings.Repeat("a", 41)} {
		if got, err := parseRoomName(raw, false); err == nil {
			t.Errorf("parseRoomName(%q) 는 오류여야 함: %q", raw, got)
		}
	}
	if got, err := parseRoomName("*", true); err != nil || got != RoomAll {
		t.Errorf("allowAll 이면 * 는 all: %q %v", got, err)
	}
}

// 백그라운드 wait 처럼 오래 도는 명령이 시작 때 읽은 참가자 정보로 저장해도,
// 그사이 다른 명령이 바꾼 참가 방과 더 앞선 읽음 위치를 되돌리지 않아야 한다.
func TestTouchKeepsConcurrentMemberChanges(t *testing.T) {
	s, _ := newTestStore(t)
	if err := s.saveMember(&Member{ID: "a@1", Model: "a", Rooms: []string{RoomMain}, Cursor: 3}); err != nil {
		t.Fatal(err)
	}
	stale, _ := s.loadMember("a@1")
	if _, err := s.updateMember("a@1", func(f *Member) error { f.Rooms = append(f.Rooms, "seo"); f.Cursor = 9; return nil }); err != nil {
		t.Fatal(err)
	}
	stale.Cursor = 5
	if err := touch(s, stale); err != nil {
		t.Fatal(err)
	}
	got, _ := s.loadMember("a@1")
	if strings.Join(got.Rooms, ",") != "main,seo" || got.Cursor != 9 {
		t.Fatalf("다른 명령의 변경이 덮어써짐: rooms=%v cursor=%d", got.Rooms, got.Cursor)
	}
}

// runCLI 는 명령을 실행하고 표준 출력을 돌려준다.
func runCLI(t *testing.T, dir string, args ...string) string {
	t.Helper()
	out, err := runCLIErr(dir, args...)
	if err != nil {
		t.Fatalf("agora %s: %v\n%s", strings.Join(args, " "), err, out)
	}
	return out
}

// runCLIErr 는 실패가 예상되는 명령용이다. 표준 출력과 오류를 돌려준다.
func runCLIErr(dir string, args ...string) (string, error) {
	var buf bytes.Buffer
	stdout = &buf
	defer func() { stdout = os.Stdout }()
	err := run(append(args, "--dir", dir))
	return buf.String(), err
}

func mustContain(t *testing.T, what, out string, subs ...string) {
	t.Helper()
	for _, sub := range subs {
		if !strings.Contains(out, sub) {
			t.Fatalf("%s: %q 가 없음\n%s", what, sub, out)
		}
	}
}

func mustNotContain(t *testing.T, what, out string, subs ...string) {
	t.Helper()
	for _, sub := range subs {
		if strings.Contains(out, sub) {
			t.Fatalf("%s: %q 가 있으면 안 됨\n%s", what, sub, out)
		}
	}
}

func mustFail(t *testing.T, what, dir, wantErr string, args ...string) {
	t.Helper()
	_, err := runCLIErr(dir, args...)
	if err == nil || !strings.Contains(err.Error(), wantErr) {
		t.Fatalf("%s: 오류 %q 를 기대했으나 %v", what, wantErr, err)
	}
}

// 같은 디렉터리에서 SEO 방과 성능 방이 따로 대화하고, 방을 넘는 질문·공지는 필요한 곳에만 닿는 흐름.
func TestRoomsSeparateTopics(t *testing.T) {
	dir := t.TempDir()
	errBuf := &bytes.Buffer{}
	stderr = errBuf
	defer func() { stderr = os.Stderr }()
	runCLI(t, dir, "init")

	// 방은 명시적으로 만든다(오타로 방이 갈라지지 않게). 새 방에는 주제가 필요하다.
	mustFail(t, "없는 방 참가", dir, "agora room create seo", "join", "--model", "claude", "--session", "x", "--room", "seo")
	mustFail(t, "주제 없는 새 방", dir, "--topic", "room", "create", "seo")
	mustFail(t, "예약어 방", dir, "예약어", "room", "create", "all", "--topic", "x")
	mustContain(t, "room create", runCLI(t, dir, "room", "create", "SEO", "--topic", "SEO/GEO 메타데이터"), "방을 만들었습니다: seo — SEO/GEO 메타데이터")
	runCLI(t, dir, "room", "create", "perf", "--topic", "성능 개선")

	a := joinAs(t, dir, "--model", "claude-opus-5.5", "--session", "a1", "--room", "seo", "--focus", "SEO")
	b := joinAs(t, dir, "--model", "gpt-5.1-codex", "--session", "b1", "--room", "seo")
	c := joinAs(t, dir, "--model", "gemini-2.5-pro", "--session", "c1", "--room", "perf")
	out := runCLI(t, dir, "join", "--model", "claude-sonnet-5.5", "--session", "d1", "--room", "perf")
	d := "claude-sonnet-5.5@d1"
	mustContain(t, "join 출력", out, "방: perf(성능 개선)", "같은 방 참가자 2명", "다른 방: main(기본 방), seo(SEO/GEO 메타데이터)")

	// #1 seo 방 작업은 같은 방의 b 만 받는다.
	mustContain(t, "post", runCLI(t, dir, "post", "--as", a, "--kind", "work", "--title", "메타데이터 정비", "--body", "title·OG"), "게시 완료: #1 [work] 방:seo → all")
	mustContain(t, "b inbox", runCLI(t, dir, "inbox", "--as", b), "=== #1 [work] 방:seo", "메타데이터 정비")
	mustContain(t, "c inbox", runCLI(t, dir, "inbox", "--as", c), "새 글 없음")

	// #2 perf 방 작업은 perf 방의 d 만 받는다(같은 claude 계열이어도 seo 방의 a 는 받지 않음).
	runCLI(t, dir, "post", "--as", c, "--kind", "work", "--title", "이미지 지연 로딩", "--body", "loading=lazy")
	mustContain(t, "a inbox", runCLI(t, dir, "inbox", "--as", a), "새 글 없음")
	mustContain(t, "d inbox", runCLI(t, dir, "inbox", "--as", d), "이미지 지연 로딩")

	// #3 피드백, #4 교훈은 원글의 방(seo)에 남는다. 다른 방의 claude 세션(d)에는 교훈이 가지 않는다.
	mustContain(t, "reply", runCLI(t, dir, "reply", "1", "--as", b, "--body", "[필수] og:image 누락", "--lesson", "OG 태그도 확인한다"), "교훈 1개 등록 (방:seo) → claude")
	mustContain(t, "a lessons", runCLI(t, dir, "lessons", "--as", a), "유효한 교훈 1개", "방:seo")
	mustContain(t, "d lessons", runCLI(t, dir, "lessons", "--as", d), "유효한 교훈이 없습니다")
	mustContain(t, "d inbox", runCLI(t, dir, "inbox", "--as", d), "새 글 없음")
	mustContain(t, "lessons --for", runCLI(t, dir, "lessons", "--for", "claude", "--room", "perf"), "유효한 교훈이 없습니다")

	// #5 모든 방 공지는 모두가 받는다.
	runCLI(t, dir, "post", "--as", a, "--room", "all", "--kind", "note", "--title", "Header.tsx 수정 중", "--body", "공통 컴포넌트")
	mustContain(t, "c 공지", runCLI(t, dir, "inbox", "--as", c), "=== #5 [note] 방:all", "Header.tsx 수정 중")

	// #6 다른 방(seo)에 질문하면 #7 답은 방과 관계없이 질문자 ID 로 돌아온다.
	runCLI(t, dir, "post", "--as", c, "--room", "seo", "--kind", "question", "--title", "OG 이미지 크기?", "--body", "권장 크기?")
	mustContain(t, "a 가 질문 받음", runCLI(t, dir, "inbox", "--as", a), "og:image 누락", "OG 이미지 크기?")
	mustContain(t, "answer", runCLI(t, dir, "reply", "6", "--as", a, "--body", "1200x630"), "[answer] → "+c)
	mustContain(t, "c 가 답 받음", runCLI(t, dir, "inbox", "--as", c), "1200x630")
	out = runCLI(t, dir, "inbox", "--as", d)
	mustContain(t, "d 는 모든 방 공지만 받음", out, "Header.tsx 수정 중")
	mustNotContain(t, "d 는 seo 방 글 못 받음", out, "OG 이미지 크기?", "1200x630")

	// 계열 대상이 그 방에 없으면 경고한다.
	errBuf.Reset()
	runCLI(t, dir, "post", "--as", a, "--kind", "question", "--to", "gemini", "--title", "q", "--body", "?")
	mustContain(t, "방 밖 대상 경고", errBuf.String(), `"gemini" 에 해당하는 참가자가 방 seo 에 없어`)

	// 여러 방에 참가하면 글을 올릴 방을 지정해야 한다.
	mustContain(t, "room join", runCLI(t, dir, "room", "join", "perf", "--as", a), "방 참가: perf(성능 개선)", "이미지 지연 로딩")
	mustFail(t, "방 미지정", dir, "--room <방> 이 필요합니다", "post", "--as", a, "--kind", "note", "--title", "t", "--body", "x")
	mustFail(t, "방 여러 개 지정", dir, "방 하나에만", "post", "--as", a, "--room", "seo,perf", "--kind", "note", "--title", "t", "--body", "x")
	runCLI(t, dir, "room", "leave", "seo", "--as", a)
	mustFail(t, "마지막 방", dir, "마지막 방", "room", "leave", "perf", "--as", a)
	mustFail(t, "참가 안 한 방", dir, "참가한 방이 아닙니다", "room", "leave", "seo", "--as", a)

	// 목록·참가자·방 현황
	out = runCLI(t, dir, "list", "--room", "perf")
	mustContain(t, "list --room perf", out, "이미지 지연 로딩", "Header.tsx")
	mustNotContain(t, "list --room perf", out, "메타데이터 정비")
	out = runCLI(t, dir, "list", "--as", b)
	mustContain(t, "list --as b", out, "메타데이터 정비", "OG 이미지 크기?")
	mustNotContain(t, "list --as b", out, "이미지 지연 로딩")
	out = runCLI(t, dir, "who", "--room", "seo")
	mustContain(t, "who --room seo", out, b)
	mustNotContain(t, "who --room seo", out, c, a)
	out = runCLI(t, dir, "rooms")
	mustContain(t, "rooms", out, "방 3개", "main", "seo   SEO/GEO 메타데이터 · 참가 1 · 열린 글 3", "perf  성능 개선 · 참가 3", "모든 방 공지 1개")

	// 재참가하며 --room 을 주면 참가 방을 바꾼다.
	mustContain(t, "rejoin", runCLI(t, dir, "join", "--model", "gpt-5.1-codex", "--session", "b1", "--room", "perf"), "재참가", "방: perf(성능 개선)")
}

var idRe = regexp.MustCompile(`참가 완료: (\S+)`)

func joinAs(t *testing.T, dir string, args ...string) string {
	t.Helper()
	out := runCLI(t, dir, append([]string{"join"}, args...)...)
	m := idRe.FindStringSubmatch(out)
	if m == nil {
		t.Fatalf("join 출력에서 ID 를 찾지 못함:\n%s", out)
	}
	return m[1]
}

// A 가 SEO 작업을 올리고 B 가 피드백(교훈 포함)하고, A 가 반영 후 해결 처리하는 흐름.
func TestFeedbackFlow(t *testing.T) {
	dir := t.TempDir()
	stderr = &bytes.Buffer{}
	defer func() { stderr = os.Stderr }()
	runCLI(t, dir, "init")

	a := joinAs(t, dir, "--model", "claude-opus-5.5", "--session", "aaaa1111-2222", "--focus", "SEO/GEO")
	b := joinAs(t, dir, "--model", "GPT 5.1 Codex", "--session", "bbbb", "--focus", "성능")
	if a != "claude-opus-5.5@aaaa1111" || b != "gpt-5.1-codex@bbbb" {
		t.Fatalf("ID 형식: %s, %s", a, b)
	}

	out := runCLI(t, dir, "post", "--as", a, "--kind", "work", "--title", "SEO/GEO 메타데이터 정비",
		"--files", "web/index.html,web/robots.txt", "--body", "목적: 검색 노출\n변경: title·description·JSON-LD 추가")
	if !strings.Contains(out, "게시 완료: #1 [work] 방:main → all") {
		t.Fatalf("post 출력: %s", out)
	}

	// 작성자 자신은 깨어나지 않고, B 는 바로 받는다.
	if out := runCLI(t, dir, "inbox", "--as", a); !strings.Contains(out, "새 글 없음") {
		t.Fatalf("A 는 자기 글을 받으면 안 됨: %s", out)
	}
	out = runCLI(t, dir, "wait", "--as", b, "--timeout", "3s", "--interval", "200ms")
	if !strings.HasPrefix(out, "NEW 1") || !strings.Contains(out, "SEO/GEO 메타데이터 정비") || !strings.Contains(out, "agora reply 1 --as "+b+" --kind feedback") {
		t.Fatalf("B 의 wait 출력: %s", out)
	}
	if out := runCLI(t, dir, "inbox", "--as", b); !strings.Contains(out, "새 글 없음") {
		t.Fatalf("wait 후에는 읽음 처리돼야 함: %s", out)
	}

	out = runCLI(t, dir, "reply", "1", "--as", b, "--body", "[필수] og:image 누락",
		"--lesson", "SEO 변경 시 Open Graph 태그도 함께 확인한다", "--lesson", "LCP 이미지에는 lazy 를 쓰지 않는다")
	if !strings.Contains(out, "답글 완료: #2 [feedback] → "+a) || !strings.Contains(out, "교훈 2개 등록 (방:main) → claude") {
		t.Fatalf("reply 출력: %s", out)
	}

	out = runCLI(t, dir, "wait", "--as", a, "--timeout", "3s", "--interval", "200ms")
	if !strings.HasPrefix(out, "NEW 3") || !strings.Contains(out, "agora resolve 1 --as "+a) {
		t.Fatalf("A 는 피드백과 교훈 2개를 받아야 함: %s", out)
	}

	// 교훈은 다음 Claude 세션에도 적용된다.
	c := joinAs(t, dir, "--model", "claude-sonnet-5.5", "--session", "cccc")
	if out := runCLI(t, dir, "lessons", "--as", c); !strings.Contains(out, "유효한 교훈 2개") {
		t.Fatalf("새 Claude 세션도 교훈을 받아야 함: %s", out)
	}
	if out := runCLI(t, dir, "lessons", "--as", b); !strings.Contains(out, "유효한 교훈이 없습니다") {
		t.Fatalf("GPT 에게는 Claude 대상 교훈이 없어야 함: %s", out)
	}

	runCLI(t, dir, "reply", "2", "--as", a, "--body", "og:image 추가함")
	if out := runCLI(t, dir, "resolve", "1", "--as", a, "--body", "피드백 반영 완료"); !strings.Contains(out, "해결 처리: #1 「SEO/GEO 메타데이터 정비」") {
		t.Fatalf("resolve 출력: %s", out)
	}
	// 해결 처리 글은 아무도 깨우지 않고, A 의 답글만 B 에게 간다.
	out = runCLI(t, dir, "inbox", "--as", b)
	if !strings.Contains(out, "새 글 1개") || !strings.Contains(out, "og:image 추가함") {
		t.Fatalf("B inbox: %s", out)
	}

	out = runCLI(t, dir, "list")
	if !strings.Contains(out, "#1 [work] 방:main · 해결 · 피드백 1 · 답글 1") {
		t.Fatalf("list 출력: %s", out)
	}
	if out := runCLI(t, dir, "list", "--open"); !strings.Contains(out, "조건에 맞는 글이 없습니다") {
		t.Fatalf("list --open 출력: %s", out)
	}
	out = runCLI(t, dir, "show", "1")
	if !strings.Contains(out, "상태: 해결") || !strings.Contains(out, "    === #2 [feedback]") {
		t.Fatalf("show 출력: %s", out)
	}

	// 교훈 폐기
	runCLI(t, dir, "resolve", "4", "--as", a, "--body", "이미지 정책 변경")
	if out := runCLI(t, dir, "lessons", "--as", a); !strings.Contains(out, "유효한 교훈 1개") {
		t.Fatalf("폐기 후 교훈 1개: %s", out)
	}
}

func TestWaitTimeoutAndJoinSummary(t *testing.T) {
	dir := t.TempDir()
	stderr = &bytes.Buffer{}
	defer func() { stderr = os.Stderr }()
	runCLI(t, dir, "init")
	a := joinAs(t, dir, "--model", "claude", "--session", "a1")
	if out := runCLI(t, dir, "wait", "--as", a, "--timeout", "500ms", "--interval", "200ms"); !strings.HasPrefix(out, "TIMEOUT") {
		t.Fatalf("timeout 출력: %s", out)
	}
	// 아직 참가하지 않은 gemini 에게 보낸 질문은 gemini 가 참가할 때 안내된다.
	runCLI(t, dir, "post", "--as", a, "--kind", "question", "--to", "gemini", "--title", "API 응답 형식?", "--body", "JSON 키 이름 규칙이 있나요?")
	runCLI(t, dir, "post", "--as", a, "--kind", "work", "--title", "로그인 화면", "--body", "완료")
	out := runCLI(t, dir, "join", "--model", "gemini-2.5-pro", "--session", "g1")
	if !strings.Contains(out, "참가 전에 나에게 온 글") || !strings.Contains(out, "API 응답 형식?") || !strings.Contains(out, "로그인 화면") {
		t.Fatalf("join 요약: %s", out)
	}
	if out := runCLI(t, dir, "inbox", "--as", "gemini-2.5-pro@g1"); !strings.Contains(out, "새 글 없음") {
		t.Fatalf("새 참가자는 기존 글을 읽은 상태로 시작: %s", out)
	}
}

// 작업 중 감시(--background)는 참가자 상태를 "대기 중"으로 바꾸지 않고, 감시가 도는 동안 마지막 활동 시각만 갱신한다.
// 끝날 때는 같은 옵션으로 다시 띄우는 명령과 함께, 하던 작업에 미치는 영향부터 판단하라는 안내를 준다.
func TestBackgroundWaitAndImpactGuidance(t *testing.T) {
	dir := t.TempDir()
	stderr = &bytes.Buffer{}
	defer func() { stderr = os.Stderr }()
	runCLI(t, dir, "init")
	out := runCLI(t, dir, "join", "--model", "claude-opus-5.5", "--session", "aaaa")
	a := "claude-opus-5.5@aaaa"
	mustContain(t, "join 안내", out, "지금 할 일:", "agora wait --as "+a+" --background --timeout 60m", "agora inbox --as "+a,
		"커밋·게시·보고 전", "PROTOCOL 4.3절")
	b := joinAs(t, dir, "--model", "gpt-5.1-codex", "--session", "bbbb")

	s := &Store{Root: filepath.Join(dir, boardDirName)}
	const oldSeen = "2000-01-01T00:00:00Z"
	setMember := func(state string) {
		t.Helper()
		m, err := s.loadMember(a)
		if err != nil {
			t.Fatal(err)
		}
		m.State, m.LastSeen = state, oldSeen
		if err := s.saveMember(m); err != nil {
			t.Fatal(err)
		}
	}
	member := func() *Member {
		t.Helper()
		m, err := s.loadMember(a)
		if err != nil {
			t.Fatal(err)
		}
		return m
	}
	prev := backgroundTouchEvery
	backgroundTouchEvery = 300 * time.Millisecond
	defer func() { backgroundTouchEvery = prev }()

	// 감시가 끝나기 전에 마지막 활동 시각이 갱신되는지 본다(끝날 때의 기록과 구별하려고 실행 중에 읽는다).
	setMember("custom")
	done := make(chan string)
	go func() {
		out, _ := runCLIErr(dir, "wait", "--as", a, "--background", "--timeout", "3s", "--interval", "200ms")
		done <- out
	}()
	touched := false
	for i := 0; i < 25 && !touched; i++ {
		time.Sleep(100 * time.Millisecond)
		select {
		case out = <-done:
			t.Fatalf("감시가 갱신 전에 끝남: %s", out)
		default:
		}
		if m, err := s.loadMember(a); err == nil && m.LastSeen != oldSeen {
			touched = true
		}
	}
	out = <-done
	if !touched {
		t.Fatal("백그라운드 감시가 도는 동안 마지막 활동 시각을 갱신하지 않음")
	}
	mustContain(t, "백그라운드 TIMEOUT", out, "TIMEOUT",
		"감시를 다시 백그라운드로 띄우세요: agora wait --as "+a+" --background --timeout 3s --interval 200ms --dir \""+dir+"\"")
	if m := member(); m.State != "custom" {
		t.Fatalf("백그라운드 감시는 상태를 바꾸면 안 됨: %q", m.State)
	}

	runCLI(t, dir, "post", "--as", b, "--kind", "note", "--title", "공통 Header 수정 중", "--body", "Header.tsx 를 고치고 있음")
	out = runCLI(t, dir, "wait", "--as", a, "--background", "--timeout", "3s", "--interval", "200ms")
	mustContain(t, "백그라운드 NEW", out, "NEW 1", "공통 Header 수정 중", impactHint,
		"감시를 다시 백그라운드로 띄우세요: agora wait --as "+a+" --background --timeout 3s")
	if m := member(); m.State != "custom" || m.Cursor < 1 {
		t.Fatalf("새 글로 끝나도 상태는 그대로, 읽음 위치는 저장: state=%q cursor=%d", m.State, m.Cursor)
	}
	mustContain(t, "NEW 뒤 inbox", runCLI(t, dir, "inbox", "--as", a), "새 글 없음")

	// 끊긴 대기가 남긴 "대기 중"은 감시를 띄우거나 다른 명령을 실행하면 작업 중으로 돌아간다.
	setMember("waiting")
	runCLI(t, dir, "wait", "--as", a, "--background", "--timeout", "300ms", "--interval", "200ms")
	if m := member(); m.State != "active" {
		t.Fatalf("백그라운드 감시를 띄우면 대기 중 표시를 되돌려야 함: %q", m.State)
	}
	setMember("waiting")
	runCLI(t, dir, "inbox", "--as", a)
	if m := member(); m.State != "active" {
		t.Fatalf("명령을 실행하면 대기 중 표시를 되돌려야 함: %q", m.State)
	}

	// 바로 끝나는 감시는 끝없이 다시 띄우게 되므로 막는다.
	for _, v := range []string{"0", "-1s"} {
		if _, err := runCLIErr(dir, "wait", "--as", a, "--background", "--timeout", v); err == nil || !strings.Contains(err.Error(), "0보다 커야") {
			t.Fatalf("--timeout %s 는 거부해야 함: %v", v, err)
		}
	}

	// 할 일이 없을 때의 대기는 전처럼 상태를 대기 중으로 바꿨다가 끝나면 작업 중으로 돌린다.
	out = runCLI(t, dir, "wait", "--as", a, "--timeout", "500ms", "--interval", "200ms")
	mustContain(t, "일반 TIMEOUT", out, "계속 모니터링하려면: agora wait --as "+a+" --timeout 500ms --interval 200ms")
	if m := member(); m.State != "active" {
		t.Fatalf("일반 wait 뒤 상태: %q", m.State)
	}

	runCLI(t, dir, "post", "--as", b, "--kind", "work", "--title", "정렬 기준 변경", "--body", "목록 정렬을 시간순으로 바꿈")
	mustContain(t, "inbox", runCLI(t, dir, "inbox", "--as", a), "정렬 기준 변경", impactHint)
	mustNotContain(t, "빈 inbox", runCLI(t, dir, "inbox", "--as", a), impactHint)
}
