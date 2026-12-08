package main

import (
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"time"
)

// 게시판 저장 구조
//
//	.agora/
//	  PROTOCOL.md          AI 세션이 따를 협업 규칙
//	  seq/000012           글 번호 예약 표식(빈 파일). O_EXCL 생성으로 번호 충돌을 막는다.
//	  msgs/000012.json     글 본문. 임시 파일에 쓴 뒤 이름을 바꿔 완성된 파일만 보이게 한다.
//	  members/<ID>.json    참가자 정보와 읽음 위치. 해당 참가자만 고쳐 쓴다.
//
// 글은 한 번 쓰면 바꾸지 않는다(append-only). 해결 처리도 resolve 글을 새로 쓰는 방식이라
// 여러 프로세스가 동시에 써도 서로의 파일을 덮어쓰지 않는다.
const (
	boardDirName = ".agora"
	msgSubdir    = "msgs"
	seqSubdir    = "seq"
	memberSubdir = "members"

	// 번호는 예약됐지만 본문 파일이 아직 없는 글을 "작성 중"으로 보는 시간.
	// 이 시간이 지나도 파일이 없으면 작성이 실패한 것으로 보고 건너뛴다.
	pendingGrace = 30 * time.Second
)

const (
	KindWork     = "work"     // 작업 공유(피드백 요청)
	KindQuestion = "question" // 질문
	KindNote     = "note"     // 알림·메모
	KindFeedback = "feedback" // 작업에 대한 피드백
	KindAnswer   = "answer"   // 질문에 대한 답
	KindReply    = "reply"    // 일반 답글
	KindLesson   = "lesson"   // 앞으로 신경 쓸 점(누적)
	KindResolve  = "resolve"  // 글 해결 처리·교훈 폐기
)

type Message struct {
	ID      int      `json:"id"`
	Thread  int      `json:"thread"`
	ReplyTo int      `json:"reply_to,omitempty"`
	From    string   `json:"from"`
	To      []string `json:"to,omitempty"` // 비어 있으면 모두에게
	Kind    string   `json:"kind"`
	Title   string   `json:"title,omitempty"`
	Files   []string `json:"files,omitempty"`
	Body    string   `json:"body,omitempty"`
	Time    string   `json:"time"`
}

type Member struct {
	ID       string `json:"id"`
	Model    string `json:"model"`
	Session  string `json:"session"`
	Focus    string `json:"focus,omitempty"`
	Joined   string `json:"joined"`
	LastSeen string `json:"last_seen"`
	State    string `json:"state,omitempty"` // active | waiting
	Cursor   int    `json:"cursor"`          // 이 번호까지 읽음
}

type Store struct {
	Root string // .agora 디렉터리 경로
}

var memberIDPattern = regexp.MustCompile(`^[a-z0-9._-]+@[a-z0-9._-]+$`)

func isDir(p string) bool {
	st, err := os.Stat(p)
	return err == nil && st.IsDir()
}

// findStore 는 --dir 로 받은 경로(프로젝트 디렉터리 또는 .agora 자체)를 쓰고,
// 없으면 현재 위치에서 상위로 올라가며 .agora 를 찾는다.
func findStore(explicit string) (*Store, error) {
	if explicit != "" {
		p, err := filepath.Abs(explicit)
		if err != nil {
			return nil, err
		}
		if filepath.Base(p) != boardDirName {
			p = filepath.Join(p, boardDirName)
		}
		if !isDir(p) {
			return nil, fmt.Errorf("게시판을 찾을 수 없습니다: %s (agora init 을 먼저 실행하세요)", p)
		}
		return &Store{Root: p}, nil
	}
	wd, err := os.Getwd()
	if err != nil {
		return nil, err
	}
	for dir := wd; ; {
		c := filepath.Join(dir, boardDirName)
		if isDir(c) {
			return &Store{Root: c}, nil
		}
		parent := filepath.Dir(dir)
		if parent == dir {
			break
		}
		dir = parent
	}
	return nil, errors.New("게시판(.agora)을 찾을 수 없습니다. 작업 디렉터리에서 agora init 을 먼저 실행하세요")
}

func initStore(projectDir string) (*Store, error) {
	root := filepath.Join(projectDir, boardDirName)
	for _, sub := range []string{msgSubdir, seqSubdir, memberSubdir} {
		if err := os.MkdirAll(filepath.Join(root, sub), 0o755); err != nil {
			return nil, err
		}
	}
	return &Store{Root: root}, nil
}

func fmtID(n int) string { return fmt.Sprintf("%06d", n) }

