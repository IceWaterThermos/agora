package main

import (
	"bufio"
	"bytes"
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"testing"
	"time"
)

// ---------------------------------------------------------------- 헬퍼

const testWebPort = 7420

// webEnv 는 임시 설정 디렉터리(게시판 목록·서명 키)와 그 키를 쓰는 웹 서버다.
type webEnv struct {
	t     *testing.T
	ws    *webServer
	h     http.Handler
	priv  ed25519.PrivateKey
	token string
}

func newWebEnv(t *testing.T) *webEnv {
	t.Helper()
	useConfigDir(t)
	captureStderr(t)
	priv, err := loadUserKey(true) // initBoard 가 board.json 에 넣는 공개키와 같은 키
	if err != nil {
		t.Fatal(err)
	}
	token := randHex(32)
	ws := newWebServer(testWebPort, token, priv)
	return &webEnv{t: t, ws: ws, h: ws.handler(), priv: priv, token: token}
}

// newRequest 는 이 서버로 보내는 요청을 만든다. body 는 문자열이면 그대로, 그 밖에는 JSON 으로 보낸다.
func (e *webEnv) newRequest(method, target string, body any) *http.Request {
	e.t.Helper()
	var rd io.Reader
	switch v := body.(type) {
	case nil:
	case string:
		rd = strings.NewReader(v)
	default:
		data, err := json.Marshal(v)
		if err != nil {
			e.t.Fatal(err)
		}
		rd = bytes.NewReader(data)
	}
	req := httptest.NewRequest(method, target, rd)
	req.Host = fmt.Sprintf("127.0.0.1:%d", testWebPort)
	if method != http.MethodGet && method != http.MethodHead {
		req.Header.Set("Content-Type", "application/json")
	}
	return req
}

func (e *webEnv) serve(req *http.Request) *httptest.ResponseRecorder {
	rec := httptest.NewRecorder()
	e.h.ServeHTTP(rec, req)
	return rec
}

// do 는 접근 토큰 쿠키를 붙여 요청한다.
func (e *webEnv) do(method, target string, body any) *httptest.ResponseRecorder {
	e.t.Helper()
	req := e.newRequest(method, target, body)
	req.AddCookie(&http.Cookie{Name: webCookieName, Value: e.token})
	return e.serve(req)
}

func decodeAs[T any](t *testing.T, rec *httptest.ResponseRecorder, want int) T {
	t.Helper()
	if rec.Code != want {
		t.Fatalf("상태 %d, 기대 %d: %s", rec.Code, want, rec.Body.String())
	}
	var v T
	if err := json.Unmarshal(rec.Body.Bytes(), &v); err != nil {
		t.Fatalf("JSON 해석 실패: %v\n%s", err, rec.Body.String())
	}
	return v
}

// wantError 는 상태 코드와 {"error": "..."} 본문(메시지에 sub 포함)을 확인한다.
func wantError(t *testing.T, what string, rec *httptest.ResponseRecorder, status int, sub string) {
	t.Helper()
	if rec.Code != status {
		t.Fatalf("%s: 상태 %d, 기대 %d: %s", what, rec.Code, status, rec.Body.String())
	}
	if ct := rec.Header().Get("Content-Type"); !strings.HasPrefix(ct, "application/json") {
		t.Fatalf("%s: Content-Type %q, 기대 application/json", what, ct)
	}
	var e struct {
		Error string `json:"error"`
	}
	if err := json.Unmarshal(rec.Body.Bytes(), &e); err != nil || e.Error == "" || !strings.Contains(e.Error, sub) {
		t.Fatalf("%s: 오류 메시지에 %q 가 있어야 함: %s", what, sub, rec.Body.String())
	}
}

type createdBoard struct {
	Board  boardSummary `json:"board"`
	Report InitReport   `json:"report"`
}

// addBoard 는 새 디렉터리에 게시판을 만들어 등록하고 프로젝트 디렉터리와 게시판 ID 를 돌려준다.
func (e *webEnv) addBoard() (dir, id string) {
	e.t.Helper()
	dir = e.t.TempDir()
	rec := e.do("POST", "/api/boards", map[string]any{"path": dir, "mode": "init"})
	c := decodeAs[createdBoard](e.t, rec, 200)
	return dir, c.Board.ID
}

func (e *webEnv) addRoom(id, name, topic string) {
	e.t.Helper()
	rec := e.do("POST", "/api/boards/"+id+"/rooms", map[string]string{"name": name, "topic": topic})
	decodeAs[roomView](e.t, rec, 200)
}

func storeOf(dir string) *Store { return &Store{Root: filepath.Join(dir, boardDirName)} }

func messageIDs(msgs []messageView) []int {
	ids := []int{}
	for _, m := range msgs {
		ids = append(ids, m.ID)
	}
	return ids
}

func sameInts(a, b []int) bool {
	if len(a) != len(b) {
		return false
	}
	for i := range a {
		if a[i] != b[i] {
			return false
		}
	}
	return true
}

type messagesResp struct {
	Messages []messageView `json:"messages"`
	Last     int           `json:"last"`
}

// ---------------------------------------------------------------- 보안

func TestWebSecurityChecks(t *testing.T) {
	e := newWebEnv(t)

	// 토큰 쿠키가 없거나 틀리면 /api/ 는 401
	rec := e.serve(e.newRequest("GET", "/api/meta", nil))
	wantError(t, "쿠키 없음", rec, 401, "접근 토큰")
	req := e.newRequest("GET", "/api/meta", nil)
	req.AddCookie(&http.Cookie{Name: webCookieName, Value: strings.Repeat("0", 64)})
	wantError(t, "틀린 토큰", e.serve(req), 401, "접근 토큰")
	if rec := e.do("GET", "/api/meta", nil); rec.Code != 200 {
		t.Fatalf("올바른 토큰은 통과해야 함: %d %s", rec.Code, rec.Body.String())
	}

	// Host 는 127.0.0.1:<포트> 또는 localhost:<포트> 만 허용(대소문자 무시). 정적 파일 요청도 검사한다.
	for _, path := range []string{"/api/meta", "/"} {
		req = e.newRequest("GET", path, nil)
		req.Host = "evil.example:7420"
		req.AddCookie(&http.Cookie{Name: webCookieName, Value: e.token})
		wantError(t, "잘못된 Host "+path, e.serve(req), 403, "Host")
	}
	req = e.newRequest("GET", "/api/meta", nil)
	req.Host = "127.0.0.1:9999"
	req.AddCookie(&http.Cookie{Name: webCookieName, Value: e.token})
	wantError(t, "다른 포트", e.serve(req), 403, "Host")
	for _, host := range []string{"localhost:7420", "LocalHost:7420", "127.0.0.1:7420"} {
		req = e.newRequest("GET", "/api/meta", nil)
		req.Host = host
		req.AddCookie(&http.Cookie{Name: webCookieName, Value: e.token})
		if rec := e.serve(req); rec.Code != 200 {
			t.Fatalf("Host %s 는 허용해야 함: %d", host, rec.Code)
		}
	}

	// 쓰기 요청: Origin 이 있으면 이 서버여야 한다.
	post := func(origin, contentType string, body any) *httptest.ResponseRecorder {
		req := e.newRequest("POST", "/api/boards", body)
		req.AddCookie(&http.Cookie{Name: webCookieName, Value: e.token})
		if origin != "" {
			req.Header.Set("Origin", origin)
		}
		req.Header.Set("Content-Type", contentType)
		return e.serve(req)
	}
	wantError(t, "다른 Origin", post("http://evil.example", "application/json", map[string]string{"path": ""}), 403, "Origin")
	wantError(t, "null Origin", post("null", "application/json", map[string]string{"path": ""}), 403, "Origin")
	for _, origin := range []string{"", "http://localhost:7420", "http://127.0.0.1:7420"} {
		// 보안 검사는 통과하고, 경로가 비어 있어 400 이어야 한다.
		wantError(t, "허용 Origin "+origin, post(origin, "application/json; charset=utf-8", map[string]string{"path": ""}), 400, "경로")
	}
	wantError(t, "text/plain", post("", "text/plain", `{"path":""}`), 415, "application/json")
	wantError(t, "Content-Type 없음", post("", "", `{"path":""}`), 415, "application/json")

	// DELETE 도 Content-Type 과 Origin 을 검사한다.
	req = e.newRequest("DELETE", "/api/boards/abc", nil)
	req.Header.Del("Content-Type")
	req.AddCookie(&http.Cookie{Name: webCookieName, Value: e.token})
	wantError(t, "DELETE Content-Type", e.serve(req), 415, "application/json")
	req = e.newRequest("DELETE", "/api/boards/abc", nil)
	req.Header.Set("Origin", "http://evil.example")
	req.AddCookie(&http.Cookie{Name: webCookieName, Value: e.token})
	wantError(t, "DELETE Origin", e.serve(req), 403, "Origin")

	// 1MB 를 넘는 본문은 413. 길이를 아는 경우와 모르는 경우(청크) 모두.
	big := `{"path":"` + strings.Repeat("a", maxRequestBody+10) + `"}`
	wantError(t, "큰 본문", post("", "application/json", big), 413, "1MB")
	req = e.newRequest("POST", "/api/boards", big)
	req.ContentLength = -1
	req.AddCookie(&http.Cookie{Name: webCookieName, Value: e.token})
	wantError(t, "길이 모르는 큰 본문", e.serve(req), 413, "1MB")

	// 해석할 수 없는 JSON 은 400
	wantError(t, "깨진 JSON", post("", "application/json", `{"path":`), 400, "JSON")
}

