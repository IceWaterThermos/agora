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
}

// runCLI 는 명령을 실행하고 표준 출력을 돌려준다.
func runCLI(t *testing.T, dir string, args ...string) string {
	t.Helper()
	var buf bytes.Buffer
	stdout = &buf
	defer func() { stdout = os.Stdout }()
	if err := run(append(args, "--dir", dir)); err != nil {
		t.Fatalf("agora %s: %v\n%s", strings.Join(args, " "), err, buf.String())
	}
	return buf.String()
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
	if !strings.Contains(out, "게시 완료: #1 [work] → all") {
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
	if !strings.Contains(out, "답글 완료: #2 [feedback] → "+a) || !strings.Contains(out, "교훈 2개 등록 → claude") {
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
	if !strings.Contains(out, "#1 [work] 해결 · 피드백 1 · 답글 1") {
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
