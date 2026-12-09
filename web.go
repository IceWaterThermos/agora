package main

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"crypto/subtle"
	"embed"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"mime"
	"net"
	"net/http"
	"os"
	"os/exec"
	"os/signal"
	"path"
	"path/filepath"
	"runtime"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"
	"unicode/utf8"
)

// agora web 은 이 PC 에서만 열리는 웹 관리 화면이다. 게시판 만들기·등록·패치, 방 관리, 실시간 대화, 사용자 지시 보내기를
// 하나의 HTTP 서버로 제공한다. 화면(web/dist)은 실행 파일에 내장한다.
//
// 보안: 127.0.0.1 에서만 듣고, Host·Origin 을 확인해 DNS 리바인딩과 다른 사이트의 요청을 막는다.
// /api/ 는 접근 토큰 쿠키가 있어야 하고, 쓰기 요청은 JSON 만 받는다. 사용자 지시와 해결 처리는 이 PC 의 서명 키로 서명한다.

//go:embed all:web/dist
var webDist embed.FS

const (
	webTokenFileName = "web_token"
	webCookieName    = "agora_token"

	maxRequestBody = 1 << 20 // 요청 본문 상한(1MB)
	maxBodyRunes   = 20000   // 글 본문·해결 요약 상한
	maxTitleRunes  = 200
	maxTopicRunes  = 200

	onlineWindow = 10 * time.Minute // 마지막 활동이 이 안이면 접속 중으로 본다
	fsEntryLimit = 500              // 디렉터리 탐색 한 번에 돌려줄 하위 디렉터리 수
)

// 실시간 전송(SSE) 주기. 테스트에서 줄일 수 있게 변수로 둔다.
var (
	sseScanInterval    = time.Second
	sseMembersInterval = 5 * time.Second
	ssePingInterval    = 15 * time.Second
)

// ---------------------------------------------------------------- 명령

func cmdWeb(args []string) error {
	o, err := parseArgs(args, []string{"no-open"}, []string{"port"})
	if err != nil {
		return helpOK(err)
	}
	if len(o.pos) > 0 {
		return fmt.Errorf("알 수 없는 인자: %s (agora help 참고)", o.pos[0])
	}
	port := 7420
	if v := strings.TrimSpace(o.str("port")); v != "" {
		n, err := strconv.Atoi(v)
		if err != nil || n < 0 || n > 65535 {
			return fmt.Errorf("--port 값이 올바르지 않습니다: %q (1~65535, 0 은 빈 포트 자동 선택)", v)
		}
		port = n
	}

	token, err := loadWebToken()
	if err != nil {
		return err
	}
	priv, err := loadUserKey(true)
	if err != nil {
		return err
	}
	ln, err := net.Listen("tcp", fmt.Sprintf("127.0.0.1:%d", port))
	if err != nil {
		return fmt.Errorf("127.0.0.1:%d 에서 열 수 없습니다(이미 쓰고 있는 포트일 수 있습니다). --port 로 다른 포트를 지정하세요: %w", port, err)
	}
	port = ln.Addr().(*net.TCPAddr).Port
	ws := newWebServer(port, token, priv)

	url := fmt.Sprintf("http://127.0.0.1:%d/?token=%s", port, token)
	fmt.Fprintf(stdout, "agora web %s — %s\n", version, url)
	fmt.Fprintln(stdout, "이 주소(접근 토큰 포함)를 브라우저로 여세요. 토큰은 다른 사람과 공유하지 마세요. 종료: Ctrl+C")
	if !o.flag("no-open") {
		if err := openBrowser(url); err != nil {
			fmt.Fprintf(stderr, "경고: 브라우저를 열지 못했습니다(위 주소를 직접 여세요): %v\n", err)
		}
	}

	// Ctrl+C 를 받으면 컨텍스트를 취소한다. 요청 컨텍스트가 이 컨텍스트에서 나오므로 실시간 연결도 함께 끝난다.
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt)
	defer stop()
	srv := &http.Server{
		Handler:           ws.handler(),
		ReadHeaderTimeout: 10 * time.Second,
		BaseContext:       func(net.Listener) context.Context { return ctx },
	}
	errCh := make(chan error, 1)
	go func() { errCh <- srv.Serve(ln) }()
	select {
	case err := <-errCh:
		if errors.Is(err, http.ErrServerClosed) {
			return nil
		}
		return err
	case <-ctx.Done():
	}
	shutCtx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	if err := srv.Shutdown(shutCtx); err != nil {
		srv.Close()
	}
	return nil
}

// openBrowser 는 기본 브라우저로 주소를 연다. 열기를 시작하지 못했을 때만 오류다.
func openBrowser(url string) error {
	var cmd *exec.Cmd
	switch runtime.GOOS {
	case "windows":
		cmd = exec.Command("rundll32", "url.dll,FileProtocolHandler", url)
	case "darwin":
		cmd = exec.Command("open", url)
	default:
		cmd = exec.Command("xdg-open", url)
	}
	return cmd.Start()
}