func (s *Store) seqIDs() ([]int, error) {
	entries, err := os.ReadDir(filepath.Join(s.Root, seqSubdir))
	if err != nil {
		return nil, err
	}
	ids := make([]int, 0, len(entries))
	for _, e := range entries {
		if e.IsDir() {
			continue
		}
		n, err := strconv.Atoi(e.Name())
		if err != nil || n <= 0 {
			continue
		}
		ids = append(ids, n)
	}
	sort.Ints(ids)
	return ids, nil
}

// reserveID 는 다음 글 번호를 원자적으로 예약한다.
// 같은 번호를 두 프로세스가 동시에 잡으려 하면 O_EXCL 때문에 한쪽만 성공하고, 다른 쪽은 다음 번호를 시도한다.
func (s *Store) reserveID() (int, error) {
	ids, err := s.seqIDs()
	if err != nil {
		return 0, err
	}
	n := 1
	if len(ids) > 0 {
		n = ids[len(ids)-1] + 1
	}
	for tries := 0; tries < 1000; tries++ {
		p := filepath.Join(s.Root, seqSubdir, fmtID(n))
		f, err := os.OpenFile(p, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0o644)
		if err == nil {
			f.Close()
			return n, nil
		}
		if errors.Is(err, fs.ErrExist) {
			n++
			continue
		}
		return 0, err
	}
	return 0, errors.New("글 번호를 예약하지 못했습니다")
}

func (s *Store) addMessage(m *Message) error {
	id, err := s.reserveID()
	if err != nil {
		return err
	}
	m.ID = id
	if m.Thread == 0 {
		m.Thread = id
	}
	if m.Time == "" {
		m.Time = time.Now().Format(time.RFC3339)
	}
	data, err := json.MarshalIndent(m, "", "  ")
	if err != nil {
		return err
	}
	final := filepath.Join(s.Root, msgSubdir, fmtID(id)+".json")
	if err := writeAtomic(final, data); err != nil {
		os.Remove(filepath.Join(s.Root, seqSubdir, fmtID(id)))
		return err
	}
	return nil
}

// writeAtomic 은 임시 파일에 다 쓴 뒤 이름을 바꿔, 읽는 쪽이 반쯤 쓰인 파일을 보지 않게 한다.
// Windows 에서는 다른 프로세스가 대상 파일을 읽는 순간 이름 바꾸기가 실패할 수 있어 잠시 재시도한다.
func writeAtomic(path string, data []byte) error {
	tmp := filepath.Join(filepath.Dir(path), ".tmp-"+filepath.Base(path)+"-"+randHex(4))
	if err := os.WriteFile(tmp, data, 0o644); err != nil {
		return err
	}
	var err error
	for i := 0; i < 40; i++ {
		if err = os.Rename(tmp, path); err == nil {
			return nil
		}
		time.Sleep(25 * time.Millisecond)
	}
	os.Remove(tmp)
	return err
}

func readRetry(path string) ([]byte, error) {
	var data []byte
	var err error
	for i := 0; i < 20; i++ {
		data, err = os.ReadFile(path)
		if err == nil || errors.Is(err, fs.ErrNotExist) {
			return data, err
		}
		time.Sleep(20 * time.Millisecond)
	}
	return nil, err
}

func (s *Store) loadMessage(id int) (*Message, error) {
	data, err := readRetry(filepath.Join(s.Root, msgSubdir, fmtID(id)+".json"))
	if err != nil {
		return nil, err
	}
	var m Message
	if err := json.Unmarshal(data, &m); err != nil {
		return nil, fmt.Errorf("글 #%d 파일이 손상되었습니다: %w", id, err)
	}
	return &m, nil
}

func (s *Store) isPending(id int) bool {
	st, err := os.Stat(filepath.Join(s.Root, seqSubdir, fmtID(id)))
	return err == nil && time.Since(st.ModTime()) < pendingGrace
}

// scan 은 after 보다 큰 번호의 글을 번호 순서대로 읽는다.
// safe 는 빠짐없이 확인한 마지막 번호다. 작성 중인 글(번호만 예약된 상태)을 만나면 그 앞에서 멈춰,
// 늦게 완성된 앞 번호 글을 읽음 위치가 건너뛰는 일이 없게 한다.
func (s *Store) scan(after int) ([]Message, int, error) {
	ids, err := s.seqIDs()
	if err != nil {
		return nil, after, err
	}
	var out []Message
	safe := after
	for _, id := range ids {
		if id <= after {
			continue
		}
		m, err := s.loadMessage(id)
		if err == nil {
			out = append(out, *m)
			safe = id
			continue
		}
		if s.isPending(id) {
			break
		}
		if !errors.Is(err, fs.ErrNotExist) {
			fmt.Fprintln(stderr, "경고:", err)
		}
		safe = id
	}
	return out, safe, nil
}

func (s *Store) memberPath(id string) string {
	return filepath.Join(s.Root, memberSubdir, id+".json")
}