func TestWebStaticFiles(t *testing.T) {
	e := newWebEnv(t)

	// 올바른 토큰이면 쿠키를 심고 /로 이동한다.
	rec := e.serve(e.newRequest("GET", "/?token="+e.token, nil))
	if rec.Code != http.StatusSeeOther || rec.Header().Get("Location") != "/" {
		t.Fatalf("303 / 이어야 함: %d %q", rec.Code, rec.Header().Get("Location"))
	}
	cookie := rec.Header().Get("Set-Cookie")
	for _, want := range []string{webCookieName + "=" + e.token, "HttpOnly", "SameSite=Strict", "Path=/"} {
		if !strings.Contains(cookie, want) {
			t.Fatalf("Set-Cookie 에 %q 가 있어야 함: %s", want, cookie)
		}
	}
	// 틀린 토큰은 쿠키 없이 화면을 그대로 준다.
	rec = e.serve(e.newRequest("GET", "/?token="+strings.Repeat("1", 64), nil))
	if rec.Code != 200 || rec.Header().Get("Set-Cookie") != "" {
		t.Fatalf("틀린 토큰: 쿠키 없이 200 이어야 함: %d %q", rec.Code, rec.Header().Get("Set-Cookie"))
	}

	// 화면(index.html)과 SPA 대체, 공통 보안 헤더
	for _, target := range []string{"/", (&url.URL{Path: "/없는/경로"}).String()} {
		rec = e.serve(e.newRequest("GET", target, nil))
		if rec.Code != 200 || !strings.HasPrefix(rec.Header().Get("Content-Type"), "text/html") {
			t.Fatalf("GET %s: 200 text/html 이어야 함: %d %q", target, rec.Code, rec.Header().Get("Content-Type"))
		}
		if rec.Header().Get("Cache-Control") != "no-store" {
			t.Errorf("GET %s: index.html 은 Cache-Control: no-store 여야 함: %q", target, rec.Header().Get("Cache-Control"))
		}
		for k, v := range map[string]string{"X-Content-Type-Options": "nosniff", "Referrer-Policy": "no-referrer", "X-Frame-Options": "DENY"} {
			if rec.Header().Get(k) != v {
				t.Errorf("GET %s: %s = %q, 기대 %q", target, k, rec.Header().Get(k), v)
			}
		}
	}

	// 알 수 없는 API 경로는 화면이 아니라 JSON 404
	wantError(t, "알 수 없는 API", e.do("GET", "/api/x", nil), 404, "API")
	rec = e.do("GET", "/api/meta", nil)
	meta := decodeAs[map[string]any](t, rec, 200)
	if meta["version"] != version || meta["userKey"] != e.ws.pub || meta["latestFormat"] != float64(latestFormat) {
		t.Fatalf("meta: %v", meta)
	}
	// 정적 파일 경로에 쓰기 요청은 받지 않는다.
	if rec := e.do("POST", "/", map[string]string{}); rec.Code != http.StatusMethodNotAllowed {
		t.Fatalf("POST / 는 405 여야 함: %d", rec.Code)
	}
}

// ---------------------------------------------------------------- 게시판 등록