// loadWebToken 은 웹 접근 토큰을 읽는다. 파일은 32바이트 난수의 hex(64자)+개행이며 없으면 0600 으로 만든다.
func loadWebToken() (string, error) {
	dir, err := ensureConfigDir()
	if err != nil {
		return "", err
	}
	p := filepath.Join(dir, webTokenFileName)
	tok, err := readWebToken(p)
	if err == nil || !errors.Is(err, fs.ErrNotExist) {
		return tok, err
	}
	b := make([]byte, 32)
	if _, err := rand.Read(b); err != nil {
		return "", err
	}
	tok = hex.EncodeToString(b)
	f, err := os.OpenFile(p, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
	if err != nil {
		if errors.Is(err, fs.ErrExist) {
			return readWebToken(p)
		}
		return "", err
	}
	_, werr := f.WriteString(tok + "\n")
	if cerr := f.Close(); werr == nil {
		werr = cerr
	}
	if werr != nil {
		os.Remove(p)
		return "", werr
	}
	return tok, nil
}

// readWebToken 은 토큰 파일을 읽는다. 다른 프로세스가 막 만드는 중이라 내용이 덜 쓰였을 수 있어 잠시 재시도한다.
// 오류에는 토큰 값을 넣지 않는다.
func readWebToken(p string) (string, error) {
	var lastErr error
	for i := 0; i < 5; i++ {
		data, err := os.ReadFile(p)
		if err != nil {
			return "", err
		}
		tok := strings.TrimSpace(string(data))
		if raw, derr := hex.DecodeString(tok); derr == nil && len(raw) == 32 {
			return tok, nil
		}
		lastErr = fmt.Errorf("웹 접근 토큰 파일이 손상되었습니다: %s (지우면 새로 만듭니다)", p)
		time.Sleep(20 * time.Millisecond)
	}
	return "", lastErr
}

// ---------------------------------------------------------------- 서버

type webServer struct {
	port  int
	token string
	priv  ed25519.PrivateKey
	pub   string     // publicKeyString(priv)
	regMu sync.Mutex // 게시판 목록(레지스트리)의 읽기-고치기-쓰기를 한 번에 하나씩만 하게 한다.

	static  fs.FS    // web/dist
	hosts   []string // 허용하는 Host 헤더(소문자)
	origins []string // 허용하는 Origin 헤더(소문자)
}

func newWebServer(port int, token string, priv ed25519.PrivateKey) *webServer {
	static, err := fs.Sub(webDist, "web/dist")
	if err != nil {
		static = webDist
	}
	ws := &webServer{port: port, token: token, priv: priv, pub: publicKeyString(priv), static: static}
	for _, h := range []string{"127.0.0.1", "localhost"} {
		host := fmt.Sprintf("%s:%d", h, port)
		ws.hosts = append(ws.hosts, host)
		ws.origins = append(ws.origins, "http://"+host)
	}
	return ws
}

func (ws *webServer) handler() http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /api/meta", ws.handleMeta)
	mux.HandleFunc("GET /api/fs", ws.handleFS)
	mux.HandleFunc("GET /api/boards", ws.handleBoards)
	mux.HandleFunc("POST /api/boards", ws.handleCreateBoard)
	mux.HandleFunc("DELETE /api/boards/{id}", ws.handleDeleteBoard)
	mux.HandleFunc("GET /api/boards/{id}/upgrade", ws.handlePlanUpgrade)
	mux.HandleFunc("POST /api/boards/{id}/upgrade", ws.handleUpgrade)
	mux.HandleFunc("GET /api/boards/{id}/rooms", ws.handleRooms)
	mux.HandleFunc("POST /api/boards/{id}/rooms", ws.handleSaveRoom)
	mux.HandleFunc("GET /api/boards/{id}/members", ws.handleMembers)
	mux.HandleFunc("GET /api/boards/{id}/messages", ws.handleMessages)
	mux.HandleFunc("GET /api/boards/{id}/threads/{n}", ws.handleThread)
	mux.HandleFunc("POST /api/boards/{id}/messages", ws.handlePostMessage)
	mux.HandleFunc("POST /api/boards/{id}/messages/{n}/resolve", ws.handleResolve)
	mux.HandleFunc("GET /api/boards/{id}/stream", ws.handleStream)
	mux.HandleFunc("/api/", func(w http.ResponseWriter, r *http.Request) {
		writeErr(w, http.StatusNotFound, "알 수 없는 API 경로입니다")
	})
	mux.HandleFunc("/", ws.handleStatic)
	return ws.secure(mux)
}

// secure 는 모든 요청에 보안 헤더를 붙이고 Host·토큰·Origin·Content-Type·본문 크기를 차례로 확인한다.
func (ws *webServer) secure(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		h := w.Header()
		h.Set("X-Content-Type-Options", "nosniff")
		h.Set("Referrer-Policy", "no-referrer") // 주소에 토큰이 들어 있는 첫 화면의 주소가 다른 곳으로 새지 않게 한다.
		h.Set("X-Frame-Options", "DENY")

		if !containsFold(ws.hosts, r.Host) {
			writeErr(w, http.StatusForbidden, "허용되지 않은 Host 입니다")
			return
		}
		if (r.URL.Path == "/api" || strings.HasPrefix(r.URL.Path, "/api/")) && !ws.hasToken(r) {
			writeErr(w, http.StatusUnauthorized, "접근 토큰이 없거나 맞지 않습니다. 터미널에 표시된 주소(토큰 포함)로 다시 여세요")
			return
		}
		switch r.Method {
		case http.MethodPost, http.MethodPut, http.MethodPatch, http.MethodDelete:
			if origin := r.Header.Get("Origin"); origin != "" && !containsFold(ws.origins, origin) {
				writeErr(w, http.StatusForbidden, "허용되지 않은 Origin 입니다")
				return
			}
			if mt, _, err := mime.ParseMediaType(r.Header.Get("Content-Type")); err != nil || mt != "application/json" {
				writeErr(w, http.StatusUnsupportedMediaType, "Content-Type 은 application/json 이어야 합니다")
				return
			}
			if r.ContentLength > maxRequestBody {
				writeErr(w, http.StatusRequestEntityTooLarge, "요청 본문이 너무 큽니다(최대 1MB)")
				return
			}
		}
		r.Body = http.MaxBytesReader(w, r.Body, maxRequestBody)
		next.ServeHTTP(w, r)
	})
}

func containsFold(list []string, v string) bool {
	for _, s := range list {
		if strings.EqualFold(s, v) {
			return true
		}
	}
	return false
}

// tokenEqual 은 상수 시간으로 접근 토큰과 비교한다.
func (ws *webServer) tokenEqual(v string) bool {
	return subtle.ConstantTimeCompare([]byte(v), []byte(ws.token)) == 1
}

func (ws *webServer) hasToken(r *http.Request) bool {
	c, err := r.Cookie(webCookieName)
	return err == nil && ws.tokenEqual(c.Value)
}

// ---------------------------------------------------------------- 응답 도우미

func writeJSON(w http.ResponseWriter, status int, v any) {
	data, err := json.Marshal(v)
	if err != nil {
		status = http.StatusInternalServerError
		data = []byte(`{"error":"응답을 만들지 못했습니다"}`)
	}
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.WriteHeader(status)
	w.Write(data)
}

func writeErr(w http.ResponseWriter, status int, msg string) {
	writeJSON(w, status, map[string]string{"error": msg})
}