func (s *Store) loadMember(id string) (*Member, error) {
	if !memberIDPattern.MatchString(id) {
		return nil, fmt.Errorf("잘못된 참가자 ID 형식입니다: %q (예: claude-opus-5.5@6c382c18)", id)
	}
	data, err := readRetry(s.memberPath(id))
	if err != nil {
		return nil, err
	}
	var m Member
	if err := json.Unmarshal(data, &m); err != nil {
		return nil, fmt.Errorf("참가자 파일이 손상되었습니다(%s): %w", id, err)
	}
	return &m, nil
}

func (s *Store) saveMember(m *Member) error {
	data, err := json.MarshalIndent(m, "", "  ")
	if err != nil {
		return err
	}
	return writeAtomic(s.memberPath(m.ID), data)
}

func (s *Store) members() ([]Member, error) {
	entries, err := os.ReadDir(filepath.Join(s.Root, memberSubdir))
	if err != nil {
		return nil, err
	}
	var out []Member
	for _, e := range entries {
		name := e.Name()
		if e.IsDir() || strings.HasPrefix(name, ".") || !strings.HasSuffix(name, ".json") {
			continue
		}
		m, err := s.loadMember(strings.TrimSuffix(name, ".json"))
		if err != nil {
			continue
		}
		out = append(out, *m)
	}
	return out, nil
}

func randHex(nBytes int) string {
	b := make([]byte, nBytes)
	if _, err := rand.Read(b); err != nil {
		return strconv.FormatInt(time.Now().UnixNano(), 16)
	}
	return hex.EncodeToString(b)
}

// normalizeToken 은 모델명·세션 ID 를 파일 이름과 명령줄에 안전한 소문자 토큰으로 바꾼다.
func normalizeToken(s string) string {
	s = strings.ToLower(strings.TrimSpace(s))
	var b strings.Builder
	prevDash := false
	for _, r := range s {
		switch {
		case r >= 'a' && r <= 'z', r >= '0' && r <= '9', r == '.', r == '_':
			b.WriteRune(r)
			prevDash = false
		case r == '-' || r == ' ' || r == '/' || r == ':' || r == '\\':
			if !prevDash && b.Len() > 0 {
				b.WriteRune('-')
				prevDash = true
			}
		}
	}
	return strings.Trim(b.String(), "-.")
}

// family 는 모델명의 계열을 돌려준다. 예: claude-opus-5.5 → claude, gpt-5.1-codex → gpt
func family(model string) string {
	if i := strings.IndexAny(model, "-."); i > 0 {
		return model[:i]
	}
	return model
}

func modelOf(memberID string) string {
	if i := strings.IndexByte(memberID, '@'); i > 0 {
		return memberID[:i]
	}
	return memberID
}

// Matches 는 대상 표기(참가자 ID, 모델명, 모델 계열, all)가 이 참가자를 가리키는지 판단한다.
func (m *Member) Matches(target string) bool {
	t := strings.ToLower(strings.TrimSpace(target))
	switch {
	case t == "":
		return false
	case t == "all" || t == "*":
		return true
	case t == m.ID || t == m.Model:
		return true
	}
	return strings.HasPrefix(m.Model, t+"-") || strings.HasPrefix(m.Model, t+".")
}

// isForMe 는 글이 나를 깨워야 하는지 판단한다. 내가 쓴 글과 해결 처리 글은 깨우지 않는다.
func isForMe(msg Message, me *Member) bool {
	if msg.From == me.ID || msg.Kind == KindResolve {
		return false
	}
	if len(msg.To) == 0 {
		return true
	}
	for _, t := range msg.To {
		if me.Matches(t) {
			return true
		}
	}
	return false
}

// boardIndex 는 전체 글에서 해결 상태와 답글 수를 계산한다.
type boardIndex struct {
	byID     map[int]*Message
	resolved map[int]*Message // 대상 글 번호 → 해결 처리 글
	feedback map[int]int      // 스레드 → 피드백 수
	replies  map[int]int      // 스레드 → 피드백 외 답글 수
}

func buildIndex(msgs []Message) *boardIndex {
	ix := &boardIndex{
		byID:     map[int]*Message{},
		resolved: map[int]*Message{},
		feedback: map[int]int{},
		replies:  map[int]int{},
	}
	for i := range msgs {
		m := &msgs[i]
		ix.byID[m.ID] = m
		switch m.Kind {
		case KindResolve:
			if m.ReplyTo != 0 {
				ix.resolved[m.ReplyTo] = m
			}
		case KindFeedback:
			ix.feedback[m.Thread]++
		case KindAnswer, KindReply:
			ix.replies[m.Thread]++
		}
	}
	return ix
}