func TestWebBoardRegistration(t *testing.T) {
	e := newWebEnv(t)
	dir := t.TempDir()

	rec := e.do("POST", "/api/boards", map[string]any{"path": dir, "mode": "init", "agentFiles": true})
	c := decodeAs[createdBoard](t, rec, 200)
	if !c.Report.Created || c.Report.Protocol != "작성" || len(c.Report.AgentFiles) != 3 {
		t.Fatalf("init 보고: %+v", c.Report)
	}
	b := c.Board
	if b.ID != boardID(dir) || !b.Exists || b.Format != 3 || b.LatestFormat != latestFormat || b.NeedsUpgrade || b.KeyMismatch || b.Rooms != 1 {
		t.Fatalf("init 요약: %+v", b)
	}
	if b.UpgradeReasons == nil || b.LastActivity != nil {
		t.Fatalf("upgradeReasons 는 [] 여야 하고 lastActivity 는 null 이어야 함: %+v", b)
	}
	if _, err := os.Stat(filepath.Join(dir, "CLAUDE.md")); err != nil {
		t.Fatalf("agentFiles 옵션이면 지침 파일을 만들어야 함: %v", err)
	}

	wantPath, err := normalizeBoardPath(dir)
	if err != nil {
		t.Fatal(err)
	}
	list := decodeAs[[]boardSummary](t, e.do("GET", "/api/boards", nil), 200)
	if len(list) != 1 || list[0].ID != b.ID || list[0].Path != wantPath {
		t.Fatalf("목록: %+v", list)
	}

	// 같은 게시판을 .agora 경로나(Windows 는) 다른 대소문자로 등록해도 같은 ID 이고 목록은 하나다.
	variants := []string{filepath.Join(dir, boardDirName)}
	if runtime.GOOS == "windows" {
		variants = append(variants, strings.ToUpper(dir), strings.ToLower(dir))
	}
	for _, p := range variants {
		rec = e.do("POST", "/api/boards", map[string]any{"path": p, "mode": "register"})
		r := decodeAs[createdBoard](t, rec, 200)
		if r.Board.ID != b.ID || r.Report.Created || r.Report.Protocol != "변경 없음" || r.Report.AgentFiles == nil {
			t.Fatalf("register %s: %+v", p, r)
		}
	}
	if list = decodeAs[[]boardSummary](t, e.do("GET", "/api/boards", nil), 200); len(list) != 1 {
		t.Fatalf("같은 게시판을 다시 등록해도 목록은 하나여야 함: %+v", list)
	}

	// 잘못된 요청
	wantError(t, "없는 디렉터리 init", e.do("POST", "/api/boards", map[string]any{"path": filepath.Join(dir, "nope"), "mode": "init"}), 400, "디렉터리가 없습니다")
	wantError(t, ".agora 없는 register", e.do("POST", "/api/boards", map[string]any{"path": t.TempDir(), "mode": "register"}), 400, "게시판(.agora)이 없습니다")
	wantError(t, "상대 경로", e.do("POST", "/api/boards", map[string]any{"path": "rel/dir", "mode": "init"}), 400, "절대 경로")
	wantError(t, "경로 없음", e.do("POST", "/api/boards", map[string]any{"mode": "init"}), 400, "경로")
	wantError(t, "잘못된 mode", e.do("POST", "/api/boards", map[string]any{"path": dir, "mode": "x"}), 400, "mode")

	// .agora 가 사라진 게시판은 목록에는 남고 exists 가 false 다.
	if err := os.RemoveAll(filepath.Join(dir, boardDirName)); err != nil {
		t.Fatal(err)
	}
	list = decodeAs[[]boardSummary](t, e.do("GET", "/api/boards", nil), 200)
	if len(list) != 1 || list[0].Exists || list[0].Format != 0 || list[0].NeedsUpgrade || list[0].UpgradeReasons == nil {
		t.Fatalf(".agora 없는 게시판 요약: %+v", list)
	}
	wantError(t, ".agora 없는 방 목록", e.do("GET", "/api/boards/"+b.ID+"/rooms", nil), 404, "(.agora)")
	wantError(t, "등록 안 된 ID", e.do("GET", "/api/boards/000000000000/rooms", nil), 404, "등록된 게시판이 아닙니다")

	// 목록에서만 제거한다.
	if err := os.MkdirAll(filepath.Join(dir, boardDirName), 0o755); err != nil {
		t.Fatal(err)
	}
	if ok := decodeAs[map[string]bool](t, e.do("DELETE", "/api/boards/"+b.ID, nil), 200); !ok["ok"] {
		t.Fatalf("DELETE 응답: %v", ok)
	}
	if list = decodeAs[[]boardSummary](t, e.do("GET", "/api/boards", nil), 200); len(list) != 0 || list == nil {
		t.Fatalf("제거 뒤 목록은 [] 여야 함: %+v", list)
	}
	if !isDir(filepath.Join(dir, boardDirName)) {
		t.Fatal("목록에서 제거해도 .agora 는 그대로여야 함")
	}
	wantError(t, "이미 제거", e.do("DELETE", "/api/boards/"+b.ID, nil), 404, "등록된 게시판이 아닙니다")
}

// ---------------------------------------------------------------- 방·참가자

func TestWebRooms(t *testing.T) {
	e := newWebEnv(t)
	_, id := e.addBoard()
	base := "/api/boards/" + id + "/rooms"

	r := decodeAs[roomView](t, e.do("POST", base, map[string]string{"name": "SEO", "topic": "  SEO 메타데이터  "}), 200)
	if r.Name != "seo" || r.Topic != "SEO 메타데이터" || r.Created == "" || r.Members != 0 || r.Total != 0 || r.Last != nil {
		t.Fatalf("새 방: %+v", r)
	}
	wantError(t, "주제 없는 새 방", e.do("POST", base, map[string]string{"name": "perf"}), 400, "주제가 필요")
	wantError(t, "예약어", e.do("POST", base, map[string]string{"name": "all", "topic": "x"}), 400, "all")
	wantError(t, "잘못된 이름", e.do("POST", base, map[string]string{"name": "한글", "topic": "x"}), 400, "방 이름")
	wantError(t, "긴 주제", e.do("POST", base, map[string]string{"name": "long", "topic": strings.Repeat("가", 201)}), 400, "200자")

	// 있는 방에 다른 주제를 주면 주제만 바꾸고, 주제가 비어 있으면 그대로 둔다.
	r = decodeAs[roomView](t, e.do("POST", base, map[string]string{"name": "seo", "topic": "SEO/GEO"}), 200)
	if r.Topic != "SEO/GEO" {
		t.Fatalf("주제 변경: %+v", r)
	}
	r = decodeAs[roomView](t, e.do("POST", base, map[string]string{"name": "seo"}), 200)
	if r.Topic != "SEO/GEO" {
		t.Fatalf("주제가 비면 그대로여야 함: %+v", r)
	}

	rooms := decodeAs[[]roomView](t, e.do("GET", base, nil), 200)
	if len(rooms) != 2 || rooms[0].Name != "main" || rooms[1].Name != "seo" || rooms[1].Topic != "SEO/GEO" {
		t.Fatalf("방 목록: %+v", rooms)
	}
}

func TestWebMembers(t *testing.T) {
	e := newWebEnv(t)
	dir, id := e.addBoard()
	e.addRoom(id, "seo", "SEO")
	a := joinAs(t, dir, "--model", "claude-opus-5.5", "--session", "a1", "--room", "seo", "--focus", "SEO 작업")
	base := "/api/boards/" + id + "/members"

	ms := decodeAs[[]memberView](t, e.do("GET", base+"?room=seo", nil), 200)
	if len(ms) != 1 || ms[0].ID != a || ms[0].Family != "claude" || ms[0].Model != "claude-opus-5.5" || ms[0].Focus != "SEO 작업" {
		t.Fatalf("seo 참가자: %+v", ms)
	}
	if ms[0].State != "active" || !ms[0].Online || ms[0].LastSeen == "" || len(ms[0].Rooms) != 1 || ms[0].Rooms[0] != "seo" {
		t.Fatalf("seo 참가자 상태: %+v", ms[0])
	}
	// 참가하지 않은 방은 빈 배열(null 아님)
	rec := e.do("GET", base+"?room=main", nil)
	if rec.Code != 200 || strings.TrimSpace(rec.Body.String()) != "[]" {
		t.Fatalf("main 방에는 참가자가 없어야 함: %d %s", rec.Code, rec.Body.String())
	}
	if all := decodeAs[[]memberView](t, e.do("GET", base, nil), 200); len(all) != 1 {
		t.Fatalf("전체 참가자: %+v", all)
	}
	if all := decodeAs[[]memberView](t, e.do("GET", base+"?room=all", nil), 200); len(all) != 1 {
		t.Fatalf("room=all 은 모든 참가자: %+v", all)
	}
	wantError(t, "없는 방", e.do("GET", base+"?room=nope", nil), 404, "방을 찾을 수 없습니다")
	wantError(t, "잘못된 방 이름", e.do("GET", base+"?room="+url.QueryEscape("한글"), nil), 400, "방 이름")

	// 오래 활동이 없고 대기 중이 아니면 접속 중이 아니다. 대기 중이면 접속 중이다.
	s := storeOf(dir)
	m, err := s.loadMember(a)
	if err != nil {
		t.Fatal(err)
	}
	m.State, m.LastSeen = "waiting", time.Now().Add(-time.Hour).Format(time.RFC3339)
	if err := s.saveMember(m); err != nil {
		t.Fatal(err)
	}
	ms = decodeAs[[]memberView](t, e.do("GET", base+"?room=seo", nil), 200)
	if ms[0].State != "waiting" || !ms[0].Online {
		t.Fatalf("대기 중이면 접속 중: %+v", ms[0])
	}
	m.State = "active"
	if err := s.saveMember(m); err != nil {
		t.Fatal(err)
	}
	ms = decodeAs[[]memberView](t, e.do("GET", base+"?room=seo", nil), 200)
	if ms[0].Online {
		t.Fatalf("1시간 전 활동은 접속 중이 아님: %+v", ms[0])
	}
}