// readJSON 은 요청 본문을 JSON 으로 읽는다. 알 수 없는 필드는 무시한다. 실패하면 응답을 쓰고 false 를 돌려준다.
// allowEmpty 이면 본문이 비어 있어도 기본값으로 처리한다.
func readJSON(w http.ResponseWriter, r *http.Request, v any, allowEmpty bool) bool {
	err := json.NewDecoder(r.Body).Decode(v)
	if err == nil || (allowEmpty && errors.Is(err, io.EOF)) {
		return true
	}
	var tooBig *http.MaxBytesError
	if errors.As(err, &tooBig) {
		writeErr(w, http.StatusRequestEntityTooLarge, "요청 본문이 너무 큽니다(최대 1MB)")
		return false
	}
	writeErr(w, http.StatusBadRequest, "요청 본문(JSON)을 해석하지 못했습니다: "+err.Error())
	return false
}

// openBoard 는 경로의 {id} 로 등록된 게시판과 그 저장소를 찾는다. 실패하면 응답을 쓰고 false 를 돌려준다.
func (ws *webServer) openBoard(w http.ResponseWriter, r *http.Request) (RegistryEntry, *Store, bool) {
	entry, found, err := findBoard(r.PathValue("id"))
	if err != nil {
		writeErr(w, http.StatusInternalServerError, "게시판 목록을 읽지 못했습니다: "+err.Error())
		return entry, nil, false
	}
	if !found {
		writeErr(w, http.StatusNotFound, "등록된 게시판이 아닙니다")
		return entry, nil, false
	}
	root := filepath.Join(entry.Path, boardDirName)
	if !isDir(root) {
		writeErr(w, http.StatusNotFound, "게시판 디렉터리(.agora)가 없습니다: "+entry.Path)
		return entry, nil, false
	}
	return entry, &Store{Root: root}, true
}

// checkUserKey 는 게시판의 사용자 서명 공개키가 이 PC 의 키인지 확인한다. 아니면 거절 사유를 돌려준다.
// AI 세션이 검증할 수 없는 사용자 지시를 보내지 않기 위해서다.
func (ws *webServer) checkUserKey(s *Store) string {
	switch key := s.userKey(); {
	case key == "":
		return "게시판에 사용자 서명 공개키가 없습니다. 먼저 게시판을 패치하세요"
	case key != ws.pub:
		return "게시판의 사용자 서명 공개키가 이 PC 의 키와 다릅니다"
	}
	return ""
}

func parseRFC3339(s string) time.Time {
	t, _ := time.Parse(time.RFC3339, s)
	return t
}

// ---------------------------------------------------------------- 정적 파일

func (ws *webServer) handleStatic(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet && r.Method != http.MethodHead {
		w.Header().Set("Allow", "GET, HEAD")
		writeErr(w, http.StatusMethodNotAllowed, "허용되지 않는 메서드입니다")
		return
	}
	if r.URL.Path == "/" {
		if tok := r.URL.Query().Get("token"); tok != "" && ws.tokenEqual(tok) {
			http.SetCookie(w, &http.Cookie{Name: webCookieName, Value: ws.token, Path: "/", HttpOnly: true, SameSite: http.SameSiteStrictMode})
			http.Redirect(w, r, "/", http.StatusSeeOther)
			return
		}
	}
	name := strings.TrimPrefix(path.Clean("/"+r.URL.Path), "/")
	if name == "" {
		name = "index.html"
	}
	if st, err := fs.Stat(ws.static, name); err == nil && st.IsDir() {
		name = path.Join(name, "index.html")
	}
	data, err := fs.ReadFile(ws.static, name)
	if err != nil {
		// 없는 경로는 화면(SPA)이 처리한다.
		name = "index.html"
		if data, err = fs.ReadFile(ws.static, name); err != nil {
			writeErr(w, http.StatusInternalServerError, "화면 파일을 찾을 수 없습니다")
			return
		}
	}
	if path.Base(name) == "index.html" {
		w.Header().Set("Cache-Control", "no-store")
	}
	http.ServeContent(w, r, name, time.Time{}, bytes.NewReader(data))
}

// ---------------------------------------------------------------- 메타·파일 탐색

func (ws *webServer) handleMeta(w http.ResponseWriter, r *http.Request) {
	writeJSON(w, http.StatusOK, struct {
		Version      string `json:"version"`
		LatestFormat int    `json:"latestFormat"`
		UserKey      string `json:"userKey"`
	}{version, latestFormat, ws.pub})
}

type fsRoot struct {
	Name string `json:"name"`
	Path string `json:"path"`
}

type fsEntry struct {
	Name     string `json:"name"`
	Path     string `json:"path"`
	HasAgora bool   `json:"hasAgora"`
}