// ---------------------------------------------------------------- 글

func TestWebDirectiveFlow(t *testing.T) {
	e := newWebEnv(t)
	dir, id := e.addBoard()
	e.addRoom(id, "seo", "SEO")
	a := joinAs(t, dir, "--model", "claude-opus-5.5", "--session", "a1", "--room", "seo")
	base := "/api/boards/" + id

	// 사용자 지시: 서명되어 검증된다.
	d := decodeAs[messageView](t, e.do("POST", base+"/messages", map[string]any{"room": "seo", "title": "메타 정리", "body": " og:image 를 추가하세요 "}), 200)
	if d.ID != 1 || d.Kind != KindDirective || d.From != UserID || !d.Verified || d.Room != "seo" || d.Thread != 1 || d.Resolved || d.Replies != 0 {
		t.Fatalf("지시: %+v", d)
	}
	if d.Body != "og:image 를 추가하세요" || d.To == nil || d.Files == nil || len(d.To) != 0 {
		t.Fatalf("본문은 앞뒤 공백을 없애고 to·files 는 [] 여야 함: %+v", d)
	}

	// AI 세션은 사용자 지시 ✔ 로 받는다. 답글(answer)은 사용자에게 간다.
	mustContain(t, "a 의 inbox", runCLI(t, dir, "inbox", "--as", a), "[사용자 지시 ✔]", "메타 정리")
	runCLI(t, dir, "reply", "1", "--as", a, "--kind", "answer", "--body", "완료")

	res := decodeAs[messagesResp](t, e.do("GET", base+"/messages?room=seo", nil), 200)
	if !sameInts(messageIDs(res.Messages), []int{1, 2}) || res.Last != 2 {
		t.Fatalf("seo 방 글: %+v last=%d", messageIDs(res.Messages), res.Last)
	}
	root, ans := res.Messages[0], res.Messages[1]
	if root.Replies != 1 || !root.Verified {
		t.Fatalf("원글 답글 수 1·검증됨이어야 함: %+v", root)
	}
	if ans.Kind != KindAnswer || ans.From != a || len(ans.To) != 1 || ans.To[0] != UserID || ans.Verified || ans.ReplyTo != 1 || ans.Thread != 1 {
		t.Fatalf("answer: %+v", ans)
	}

	// 방 필터와 after·limit
	if r := decodeAs[messagesResp](t, e.do("GET", base+"/messages?room=main", nil), 200); len(r.Messages) != 0 || r.Messages == nil {
		t.Fatalf("main 방에는 글이 없어야 함(null 아님): %+v", r)
	}
	if r := decodeAs[messagesResp](t, e.do("GET", base+"/messages?room=*", nil), 200); len(r.Messages) != 2 {
		t.Fatalf("room=* 은 전체: %+v", r)
	}
	if r := decodeAs[messagesResp](t, e.do("GET", base+"/messages", nil), 200); len(r.Messages) != 2 {
		t.Fatalf("room 생략은 전체: %+v", r)
	}
	if r := decodeAs[messagesResp](t, e.do("GET", base+"/messages?room=all", nil), 200); len(r.Messages) != 0 {
		t.Fatalf("room=all 은 모든 방 공지만: %+v", r)
	}
	if r := decodeAs[messagesResp](t, e.do("GET", base+"/messages?after=1", nil), 200); !sameInts(messageIDs(r.Messages), []int{2}) {
		t.Fatalf("after=1: %+v", messageIDs(r.Messages))
	}
	if r := decodeAs[messagesResp](t, e.do("GET", base+"/messages?limit=1", nil), 200); !sameInts(messageIDs(r.Messages), []int{2}) {
		t.Fatalf("limit=1 은 마지막 1개: %+v", messageIDs(r.Messages))
	}
	for _, q := range []string{"after=-1", "after=x", "limit=0", "limit=1001", "limit=x"} {
		wantError(t, q, e.do("GET", base+"/messages?"+q, nil), 400, "")
	}
	wantError(t, "없는 방 조회", e.do("GET", base+"/messages?room=nope", nil), 404, "방을 찾을 수 없습니다")

	// 사용자 답글: 방과 스레드는 원글 것을 쓰고, 받는 사람이 없으면 원글 작성자(a)에게 간다.
	r := decodeAs[messageView](t, e.do("POST", base+"/messages", map[string]any{"replyTo": 2, "body": "추가 지시"}), 200)
	if r.ID != 3 || r.Room != "seo" || r.Thread != 1 || r.ReplyTo != 2 || r.Kind != KindDirective || !r.Verified || len(r.To) != 1 || r.To[0] != a {
		t.Fatalf("사용자 답글: %+v", r)
	}
	// 사용자 글에 답글을 달면 받는 사람은 비어 있다.
	r = decodeAs[messageView](t, e.do("POST", base+"/messages", map[string]any{"replyTo": 1, "body": "원글에 덧붙임"}), 200)
	if r.ID != 4 || r.Thread != 1 || len(r.To) != 0 {
		t.Fatalf("사용자 글에 단 답글: %+v", r)
	}
	// 받는 사람을 지정한 지시
	r = decodeAs[messageView](t, e.do("POST", base+"/messages", map[string]any{"room": "seo", "to": []string{" " + strings.ToUpper(a) + " ", a, ""}, "body": "a 에게만"}), 200)
	if len(r.To) != 1 || r.To[0] != a {
		t.Fatalf("받는 사람은 소문자·중복 제거: %+v", r)
	}

	// 스레드 전체
	th := decodeAs[[]messageView](t, e.do("GET", base+"/threads/3", nil), 200)
	if !sameInts(messageIDs(th), []int{1, 2, 3, 4}) {
		t.Fatalf("스레드: %+v", messageIDs(th))
	}
	wantError(t, "스레드 번호", e.do("GET", base+"/threads/abc", nil), 400, "글 번호")
	wantError(t, "없는 스레드", e.do("GET", base+"/threads/999", nil), 404, "")

	// 모든 방 공지
	r = decodeAs[messageView](t, e.do("POST", base+"/messages", map[string]any{"room": "all", "body": "모두에게"}), 200)
	if r.Room != "all" {
		t.Fatalf("all 방: %+v", r)
	}

	// 잘못된 요청
	wantError(t, "없는 방", e.do("POST", base+"/messages", map[string]any{"room": "nope", "body": "x"}), 404, "방을 찾을 수 없습니다")
	wantError(t, "방 없음", e.do("POST", base+"/messages", map[string]any{"body": "x"}), 400, "방")
	wantError(t, "빈 본문", e.do("POST", base+"/messages", map[string]any{"room": "seo", "body": "  \n "}), 400, "본문")
	wantError(t, "긴 본문", e.do("POST", base+"/messages", map[string]any{"room": "seo", "body": strings.Repeat("가", maxBodyRunes+1)}), 400, "본문")
	wantError(t, "긴 제목", e.do("POST", base+"/messages", map[string]any{"room": "seo", "body": "x", "title": strings.Repeat("가", 201)}), 400, "제목")
	wantError(t, "참가자 아님", e.do("POST", base+"/messages", map[string]any{"room": "seo", "body": "x", "to": []string{"ghost@zzz"}}), 400, "참가자가 아닙니다: ghost@zzz")
	wantError(t, "형식이 틀린 ID", e.do("POST", base+"/messages", map[string]any{"room": "seo", "body": "x", "to": []string{"../x"}}), 400, "참가자가 아닙니다")
	wantError(t, "없는 원글", e.do("POST", base+"/messages", map[string]any{"replyTo": 999, "body": "x"}), 404, "#999")
	wantError(t, "음수 replyTo", e.do("POST", base+"/messages", map[string]any{"replyTo": -1, "body": "x"}), 400, "replyTo")

	// 사용자 글은 CLI 의 list 에서도 검증된 표시로 보인다.
	mustContain(t, "list", runCLI(t, dir, "list"), "[사용자 지시 ✔]")
}

func TestWebResolve(t *testing.T) {
	e := newWebEnv(t)
	_, id := e.addBoard()
	base := "/api/boards/" + id

	d := decodeAs[messageView](t, e.do("POST", base+"/messages", map[string]any{"room": "main", "title": "정리", "body": "해 주세요"}), 200)
	if d.ID != 1 || d.Resolved {
		t.Fatalf("지시: %+v", d)
	}
	r := decodeAs[messageView](t, e.do("POST", base+"/messages/1/resolve", map[string]string{"body": "끝"}), 200)
	if r.ID != 2 || r.Kind != KindResolve || r.From != UserID || !r.Verified || r.ReplyTo != 1 || r.Thread != 1 || r.Room != "main" || r.Body != "끝" {
		t.Fatalf("해결 처리: %+v", r)
	}
	res := decodeAs[messagesResp](t, e.do("GET", base+"/messages", nil), 200)
	if len(res.Messages) != 2 || !res.Messages[0].Resolved || res.Messages[0].Replies != 0 || res.Messages[1].Resolved {
		t.Fatalf("원글은 해결됨·답글 0(해결 글은 세지 않음): %+v", res.Messages)
	}
	wantError(t, "두 번째 해결", e.do("POST", base+"/messages/1/resolve", map[string]string{"body": "또"}), 409, "이미 해결 처리된 글입니다(#1)")
	wantError(t, "없는 글", e.do("POST", base+"/messages/999/resolve", map[string]string{"body": "x"}), 404, "#999")
	wantError(t, "번호 오류", e.do("POST", base+"/messages/abc/resolve", map[string]string{"body": "x"}), 400, "글 번호")
	wantError(t, "긴 요약", e.do("POST", base+"/messages/1/resolve", map[string]string{"body": strings.Repeat("가", maxBodyRunes+1)}), 400, "본문")

	// 요약은 생략할 수 있다(본문 없이 요청).
	decodeAs[messageView](t, e.do("POST", base+"/messages", map[string]any{"room": "main", "body": "두 번째"}), 200)
	if r := decodeAs[messageView](t, e.do("POST", base+"/messages/3/resolve", nil), 200); r.Kind != KindResolve || !r.Verified {
		t.Fatalf("본문 없는 해결 처리: %+v", r)
	}
}

func TestWebUserKeyMismatch(t *testing.T) {
	e := newWebEnv(t)
	dir, id := e.addBoard()
	base := "/api/boards/" + id
	root := storeOf(dir).Root

	decodeAs[messageView](t, e.do("POST", base+"/messages", map[string]any{"room": "main", "body": "정상"}), 200)

	// 게시판의 공개키가 다른 키이면 AI 가 검증할 수 없으므로 보내지 않는다.
	_, other, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	info, err := readBoardInfo(root)
	if err != nil || info == nil {
		t.Fatalf("board.json: %v", err)
	}
	info.UserKey = publicKeyString(other)
	if err := writeBoardInfo(root, info); err != nil {
		t.Fatal(err)
	}
	wantError(t, "키 불일치 지시", e.do("POST", base+"/messages", map[string]any{"room": "main", "body": "x"}), 409, "다릅니다")
	wantError(t, "키 불일치 해결", e.do("POST", base+"/messages/1/resolve", map[string]string{"body": "x"}), 409, "다릅니다")
	list := decodeAs[[]boardSummary](t, e.do("GET", "/api/boards", nil), 200)
	if len(list) != 1 || !list[0].KeyMismatch {
		t.Fatalf("keyMismatch 가 true 여야 함: %+v", list)
	}
	// 이미 쓴 글은 검증 실패로 보인다.
	res := decodeAs[messagesResp](t, e.do("GET", base+"/messages", nil), 200)
	if len(res.Messages) != 1 || res.Messages[0].Verified {
		t.Fatalf("다른 키로 확인하면 검증 실패여야 함: %+v", res.Messages)
	}

	// 공개키가 비어 있으면 패치(등록)를 안내하고, 등록하면 이 PC 키가 채워져 다시 보낼 수 있다.
	info.UserKey = ""
	if err := writeBoardInfo(root, info); err != nil {
		t.Fatal(err)
	}
	wantError(t, "키 없음", e.do("POST", base+"/messages", map[string]any{"room": "main", "body": "x"}), 409, "공개키가 없습니다")
	decodeAs[createdBoard](t, e.do("POST", "/api/boards", map[string]any{"path": dir, "mode": "register"}), 200)
	decodeAs[messageView](t, e.do("POST", base+"/messages", map[string]any{"room": "main", "body": "다시"}), 200)
	if list = decodeAs[[]boardSummary](t, e.do("GET", "/api/boards", nil), 200); list[0].KeyMismatch {
		t.Fatalf("키를 채우면 keyMismatch 가 false 여야 함: %+v", list)
	}
}

func TestWebRekey(t *testing.T) {
	e := newWebEnv(t)
	dir, id := e.addBoard()
	joinAs(t, dir, "--model", "claude-opus-5.5", "--session", "rk01") // 공지 조건(참가자 있음)
	base := "/api/boards/" + id
	root := storeOf(dir).Root
	serverKey := publicKeyString(e.priv)

	// 게시판의 공개키를 다른 키로 바꾸고, 그 키로 서명한 옛 지시를 하나 남긴다.
	_, other, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	info, err := readBoardInfo(root)
	if err != nil || info == nil {
		t.Fatalf("board.json: %v", err)
	}
	info.UserKey = publicKeyString(other)
	if err := writeBoardInfo(root, info); err != nil {
		t.Fatal(err)
	}
	old := &Message{Room: "main", Kind: KindDirective, Title: "옛 지시", Body: "다른 키로 서명"}
	if err := storeOf(dir).addMessageSigned(old, other); err != nil {
		t.Fatal(err)
	}
	boardKey := func() string {
		bi, err := readBoardInfo(root)
		if err != nil || bi == nil {
			t.Fatalf("board.json: %v", err)
		}
		return bi.UserKey
	}

	// 키 불일치는 패치 필요가 아니다: needsUpgrade 는 false, 사유에 rekeyAction 은 없고 계획에만 있다.
	list := decodeAs[[]boardSummary](t, e.do("GET", "/api/boards", nil), 200)
	if len(list) != 1 || !list[0].KeyMismatch || list[0].NeedsUpgrade || list[0].UpgradeReasons == nil || len(list[0].UpgradeReasons) != 0 {
		t.Fatalf("키 불일치 요약: %+v", list)
	}
	plan := decodeAs[UpgradePlan](t, e.do("GET", base+"/upgrade", nil), 200)
	if !plan.UpToDate || len(plan.Actions) != 1 || plan.Actions[0] != rekeyAction {
		t.Fatalf("계획에 rekeyAction 만 있고 upToDate 여야 함: %+v", plan)
	}

	// rekey 없이 패치하면 키는 그대로이고 사용자 지시는 계속 거부된다.
	rep := decodeAs[UpgradeReport](t, e.do("POST", base+"/upgrade", map[string]any{}), 200)
	if len(rep.Steps) != 0 || rep.NoticeID != 0 {
		t.Fatalf("rekey 없는 패치는 바꾸는 것이 없어야 함: %+v", rep)
	}
	if boardKey() != publicKeyString(other) {
		t.Fatal("rekey 없이 키가 바뀌었음")
	}
	wantError(t, "교체 전 지시", e.do("POST", base+"/messages", map[string]any{"room": "main", "body": "x"}), 409, "다릅니다")

	// rekey 를 요청하면 이 PC 의 키로 바뀌고, 키만 바뀐 경우에는 공지를 올리지 않는다.
	rep = decodeAs[UpgradeReport](t, e.do("POST", base+"/upgrade", map[string]any{"rekey": true}), 200)
	if len(rep.Steps) != 1 || rep.Steps[0] != rekeyStep || rep.NoticeID != 0 {
		t.Fatalf("rekey 보고: %+v", rep)
	}
	if boardKey() != serverKey {
		t.Fatal("board.json 의 user_key 가 이 PC 의 키여야 함")
	}
	if msgs, _, _ := storeOf(dir).scan(0); len(msgs) != 1 {
		t.Fatalf("공지가 올라가면 안 됨: %d개", len(msgs))
	}
	nw := decodeAs[messageView](t, e.do("POST", base+"/messages", map[string]any{"room": "main", "body": "교체 뒤 지시"}), 200)
	if !nw.Verified {
		t.Fatalf("교체 뒤 지시는 검증되어야 함: %+v", nw)
	}
	res := decodeAs[messagesResp](t, e.do("GET", base+"/messages?room=*", nil), 200)
	if len(res.Messages) != 2 {
		t.Fatalf("글 2개여야 함: %+v", res.Messages)
	}
	for _, m := range res.Messages {
		if want := m.ID == nw.ID; m.Verified != want {
			t.Fatalf("#%d verified=%v, 기대 %v", m.ID, m.Verified, want)
		}
	}

	// 다시 실행하면 바뀌는 것이 없고 키 불일치도 사라진다.
	rep = decodeAs[UpgradeReport](t, e.do("POST", base+"/upgrade", map[string]any{"rekey": true}), 200)
	if len(rep.Steps) != 0 || rep.Steps == nil {
		t.Fatalf("다시 rekey 해도 바뀌는 것이 없어야 함: %+v", rep)
	}
	if list = decodeAs[[]boardSummary](t, e.do("GET", "/api/boards", nil), 200); list[0].KeyMismatch {
		t.Fatalf("교체 뒤에는 keyMismatch 가 false 여야 함: %+v", list)
	}
}