// fsRoots 는 탐색을 시작할 위치다. Windows 는 있는 드라이브와 홈, 그 밖은 / 와 홈이다.
func fsRoots() []fsRoot {
	roots := []fsRoot{}
	if runtime.GOOS == "windows" {
		for c := 'A'; c <= 'Z'; c++ {
			p := string(c) + `:\`
			if _, err := os.Stat(p); err == nil {
				roots = append(roots, fsRoot{Name: p, Path: p})
			}
		}
	} else {
		roots = append(roots, fsRoot{Name: "/", Path: "/"})
	}
	if home, err := os.UserHomeDir(); err == nil && home != "" {
		roots = append(roots, fsRoot{Name: "홈", Path: home})
	}
	return roots
}

func (ws *webServer) handleFS(w http.ResponseWriter, r *http.Request) {
	roots := fsRoots()
	resp := struct {
		Path    string    `json:"path"`
		Parent  string    `json:"parent"`
		Entries []fsEntry `json:"entries"`
		Roots   []fsRoot  `json:"roots"`
	}{Entries: []fsEntry{}, Roots: roots}

	raw := strings.TrimSpace(r.URL.Query().Get("path"))
	if raw == "" {
		for _, rt := range roots {
			resp.Entries = append(resp.Entries, fsEntry{Name: rt.Name, Path: rt.Path, HasAgora: isDir(filepath.Join(rt.Path, boardDirName))})
		}
		writeJSON(w, http.StatusOK, resp)
		return
	}
	if !filepath.IsAbs(raw) {
		writeErr(w, http.StatusBadRequest, "절대 경로를 입력하세요")
		return
	}
	p := filepath.Clean(raw)
	st, err := os.Stat(p)
	if err != nil || !st.IsDir() {
		writeErr(w, http.StatusNotFound, "디렉터리를 찾을 수 없습니다: "+p)
		return
	}
	des, err := os.ReadDir(p)
	if err != nil {
		writeErr(w, http.StatusForbidden, "디렉터리를 읽을 수 없습니다: "+err.Error())
		return
	}
	var names []string
	for _, de := range des {
		name := de.Name()
		if strings.HasPrefix(name, ".") {
			continue
		}
		isDirEntry := de.IsDir()
		if !isDirEntry && de.Type()&(fs.ModeSymlink|fs.ModeIrregular) != 0 {
			isDirEntry = isDir(filepath.Join(p, name)) // 링크·접합점은 가리키는 곳이 디렉터리일 때만 넣는다.
		}
		if isDirEntry {
			names = append(names, name)
		}
	}
	sort.Slice(names, func(i, j int) bool { return strings.ToLower(names[i]) < strings.ToLower(names[j]) })
	if len(names) > fsEntryLimit {
		names = names[:fsEntryLimit]
	}
	for _, name := range names {
		full := filepath.Join(p, name)
		resp.Entries = append(resp.Entries, fsEntry{Name: name, Path: full, HasAgora: isDir(filepath.Join(full, boardDirName))})
	}
	resp.Path = p
	if parent := filepath.Dir(p); parent != p {
		resp.Parent = parent
	}
	writeJSON(w, http.StatusOK, resp)
}

// ---------------------------------------------------------------- 게시판

type boardSummary struct {
	ID             string   `json:"id"`
	Name           string   `json:"name"`
	Path           string   `json:"path"`
	Exists         bool     `json:"exists"`
	Format         int      `json:"format"`
	LatestFormat   int      `json:"latestFormat"`
	NeedsUpgrade   bool     `json:"needsUpgrade"`
	UpgradeReasons []string `json:"upgradeReasons"`
	KeyMismatch    bool     `json:"keyMismatch"`
	CanDirect      bool     `json:"canDirect"` // 웹에서 사용자 지시·해결 처리를 받아들일 수 있는 게시판(checkUserKey 통과)
	Rooms          int      `json:"rooms"`
	Members        int      `json:"members"`
	ActiveMembers  int      `json:"activeMembers"`
	OpenPosts      int      `json:"openPosts"`
	LastActivity   *string  `json:"lastActivity"`
}

// memberOnline 은 대기 중이거나 마지막 활동이 10분 안인 참가자를 접속 중으로 본다.
func memberOnline(m *Member, now time.Time) bool {
	if m.State == "waiting" {
		return true
	}
	t := parseRFC3339(m.LastSeen)
	return !t.IsZero() && now.Sub(t) < onlineWindow
}

// summary 는 목록에 보여 줄 게시판 요약이다. .agora 가 없어도 항목은 만들어, 화면에서 목록 제거를 고를 수 있게 한다.
func (ws *webServer) summary(e RegistryEntry) boardSummary {
	sum := boardSummary{ID: entryID(e.Path), Name: e.Name, Path: e.Path, LatestFormat: latestFormat, UpgradeReasons: []string{}}
	root := filepath.Join(e.Path, boardDirName)
	if !isDir(root) {
		return sum
	}
	sum.Exists = true
	s := &Store{Root: root}

	format, ferr := boardFormat(root)
	if ferr != nil {
		sum.NeedsUpgrade = true
		sum.UpgradeReasons = []string{ferr.Error()}
	} else {
		sum.Format = format
		plan, perr := planUpgrade(e.Path, UpgradeOptions{AgentFiles: AgentFilesExisting, Notice: true})
		if perr != nil {
			sum.NeedsUpgrade = true
			sum.UpgradeReasons = []string{perr.Error()}
		} else {
			sum.NeedsUpgrade = !plan.UpToDate
			// 서명 키 교체는 선택 행동이라 패치 사유에서 뺀다. 키 불일치는 keyMismatch 가 알린다.
			sum.UpgradeReasons = []string{}
			for _, a := range plan.Actions {
				if a != rekeyAction {
					sum.UpgradeReasons = append(sum.UpgradeReasons, a)
				}
			}
		}
	}
	if key := s.userKey(); key != "" && key != ws.pub {
		sum.KeyMismatch = true
	}
	sum.CanDirect = ws.checkUserKey(s) == ""

	if rooms, err := s.rooms(); err == nil {
		sum.Rooms = len(rooms)
	}
	now := time.Now()
	if members, err := s.members(); err == nil {
		sum.Members = len(members)
		for i := range members {
			if memberOnline(&members[i], now) {
				sum.ActiveMembers++
			}
		}
	}
	if msgs, _, err := s.scan(0); err == nil {
		ix := buildIndex(msgs)
		for _, m := range msgs {
			if isOpenRoot(m, ix) {
				sum.OpenPosts++
			}
		}
		if n := len(msgs); n > 0 {
			last := msgs[n-1].Time
			sum.LastActivity = &last
		}
	}
	return sum
}

func (ws *webServer) handleBoards(w http.ResponseWriter, r *http.Request) {
	reg, err := loadRegistry()
	if err != nil {
		writeErr(w, http.StatusInternalServerError, "게시판 목록을 읽지 못했습니다: "+err.Error())
		return
	}
	out := make([]boardSummary, 0, len(reg.Boards))
	for _, e := range reg.Boards {
		out = append(out, ws.summary(e))
	}
	writeJSON(w, http.StatusOK, out)
}

func (ws *webServer) handleCreateBoard(w http.ResponseWriter, r *http.Request) {
	var req struct {
		Path       string `json:"path"`
		Mode       string `json:"mode"`
		AgentFiles bool   `json:"agentFiles"`
		Force      bool   `json:"force"`
	}
	if !readJSON(w, r, &req, false) {
		return
	}
	req.Path = strings.TrimSpace(req.Path)
	if req.Path == "" {
		writeErr(w, http.StatusBadRequest, "경로가 필요합니다")
		return
	}
	if !filepath.IsAbs(req.Path) {
		writeErr(w, http.StatusBadRequest, "절대 경로를 입력하세요")
		return
	}
	base, err := normalizeBoardPath(req.Path)
	if err != nil {
		writeErr(w, http.StatusBadRequest, err.Error())
		return
	}

	var report *InitReport
	switch req.Mode {
	case "init":
		if !isDir(base) {
			writeErr(w, http.StatusBadRequest, "디렉터리가 없습니다: "+base)
			return
		}
		if report, err = initBoard(base, InitOptions{AgentFiles: req.AgentFiles, Force: req.Force}); err != nil {
			writeErr(w, http.StatusInternalServerError, "게시판을 만들지 못했습니다: "+err.Error())
			return
		}
	case "register":
		root := filepath.Join(base, boardDirName)
		if !isDir(root) {
			writeErr(w, http.StatusBadRequest, "게시판(.agora)이 없습니다. '새로 만들기'를 고르세요")
			return
		}
		if _, err := ensureBoardUserKey(root); err != nil {
			writeErr(w, http.StatusInternalServerError, "사용자 서명 공개키를 기록하지 못했습니다: "+err.Error())
			return
		}
		report = &InitReport{Created: false, Protocol: "변경 없음", AgentFiles: []FileResult{}}
	default:
		writeErr(w, http.StatusBadRequest, `mode 는 "init" 또는 "register" 여야 합니다`)
		return
	}

	ws.regMu.Lock()
	entry, _, err := registerBoard(base)
	ws.regMu.Unlock()
	if err != nil {
		writeErr(w, http.StatusInternalServerError, "게시판 목록에 등록하지 못했습니다: "+err.Error())
		return
	}
	writeJSON(w, http.StatusOK, struct {
		Board  boardSummary `json:"board"`
		Report *InitReport  `json:"report"`
	}{ws.summary(entry), report})
}

func (ws *webServer) handleDeleteBoard(w http.ResponseWriter, r *http.Request) {
	ws.regMu.Lock()
	removed, err := unregisterBoard(r.PathValue("id"))
	ws.regMu.Unlock()
	if err != nil {
		writeErr(w, http.StatusInternalServerError, "게시판 목록을 고치지 못했습니다: "+err.Error())
		return
	}
	if !removed {
		writeErr(w, http.StatusNotFound, "등록된 게시판이 아닙니다")
		return
	}
	writeJSON(w, http.StatusOK, map[string]bool{"ok": true})
}

func (ws *webServer) handlePlanUpgrade(w http.ResponseWriter, r *http.Request) {
	entry, _, ok := ws.openBoard(w, r)
	if !ok {
		return
	}
	mode := r.URL.Query().Get("agentFiles")
	switch mode {
	case "":
		mode = AgentFilesExisting
	case AgentFilesExisting, AgentFilesAll, AgentFilesNone:
	default:
		writeErr(w, http.StatusBadRequest, `agentFiles 는 "existing", "all", "none" 중 하나여야 합니다`)
		return
	}
	plan, err := planUpgrade(entry.Path, UpgradeOptions{AgentFiles: mode, Notice: true})
	if err != nil {
		writeErr(w, http.StatusInternalServerError, err.Error())
		return
	}
	writeJSON(w, http.StatusOK, plan)
}

func (ws *webServer) handleUpgrade(w http.ResponseWriter, r *http.Request) {
	entry, _, ok := ws.openBoard(w, r)
	if !ok {
		return
	}
	var req struct {
		AgentFiles string `json:"agentFiles"`
		Notice     *bool  `json:"notice"`
		Rekey      bool   `json:"rekey"`
	}
	if !readJSON(w, r, &req, true) {
		return
	}
	switch req.AgentFiles {
	case "":
		req.AgentFiles = AgentFilesExisting
	case AgentFilesExisting, AgentFilesAll, AgentFilesNone:
	default:
		writeErr(w, http.StatusBadRequest, `agentFiles 는 "existing", "all", "none" 중 하나여야 합니다`)
		return
	}
	notice := req.Notice == nil || *req.Notice
	rep, err := upgradeBoard(entry.Path, UpgradeOptions{AgentFiles: req.AgentFiles, Notice: notice, Rekey: req.Rekey})
	if err != nil {
		writeErr(w, http.StatusInternalServerError, "게시판을 패치하지 못했습니다: "+err.Error())
		return
	}
	writeJSON(w, http.StatusOK, rep)
}

// ---------------------------------------------------------------- 방

type roomView struct {
	Name    string  `json:"name"`
	Topic   string  `json:"topic"`
	Created string  `json:"created"`
	Members int     `json:"members"`
	Open    int     `json:"open"`
	Total   int     `json:"total"`
	Last    *string `json:"last"`
}

func roomViews(s *Store) ([]roomView, error) {
	rooms, err := s.rooms()
	if err != nil {
		return nil, err
	}
	msgs, _, err := s.scan(0)
	if err != nil {
		return nil, err
	}
	members, _ := s.members()
	ix := buildIndex(msgs)
	type stat struct {
		total, open int
		last        string
	}
	stats := map[string]*stat{}
	for _, m := range msgs {
		name := roomOf(m)
		st := stats[name]
		if st == nil {
			st = &stat{}
			stats[name] = st
		}
		st.total++
		if isOpenRoot(m, ix) {
			st.open++
		}
		st.last = m.Time
	}
	out := make([]roomView, 0, len(rooms))
	for _, r := range rooms {
		v := roomView{Name: r.Name, Topic: r.Topic, Created: r.Created}
		for i := range members {
			if members[i].inRoom(r.Name) {
				v.Members++
			}
		}
		if st := stats[r.Name]; st != nil {
			v.Total, v.Open = st.total, st.open
			last := st.last
			v.Last = &last
		}
		out = append(out, v)
	}
	return out, nil
}

func (ws *webServer) handleRooms(w http.ResponseWriter, r *http.Request) {
	_, s, ok := ws.openBoard(w, r)
	if !ok {
		return
	}
	views, err := roomViews(s)
	if err != nil {
		writeErr(w, http.StatusInternalServerError, "방 목록을 읽지 못했습니다: "+err.Error())
		return
	}
	writeJSON(w, http.StatusOK, views)
}

func (ws *webServer) handleSaveRoom(w http.ResponseWriter, r *http.Request) {
	_, s, ok := ws.openBoard(w, r)
	if !ok {
		return
	}
	var req struct {
		Name  string `json:"name"`
		Topic string `json:"topic"`
	}
	if !readJSON(w, r, &req, false) {
		return
	}
	name, err := parseRoomName(req.Name, false)
	if err != nil {
		writeErr(w, http.StatusBadRequest, err.Error())
		return
	}
	topic := strings.TrimSpace(req.Topic)
	if utf8.RuneCountInString(topic) > maxTopicRunes {
		writeErr(w, http.StatusBadRequest, fmt.Sprintf("방 주제는 %d자 이내로 쓰세요", maxTopicRunes))
		return
	}
	if s.roomExists(name) {
		// 있는 방은 새 주제가 비어 있지 않고 다를 때만 주제를 바꾼다.
		if topic != "" {
			room, err := s.loadRoom(name)
			if err != nil {
				writeErr(w, http.StatusInternalServerError, "방 정보를 읽지 못했습니다: "+err.Error())
				return
			}
			if room.Topic != topic {
				room.Topic = topic
				if err := s.saveRoom(room); err != nil {
					writeErr(w, http.StatusInternalServerError, "방 정보를 저장하지 못했습니다: "+err.Error())
					return
				}
			}
		}
	} else {
		if topic == "" {
			writeErr(w, http.StatusBadRequest, "새 방에는 주제가 필요합니다")
			return
		}
		room := &Room{Name: name, Topic: topic, Created: time.Now().Format(time.RFC3339), CreatedBy: UserID}
		if err := s.saveRoom(room); err != nil {
			writeErr(w, http.StatusInternalServerError, "방을 만들지 못했습니다: "+err.Error())
			return
		}
	}
	views, err := roomViews(s)
	if err != nil {
		writeErr(w, http.StatusInternalServerError, "방 목록을 읽지 못했습니다: "+err.Error())
		return
	}
	for _, v := range views {
		if v.Name == name {
			writeJSON(w, http.StatusOK, v)
			return
		}
	}
	writeErr(w, http.StatusInternalServerError, "저장한 방을 찾지 못했습니다: "+name)
}

// parseRoomSel 은 room 매개변수를 해석한다. 비었거나 * 이면 빈 문자열(전체)이다.
// 오류이면 HTTP 상태와 메시지를 돌려준다.
func parseRoomSel(s *Store, raw string) (sel string, status int, msg string) {
	raw = strings.TrimSpace(raw)
	if raw == "" || raw == "*" {
		return "", 0, ""
	}
	name, err := parseRoomName(raw, true)
	if err != nil {
		return "", http.StatusBadRequest, err.Error()
	}
	if name != RoomAll && !s.roomExists(name) {
		return "", http.StatusNotFound, "방을 찾을 수 없습니다: " + name
	}
	return name, 0, ""
}

// matchRoom 은 글이 방 선택에 해당하는지 알려 준다. 방을 고르면 그 방의 글과 모든 방 공지가, all 이면 공지만 해당한다.
func matchRoom(m Message, sel string) bool {
	if sel == "" {
		return true
	}
	if sel == RoomAll {
		return roomOf(m) == RoomAll
	}
	r := roomOf(m)
	return r == sel || r == RoomAll
}

// ---------------------------------------------------------------- 참가자

type memberView struct {
	ID       string   `json:"id"`
	Model    string   `json:"model"`
	Family   string   `json:"family"`
	Focus    string   `json:"focus"`
	Rooms    []string `json:"rooms"`
	State    string   `json:"state"`
	LastSeen string   `json:"lastSeen"`
	Online   bool     `json:"online"`
}

// memberViews 는 참가자 목록이다. sel 이 비어 있지 않으면 그 방을 보는 참가자만 넣고, 마지막 활동이 최근인 순서로 늘어놓는다.
func memberViews(s *Store, sel string) ([]memberView, error) {
	ms, err := s.members()
	if err != nil {
		return nil, err
	}
	sort.SliceStable(ms, func(i, j int) bool {
		return parseRFC3339(ms[i].LastSeen).After(parseRFC3339(ms[j].LastSeen))
	})
	now := time.Now()
	out := make([]memberView, 0, len(ms))
	for i := range ms {
		m := &ms[i]
		if sel != "" && !m.inRoom(sel) {
			continue
		}
		state := ""
		if m.State == "waiting" || m.State == "active" {
			state = m.State
		}
		out = append(out, memberView{
			ID: m.ID, Model: m.Model, Family: family(m.Model), Focus: m.Focus,
			Rooms: append([]string{}, m.roomList()...), State: state, LastSeen: m.LastSeen, Online: memberOnline(m, now),
		})
	}
	return out, nil
}

func (ws *webServer) handleMembers(w http.ResponseWriter, r *http.Request) {
	_, s, ok := ws.openBoard(w, r)
	if !ok {
		return
	}
	sel, status, msg := parseRoomSel(s, r.URL.Query().Get("room"))
	if msg != "" {
		writeErr(w, status, msg)
		return
	}
	views, err := memberViews(s, sel)
	if err != nil {
		writeErr(w, http.StatusInternalServerError, "참가자 목록을 읽지 못했습니다: "+err.Error())
		return
	}
	writeJSON(w, http.StatusOK, views)
}

// ---------------------------------------------------------------- 글

type messageView struct {
	ID       int      `json:"id"`
	Thread   int      `json:"thread"`
	ReplyTo  int      `json:"replyTo"`
	Room     string   `json:"room"`
	From     string   `json:"from"`
	To       []string `json:"to"`
	Kind     string   `json:"kind"`
	Title    string   `json:"title"`
	Body     string   `json:"body"`
	Files    []string `json:"files"`
	Time     string   `json:"time"`
	Verified bool     `json:"verified"`
	Resolved bool     `json:"resolved"`
	Replies  int      `json:"replies"`
}

// viewCtx 는 글을 화면용으로 바꿀 때 필요한 게시판 전체의 정보다(해결 상태, 스레드별 글 수, 사용자 서명 공개키).
type viewCtx struct {
	key     string
	ix      *boardIndex
	threads map[int]int // 스레드 번호 → 해결 처리 글을 뺀 글 수
}

func newViewCtx(all []Message, key string) *viewCtx {
	vc := &viewCtx{key: key, ix: buildIndex(all), threads: map[int]int{}}
	for _, m := range all {
		if m.Kind != KindResolve {
			vc.threads[m.Thread]++
		}
	}
	return vc
}

func (vc *viewCtx) view(m Message) messageView {
	v := messageView{
		ID: m.ID, Thread: m.Thread, ReplyTo: m.ReplyTo, Room: roomOf(m), From: m.From,
		To: m.To, Kind: m.Kind, Title: m.Title, Body: m.Body, Files: m.Files, Time: m.Time,
		Verified: m.From == UserID && verifyMessage(&m, vc.key),
		Resolved: vc.ix.resolved[m.ID] != nil,
	}
	if v.To == nil {
		v.To = []string{}
	}
	if v.Files == nil {
		v.Files = []string{}
	}
	if m.ReplyTo == 0 && m.Kind != KindResolve {
		if n := vc.threads[m.Thread] - 1; n > 0 { // 자기 자신은 뺀다.
			v.Replies = n
		}
	}
	return v
}

func (ws *webServer) handleMessages(w http.ResponseWriter, r *http.Request) {
	_, s, ok := ws.openBoard(w, r)
	if !ok {
		return
	}
	q := r.URL.Query()
	sel, status, msg := parseRoomSel(s, q.Get("room"))
	if msg != "" {
		writeErr(w, status, msg)
		return
	}
	after := 0
	if v := q.Get("after"); v != "" {
		n, err := strconv.Atoi(v)
		if err != nil || n < 0 {
			writeErr(w, http.StatusBadRequest, "after 는 0 이상의 숫자여야 합니다")
			return
		}
		after = n
	}
	limit := 200
	if v := q.Get("limit"); v != "" {
		n, err := strconv.Atoi(v)
		if err != nil || n < 1 || n > 1000 {
			writeErr(w, http.StatusBadRequest, "limit 는 1~1000 사이의 숫자여야 합니다")
			return
		}
		limit = n
	}
	all, safe, err := s.scan(0)
	if err != nil {
		writeErr(w, http.StatusInternalServerError, "글을 읽지 못했습니다: "+err.Error())
		return
	}
	var picked []Message
	for _, m := range all {
		if m.ID > after && matchRoom(m, sel) {
			picked = append(picked, m)
		}
	}
	if len(picked) > limit {
		picked = picked[len(picked)-limit:]
	}
	vc := newViewCtx(all, s.userKey())
	views := make([]messageView, 0, len(picked))
	for _, m := range picked {
		views = append(views, vc.view(m))
	}
	writeJSON(w, http.StatusOK, struct {
		Messages []messageView `json:"messages"`
		Last     int           `json:"last"`
	}{views, safe})
}

func (ws *webServer) handleThread(w http.ResponseWriter, r *http.Request) {
	_, s, ok := ws.openBoard(w, r)
	if !ok {
		return
	}
	n, err := strconv.Atoi(r.PathValue("n"))
	if err != nil || n <= 0 {
		writeErr(w, http.StatusBadRequest, "글 번호가 올바르지 않습니다: "+r.PathValue("n"))
		return
	}
	all, _, err := s.scan(0)
	if err != nil {
		writeErr(w, http.StatusInternalServerError, "글을 읽지 못했습니다: "+err.Error())
		return
	}
	var target *Message
	for i := range all {
		if all[i].ID == n {
			target = &all[i]
			break
		}
	}
	if target == nil {
		writeErr(w, http.StatusNotFound, fmt.Sprintf("글 #%d 이 없습니다", n))
		return
	}
	vc := newViewCtx(all, s.userKey())
	views := []messageView{}
	for _, m := range all {
		if m.Thread == target.Thread {
			views = append(views, vc.view(m))
		}
	}
	writeJSON(w, http.StatusOK, views)
}

// normalizeRecipients 는 받는 사람 목록을 소문자로 정리하고 빈 값·중복을 없앤 뒤 실제 참가자인지 확인한다.
func normalizeRecipients(s *Store, raw []string) ([]string, error) {
	out := []string{}
	seen := map[string]bool{}
	for _, v := range raw {
		id := strings.ToLower(strings.TrimSpace(v))
		if id == "" || seen[id] {
			continue
		}
		seen[id] = true
		if !memberIDPattern.MatchString(id) {
			return nil, fmt.Errorf("참가자가 아닙니다: %s", id)
		}
		if _, err := s.loadMember(id); err != nil {
			return nil, fmt.Errorf("참가자가 아닙니다: %s", id)
		}
		out = append(out, id)
	}
	return out, nil
}

func (ws *webServer) handlePostMessage(w http.ResponseWriter, r *http.Request) {
	_, s, ok := ws.openBoard(w, r)
	if !ok {
		return
	}
	var req struct {
		Room    string   `json:"room"`
		To      []string `json:"to"`
		Title   string   `json:"title"`
		Body    string   `json:"body"`
		ReplyTo int      `json:"replyTo"`
	}
	if !readJSON(w, r, &req, false) {
		return
	}
	if msg := ws.checkUserKey(s); msg != "" {
		writeErr(w, http.StatusConflict, msg)
		return
	}
	body, title := strings.TrimSpace(req.Body), strings.TrimSpace(req.Title)
	switch {
	case body == "":
		writeErr(w, http.StatusBadRequest, "본문이 필요합니다")
		return
	case utf8.RuneCountInString(body) > maxBodyRunes:
		writeErr(w, http.StatusBadRequest, fmt.Sprintf("본문은 %d자 이내로 쓰세요", maxBodyRunes))
		return
	case utf8.RuneCountInString(title) > maxTitleRunes:
		writeErr(w, http.StatusBadRequest, fmt.Sprintf("제목은 %d자 이내로 쓰세요", maxTitleRunes))
		return
	case req.ReplyTo < 0:
		writeErr(w, http.StatusBadRequest, "replyTo 가 올바르지 않습니다")
		return
	}
	to, err := normalizeRecipients(s, req.To)
	if err != nil {
		writeErr(w, http.StatusBadRequest, err.Error())
		return
	}

	m := Message{To: to, Kind: KindDirective, Title: title, Body: body}
	if req.ReplyTo == 0 {
		if strings.TrimSpace(req.Room) == "" {
			writeErr(w, http.StatusBadRequest, "방을 지정하세요")
			return
		}
		room, err := parseRoomName(req.Room, true)
		if err != nil {
			writeErr(w, http.StatusBadRequest, err.Error())
			return
		}
		if room != RoomAll && !s.roomExists(room) {
			writeErr(w, http.StatusNotFound, "방을 찾을 수 없습니다: "+room)
			return
		}
		m.Room = room
	} else {
		parent, err := s.loadMessage(req.ReplyTo)
		if errors.Is(err, fs.ErrNotExist) {
			writeErr(w, http.StatusNotFound, fmt.Sprintf("글 #%d 이 없습니다", req.ReplyTo))
			return
		}
		if err != nil {
			writeErr(w, http.StatusInternalServerError, "원글을 읽지 못했습니다: "+err.Error())
			return
		}
		m.Room, m.Thread, m.ReplyTo = roomOf(*parent), parent.Thread, parent.ID
		if len(m.To) == 0 && parent.From != UserID && parent.From != SystemID {
			m.To = []string{parent.From}
		}
	}
	if err := s.addMessageSigned(&m, ws.priv); err != nil {
		writeErr(w, http.StatusInternalServerError, "글을 저장하지 못했습니다: "+err.Error())
		return
	}
	writeJSON(w, http.StatusOK, newViewCtx(nil, s.userKey()).view(m))
}

func (ws *webServer) handleResolve(w http.ResponseWriter, r *http.Request) {
	_, s, ok := ws.openBoard(w, r)
	if !ok {
		return
	}
	n, err := strconv.Atoi(r.PathValue("n"))
	if err != nil || n <= 0 {
		writeErr(w, http.StatusBadRequest, "글 번호가 올바르지 않습니다: "+r.PathValue("n"))
		return
	}
	var req struct {
		Body string `json:"body"`
	}
	if !readJSON(w, r, &req, true) {
		return
	}
	if msg := ws.checkUserKey(s); msg != "" {
		writeErr(w, http.StatusConflict, msg)
		return
	}
	body := strings.TrimSpace(req.Body)
	if utf8.RuneCountInString(body) > maxBodyRunes {
		writeErr(w, http.StatusBadRequest, fmt.Sprintf("본문은 %d자 이내로 쓰세요", maxBodyRunes))
		return
	}
	target, err := s.loadMessage(n)
	if errors.Is(err, fs.ErrNotExist) {
		writeErr(w, http.StatusNotFound, fmt.Sprintf("글 #%d 이 없습니다", n))
		return
	}
	if err != nil {
		writeErr(w, http.StatusInternalServerError, "글을 읽지 못했습니다: "+err.Error())
		return
	}
	all, _, err := s.scan(0)
	if err != nil {
		writeErr(w, http.StatusInternalServerError, "글을 읽지 못했습니다: "+err.Error())
		return
	}
	if buildIndex(all).resolved[n] != nil {
		writeErr(w, http.StatusConflict, fmt.Sprintf("이미 해결 처리된 글입니다(#%d)", n))
		return
	}
	m := Message{Room: roomOf(*target), Kind: KindResolve, ReplyTo: n, Thread: target.Thread, Body: body}
	if err := s.addMessageSigned(&m, ws.priv); err != nil {
		writeErr(w, http.StatusInternalServerError, "글을 저장하지 못했습니다: "+err.Error())
		return
	}
	writeJSON(w, http.StatusOK, newViewCtx(nil, s.userKey()).view(m))
}

// ---------------------------------------------------------------- 실시간(SSE)

// handleStream 은 새 글(message)과 참가자 변경(members)을 서버 전송 이벤트로 흘려 보낸다.
// 연결 직후 참가자 목록과 after 이후의 글을 보내고, 그 뒤 주기적으로 게시판을 다시 읽는다.
func (ws *webServer) handleStream(w http.ResponseWriter, r *http.Request) {
	_, s, ok := ws.openBoard(w, r)
	if !ok {
		return
	}
	q := r.URL.Query()
	sel, status, msg := parseRoomSel(s, q.Get("room"))
	if msg != "" {
		writeErr(w, status, msg)
		return
	}
	cursor := 0
	if v := q.Get("after"); v != "" {
		n, err := strconv.Atoi(v)
		if err != nil || n < 0 {
			writeErr(w, http.StatusBadRequest, "after 는 0 이상의 숫자여야 합니다")
			return
		}
		cursor = n
	}
	// 브라우저가 자동으로 다시 연결하면 마지막으로 받은 글 번호를 알려 준다.
	if n, err := strconv.Atoi(strings.TrimSpace(r.Header.Get("Last-Event-ID"))); err == nil && n > cursor {
		cursor = n
	}
	flusher, ok := w.(http.Flusher)
	if !ok {
		writeErr(w, http.StatusInternalServerError, "이 연결은 실시간 전송(SSE)을 지원하지 않습니다")
		return
	}
	h := w.Header()
	h.Set("Content-Type", "text/event-stream")
	h.Set("Cache-Control", "no-cache")
	h.Set("Connection", "keep-alive")
	h.Set("X-Accel-Buffering", "no")
	w.WriteHeader(http.StatusOK)
	flusher.Flush()

	send := func(format string, args ...any) bool {
		if _, err := fmt.Fprintf(w, format, args...); err != nil {
			return false
		}
		flusher.Flush()
		return true
	}
	lastMembers := ""
	pushMembers := func(force bool) bool {
		data := []byte("[]")
		if views, err := memberViews(s, sel); err == nil {
			data, _ = json.Marshal(views)
		}
		if !force && string(data) == lastMembers {
			return true
		}
		lastMembers = string(data)
		return send("event: members\ndata: %s\n\n", data)
	}
	pushMessages := func() bool {
		msgs, safe, err := s.scan(cursor)
		if err != nil {
			return true // 다음 주기에 다시 시도한다.
		}
		var fresh []Message
		for _, m := range msgs {
			if matchRoom(m, sel) {
				fresh = append(fresh, m)
			}
		}
		if len(fresh) > 0 {
			// 해결 상태와 답글 수는 게시판 전체에서 계산한다.
			all, _, err := s.scan(0)
			if err != nil {
				return true
			}
			vc := newViewCtx(all, s.userKey())
			for _, m := range fresh {
				data, _ := json.Marshal(vc.view(m))
				if !send("id: %d\nevent: message\ndata: %s\n\n", m.ID, data) {
					return false
				}
			}
		}
		cursor = safe
		return true
	}

	if !pushMembers(true) || !pushMessages() {
		return
	}
	scanT := time.NewTicker(sseScanInterval)
	defer scanT.Stop()
	membersT := time.NewTicker(sseMembersInterval)
	defer membersT.Stop()
	pingT := time.NewTicker(ssePingInterval)
	defer pingT.Stop()
	for {
		select {
		case <-r.Context().Done():
			return
		case <-scanT.C:
			if !pushMessages() {
				return
			}
		case <-membersT.C:
			if !pushMembers(false) {
				return
			}
		case <-pingT.C:
			if !send("event: ping\ndata: {}\n\n") {
				return
			}
		}
	}
}