// ---------------------------------------------------------------- 패치

func TestWebUpgrade(t *testing.T) {
	e := newWebEnv(t)

	// 형식 2 게시판을 직접 구성한다(board.json 없음, 옛 PROTOCOL.md).
	dir := t.TempDir()
	root := filepath.Join(dir, boardDirName)
	for _, sub := range []string{msgSubdir, seqSubdir, memberSubdir, roomSubdir} {
		if err := os.MkdirAll(filepath.Join(root, sub), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.WriteFile(filepath.Join(root, "PROTOCOL.md"), []byte("old"), 0o644); err != nil {
		t.Fatal(err)
	}

	c := decodeAs[createdBoard](t, e.do("POST", "/api/boards", map[string]any{"path": dir, "mode": "register"}), 200)
	b := c.Board
	if b.Format != 2 || !b.NeedsUpgrade || len(b.UpgradeReasons) == 0 || b.KeyMismatch {
		t.Fatalf("형식 2 게시판 요약: %+v", b)
	}
	base := "/api/boards/" + b.ID + "/upgrade"

	plan := decodeAs[UpgradePlan](t, e.do("GET", base, nil), 200)
	if plan.FromFormat != 2 || plan.ToFormat != 3 || plan.UpToDate || len(plan.Actions) == 0 {
		t.Fatalf("패치 계획: %+v", plan)
	}
	if data, _ := os.ReadFile(filepath.Join(root, "PROTOCOL.md")); string(data) != "old" {
		t.Fatal("계획만 볼 때는 파일을 바꾸면 안 됨")
	}
	wantError(t, "잘못된 agentFiles", e.do("POST", base, map[string]any{"agentFiles": "bogus"}), 400, "agentFiles")

	rep := decodeAs[UpgradeReport](t, e.do("POST", base, map[string]any{"agentFiles": "existing", "notice": true}), 200)
	if rep.FromFormat != 2 || rep.ToFormat != 3 || len(rep.Steps) == 0 || rep.Backup == "" || rep.AgentFiles == nil {
		t.Fatalf("패치 보고: %+v", rep)
	}
	if _, err := os.Stat(rep.Backup); err != nil {
		t.Fatalf("PROTOCOL.md 백업이 있어야 함: %v", err)
	}
	plan = decodeAs[UpgradePlan](t, e.do("GET", base, nil), 200)
	if !plan.UpToDate || plan.Actions == nil || len(plan.Actions) != 0 {
		t.Fatalf("패치 뒤에는 할 일이 없어야 함: %+v", plan)
	}
	list := decodeAs[[]boardSummary](t, e.do("GET", "/api/boards", nil), 200)
	if len(list) != 1 || list[0].Format != 3 || list[0].NeedsUpgrade || list[0].KeyMismatch {
		t.Fatalf("패치 뒤 요약: %+v", list)
	}
	// 본문 없이 요청하면 기본값(existing, 공지 켬)을 쓴다. 이미 최신이므로 바뀌는 것이 없다.
	rep = decodeAs[UpgradeReport](t, e.do("POST", base, nil), 200)
	if len(rep.Steps) != 0 || rep.Steps == nil {
		t.Fatalf("다시 패치해도 바뀌는 것이 없어야 함: %+v", rep)
	}
}

// ---------------------------------------------------------------- 파일 탐색

func TestWebFS(t *testing.T) {
	e := newWebEnv(t)
	parent := t.TempDir()
	for _, sub := range []string{"proj/.agora", "plain", ".hidden", "Beta"} {
		if err := os.MkdirAll(filepath.Join(parent, filepath.FromSlash(sub)), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.WriteFile(filepath.Join(parent, "file.txt"), []byte("x"), 0o644); err != nil {
		t.Fatal(err)
	}
	type fsResp struct {
		Path    string    `json:"path"`
		Parent  string    `json:"parent"`
		Entries []fsEntry `json:"entries"`
		Roots   []fsRoot  `json:"roots"`
	}

	r := decodeAs[fsResp](t, e.do("GET", "/api/fs?path="+url.QueryEscape(parent), nil), 200)
	if r.Path != filepath.Clean(parent) || r.Parent != filepath.Dir(parent) || len(r.Roots) == 0 {
		t.Fatalf("fs 응답: %+v", r)
	}
	var names []string
	for _, en := range r.Entries {
		names = append(names, en.Name)
		if en.Path != filepath.Join(parent, en.Name) {
			t.Errorf("항목 경로: %+v", en)
		}
		if en.HasAgora != (en.Name == "proj") {
			t.Errorf("hasAgora: %+v", en)
		}
	}
	// 하위 디렉터리만, 숨김 제외, 이름순(대소문자 무시)
	if strings.Join(names, ",") != "Beta,plain,proj" {
		t.Fatalf("항목: %v", names)
	}

	wantError(t, "상대 경로", e.do("GET", "/api/fs?path="+url.QueryEscape("rel/dir"), nil), 400, "절대 경로")
	wantError(t, "없는 경로", e.do("GET", "/api/fs?path="+url.QueryEscape(filepath.Join(parent, "nope")), nil), 404, "")
	wantError(t, "파일 경로", e.do("GET", "/api/fs?path="+url.QueryEscape(filepath.Join(parent, "file.txt")), nil), 404, "")

	// path 가 비면 루트 목록
	top := decodeAs[fsResp](t, e.do("GET", "/api/fs", nil), 200)
	if top.Path != "" || top.Parent != "" || len(top.Roots) == 0 || len(top.Entries) != len(top.Roots) || top.Entries == nil {
		t.Fatalf("루트 목록: %+v", top)
	}
	// 루트 디렉터리의 parent 는 빈 문자열
	rootPath := filepath.VolumeName(parent) + string(filepath.Separator)
	if rr := decodeAs[fsResp](t, e.do("GET", "/api/fs?path="+url.QueryEscape(rootPath), nil), 200); rr.Parent != "" {
		t.Fatalf("루트의 parent 는 비어야 함: %+v", rr.Parent)
	}
}

// ---------------------------------------------------------------- 실시간(SSE)

// readUntil 은 줄을 하나씩 읽다가 pred 가 참인 줄에서 멈추고, 읽은 모든 줄(찾은 줄 포함)을 돌려준다.
func readUntil(t *testing.T, lines <-chan string, timeout time.Duration, what string, pred func(string) bool) []string {
	t.Helper()
	var got []string
	deadline := time.After(timeout)
	for {
		select {
		case l, ok := <-lines:
			if !ok {
				t.Fatalf("%s: 연결이 끝났습니다. 읽은 줄: %q", what, got)
			}
			got = append(got, l)
			if pred(l) {
				return got
			}
		case <-deadline:
			t.Fatalf("%s: %v 안에 오지 않았습니다. 읽은 줄: %q", what, timeout, got)
		}
	}
}

func TestWebStream(t *testing.T) {
	useConfigDir(t)
	captureStderr(t)
	priv, err := loadUserKey(true)
	if err != nil {
		t.Fatal(err)
	}
	token := randHex(32)

	// 포트를 먼저 알아야 Host 검사에 맞는 서버를 만들 수 있다.
	srv := httptest.NewUnstartedServer(nil)
	port := srv.Listener.Addr().(*net.TCPAddr).Port
	ws := newWebServer(port, token, priv)
	srv.Config.Handler = ws.handler()
	oldScan, oldMembers := sseScanInterval, sseMembersInterval
	sseScanInterval, sseMembersInterval = 100*time.Millisecond, 100*time.Millisecond
	defer func() { sseScanInterval, sseMembersInterval = oldScan, oldMembers }()
	srv.Start()
	defer srv.Close()

	dir := t.TempDir()
	if _, err := initBoard(dir, InitOptions{}); err != nil {
		t.Fatal(err)
	}
	s := storeOf(dir)
	if err := s.saveRoom(&Room{Name: "seo", Topic: "SEO", Created: time.Now().Format(time.RFC3339)}); err != nil {
		t.Fatal(err)
	}
	if _, _, err := registerBoard(dir); err != nil {
		t.Fatal(err)
	}
	id := boardID(dir)

	// 토큰 쿠키 없이는 연결할 수 없다.
	resp, err := srv.Client().Get(srv.URL + "/api/boards/" + id + "/stream?room=seo")
	if err != nil {
		t.Fatal(err)
	}
	resp.Body.Close()
	if resp.StatusCode != 401 {
		t.Fatalf("쿠키 없는 연결은 401 이어야 함: %d", resp.StatusCode)
	}

	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()
	req, err := http.NewRequestWithContext(ctx, "GET", srv.URL+"/api/boards/"+id+"/stream?room=seo", nil)
	if err != nil {
		t.Fatal(err)
	}
	req.AddCookie(&http.Cookie{Name: webCookieName, Value: token})
	resp, err = srv.Client().Do(req)
	if err != nil {
		t.Fatal(err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != 200 || !strings.HasPrefix(resp.Header.Get("Content-Type"), "text/event-stream") {
		t.Fatalf("SSE 응답 헤더: %d %q", resp.StatusCode, resp.Header.Get("Content-Type"))
	}
	lines := make(chan string, 256)
	go func() {
		sc := bufio.NewScanner(resp.Body)
		sc.Buffer(make([]byte, 0, 64*1024), 1<<20)
		for sc.Scan() {
			select {
			case lines <- sc.Text():
			case <-ctx.Done():
				return
			}
		}
		close(lines)
	}()

	// 연결 직후 첫 이벤트는 참가자 목록이다.
	got := readUntil(t, lines, 5*time.Second, "첫 이벤트", func(l string) bool { return l == "event: members" })
	if len(got) != 1 {
		t.Fatalf("members 가 첫 이벤트여야 함: %q", got)
	}
	got = readUntil(t, lines, 5*time.Second, "members 데이터", func(l string) bool { return strings.HasPrefix(l, "data: ") })
	if got[len(got)-1] != "data: []" {
		t.Fatalf("참가자가 없으므로 []: %q", got)
	}

	// 참가자가 생기면 members 이벤트가 다시 온다(바뀌었을 때만 보낸다).
	now := time.Now().Format(time.RFC3339)
	if err := s.saveMember(&Member{ID: "claude@s1", Model: "claude", Session: "s1", Rooms: []string{"seo"}, Joined: now, LastSeen: now, State: "active"}); err != nil {
		t.Fatal(err)
	}
	readUntil(t, lines, 5*time.Second, "참가자 변경 이벤트", func(l string) bool { return l == "event: members" })
	got = readUntil(t, lines, 5*time.Second, "변경된 members 데이터", func(l string) bool { return strings.HasPrefix(l, "data: ") })
	if !strings.Contains(got[len(got)-1], `"id":"claude@s1"`) {
		t.Fatalf("새 참가자가 members 에 있어야 함: %q", got)
	}

	// 다른 방의 글은 오지 않고, seo 방의 글만 id·message 이벤트로 온다.
	if err := s.addMessageSigned(&Message{Room: "main", Kind: KindDirective, Body: "main 방 지시"}, priv); err != nil {
		t.Fatal(err)
	}
	m := &Message{Room: "seo", Kind: KindDirective, Title: "seo 지시", Body: "본문"}
	if err := s.addMessageSigned(m, priv); err != nil {
		t.Fatal(err)
	}
	wantID := "id: " + strconv.Itoa(m.ID)
	got = readUntil(t, lines, 5*time.Second, "message 이벤트", func(l string) bool { return l == wantID })
	for _, l := range got {
		if l == "id: 1" {
			t.Fatalf("main 방 글(#1)이 seo 스트림에 오면 안 됨: %q", got)
		}
	}
	got = readUntil(t, lines, 5*time.Second, "message 데이터", func(l string) bool { return strings.HasPrefix(l, "data: ") })
	if got[0] != "event: message" {
		t.Fatalf("id 줄 다음은 event: message 여야 함: %q", got)
	}
	var v messageView
	if err := json.Unmarshal([]byte(strings.TrimPrefix(got[len(got)-1], "data: ")), &v); err != nil {
		t.Fatalf("data 해석: %v (%q)", err, got)
	}
	if v.ID != m.ID || v.Title != "seo 지시" || !v.Verified || v.Room != "seo" {
		t.Fatalf("message 데이터: %+v", v)
	}

	// 응답 바디를 닫아 종료한다. 서버 쪽 핸들러가 끝나야 srv.Close 가 돌아온다.
	cancel()
	resp.Body.Close()
}

// ---------------------------------------------------------------- 접근 토큰·명령 인자

func TestLoadWebToken(t *testing.T) {
	dir := useConfigDir(t)
	tok, err := loadWebToken()
	if err != nil {
		t.Fatal(err)
	}
	if len(tok) != 64 {
		t.Fatalf("토큰은 64자 hex 여야 함: %d자", len(tok))
	}
	data, err := os.ReadFile(filepath.Join(dir, webTokenFileName))
	if err != nil || string(data) != tok+"\n" {
		t.Fatalf("토큰 파일 내용: %q %v", data, err)
	}
	if again, err := loadWebToken(); err != nil || again != tok {
		t.Fatalf("두 번째는 같은 토큰: %q %v", again, err)
	}
	// 앞뒤 공백은 무시한다.
	if err := os.WriteFile(filepath.Join(dir, webTokenFileName), []byte("  "+tok+"\r\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	if again, err := loadWebToken(); err != nil || again != tok {
		t.Fatalf("공백이 있어도 같은 토큰: %q %v", again, err)
	}
	// 손상된 파일은 오류이고, 오류에 파일 내용(토큰)이 들어가지 않는다.
	bad := strings.Repeat("z", 64)
	if err := os.WriteFile(filepath.Join(dir, webTokenFileName), []byte(bad), 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := loadWebToken(); err == nil || !strings.Contains(err.Error(), "손상되었습니다") || strings.Contains(err.Error(), bad) {
		t.Fatalf("손상 오류: %v", err)
	}
}

func TestCmdWebRejectsBadArgs(t *testing.T) {
	useConfigDir(t)
	for _, args := range [][]string{{"--port", "abc"}, {"--port", "70000"}, {"--port", "-1"}, {"extra"}} {
		if err := cmdWeb(args); err == nil {
			t.Errorf("agora web %v 는 오류여야 함", args)
		}
	}
}

// ---------------------------------------------------------------- 사용자 지시 가능 여부·패치 미리보기 모드

func TestWebCanDirect(t *testing.T) {
	e := newWebEnv(t)
	dir, id := e.addBoard()
	root := storeOf(dir).Root
	find := func() boardSummary {
		t.Helper()
		for _, b := range decodeAs[[]boardSummary](t, e.do("GET", "/api/boards", nil), 200) {
			if b.ID == id {
				return b
			}
		}
		t.Fatal("목록에 게시판이 없음")
		return boardSummary{}
	}
	if !find().CanDirect {
		t.Fatal("정상 게시판은 canDirect 여야 함")
	}
	if !strings.Contains(e.do("GET", "/api/boards", nil).Body.String(), `"canDirect":true`) {
		t.Fatal("JSON 필드 이름은 canDirect 여야 함")
	}

	// 키 불일치: 웹 글이 409 로 거절되는 조건과 같다.
	info, err := readBoardInfo(root)
	if err != nil || info == nil {
		t.Fatalf("board.json: %v", err)
	}
	good := info.UserKey
	_, other, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	info.UserKey = publicKeyString(other)
	if err := writeBoardInfo(root, info); err != nil {
		t.Fatal(err)
	}
	if find().CanDirect {
		t.Fatal("키가 다르면 canDirect 가 false 여야 함")
	}
	wantError(t, "키 불일치", e.do("POST", "/api/boards/"+id+"/messages", map[string]any{"room": "main", "body": "x"}), 409, "다릅니다")

	// 키가 비어 있어도 false
	info.UserKey = ""
	if err := writeBoardInfo(root, info); err != nil {
		t.Fatal(err)
	}
	if find().CanDirect {
		t.Fatal("키가 없으면 canDirect 가 false 여야 함")
	}
	info.UserKey = good
	if err := writeBoardInfo(root, info); err != nil {
		t.Fatal(err)
	}
	if !find().CanDirect {
		t.Fatal("키를 되돌리면 canDirect 가 true 여야 함")
	}

	// 형식 2(board.json 없음)
	old := t.TempDir()
	for _, sub := range []string{msgSubdir, seqSubdir, memberSubdir, roomSubdir} {
		if err := os.MkdirAll(filepath.Join(old, boardDirName, sub), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	c := decodeAs[createdBoard](t, e.do("POST", "/api/boards", map[string]any{"path": old, "mode": "register"}), 200)
	if c.Board.Format != 2 || c.Board.CanDirect {
		t.Fatalf("형식 2 게시판은 canDirect 가 false 여야 함: %+v", c.Board)
	}

	// 폴더가 없는 항목
	gone := t.TempDir()
	g := decodeAs[createdBoard](t, e.do("POST", "/api/boards", map[string]any{"path": gone, "mode": "init"}), 200)
	if err := os.RemoveAll(gone); err != nil {
		t.Fatal(err)
	}
	found := false
	for _, b := range decodeAs[[]boardSummary](t, e.do("GET", "/api/boards", nil), 200) {
		if b.ID == g.Board.ID {
			found = true
			if b.Exists || b.CanDirect {
				t.Fatalf("폴더가 없는 항목은 canDirect false: %+v", b)
			}
		}
	}
	if !found {
		t.Fatal("폴더가 없어도 항목은 목록에 있어야 함")
	}
}

func TestWebUpgradePlanAgentFilesQuery(t *testing.T) {
	e := newWebEnv(t)
	dir, id := e.addBoard()
	base := "/api/boards/" + id + "/upgrade"

	// 지침 파일이 하나도 없으면 existing(기본)은 할 일이 없고, all 은 세 파일을 만든다.
	plan := decodeAs[UpgradePlan](t, e.do("GET", base, nil), 200)
	if !plan.UpToDate {
		t.Fatalf("기본(existing) 계획: %+v", plan)
	}
	if p := decodeAs[UpgradePlan](t, e.do("GET", base+"?agentFiles=existing", nil), 200); !p.UpToDate {
		t.Fatalf("existing 계획: %+v", p)
	}
	all := decodeAs[UpgradePlan](t, e.do("GET", base+"?agentFiles=all", nil), 200)
	if all.UpToDate || len(all.Actions) != len(agentFiles) {
		t.Fatalf("all 계획은 지침 파일 %d개를 만들어야 함: %+v", len(agentFiles), all)
	}
	if none := decodeAs[UpgradePlan](t, e.do("GET", base+"?agentFiles=none", nil), 200); !none.UpToDate {
		t.Fatalf("none 계획: %+v", none)
	}
	wantError(t, "잘못된 쿼리", e.do("GET", base+"?agentFiles=bogus", nil), 400, `agentFiles 는 "existing", "all", "none" 중 하나여야 합니다`)
	for _, name := range agentFiles {
		if fileExists(filepath.Join(dir, name)) {
			t.Fatalf("계획만 볼 때는 %s 를 만들면 안 됨", name)
		}
	}
}

// 안내 블록을 다른 경로의 agora 로 쓴 게시판은 이 agora 로 봐도 패치가 필요하지 않다.
func TestWebSummaryIgnoresExecutablePathDifference(t *testing.T) {
	e := newWebEnv(t)
	useExecutable(t, `C:\tools\a\agora.exe`)
	dir := t.TempDir()
	c := decodeAs[createdBoard](t, e.do("POST", "/api/boards", map[string]any{"path": dir, "mode": "init", "agentFiles": true}), 200)
	if c.Board.NeedsUpgrade {
		t.Fatalf("방금 만든 게시판: %+v", c.Board)
	}
	useExecutable(t, `D:\other\agora.exe`)
	list := decodeAs[[]boardSummary](t, e.do("GET", "/api/boards", nil), 200)
	if len(list) != 1 || list[0].NeedsUpgrade || len(list[0].UpgradeReasons) != 0 {
		t.Fatalf("경로만 다르면 needsUpgrade 가 false 여야 함: %+v", list)
	}
	plan := decodeAs[UpgradePlan](t, e.do("GET", "/api/boards/"+c.Board.ID+"/upgrade", nil), 200)
	if !plan.UpToDate {
		t.Fatalf("계획: %+v", plan)
	}
}
