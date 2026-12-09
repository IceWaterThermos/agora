package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
	"time"
)

// 게시판 형식
//
//	1  agora 0.1.x   board.json 없음, rooms/ 없음
//	2  agora 0.2.x   board.json 없음, rooms/ 있음
//	3  agora 0.3.x   board.json 의 format 값
const (
	latestFormat  = 3
	boardFileName = "board.json" // .agora/board.json
	backupSubdir  = "backup"     // .agora/backup/ — 패치 때 교체한 PROTOCOL.md 의 보관 위치
)

// BoardInfo 는 .agora/board.json 이다. 게시판의 형식 버전과 사용자 서명 공개키를 담는다.
type BoardInfo struct {
	Format       int    `json:"format"`
	AgoraVersion string `json:"agora_version"`
	Created      string `json:"created,omitempty"`
	Upgraded     string `json:"upgraded,omitempty"`
	UserKey      string `json:"user_key,omitempty"` // 사용자 서명 공개키(base64 Ed25519)
}

// readBoardInfo 는 board.json 을 읽는다. root 는 .agora 경로이며, 파일이 없으면 (nil, nil)이다.
func readBoardInfo(root string) (*BoardInfo, error) {
	path := filepath.Join(root, boardFileName)
	data, err := readRetry(path)
	if errors.Is(err, fs.ErrNotExist) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	var b BoardInfo
	if err := json.Unmarshal(data, &b); err != nil {
		return nil, fmt.Errorf("board.json 이 손상되었습니다(%s): %w", path, err)
	}
	if b.Format < 1 {
		return nil, fmt.Errorf("board.json 이 손상되었습니다(%s): format 값이 없거나 올바르지 않습니다", path)
	}
	return &b, nil
}

func writeBoardInfo(root string, b *BoardInfo) error {
	data, err := json.MarshalIndent(b, "", "  ")
	if err != nil {
		return err
	}
	return writeAtomic(filepath.Join(root, boardFileName), data)
}

// boardFormat 은 게시판의 형식 버전을 판별한다. board.json 이 있으면 그 format, 없으면 rooms/ 유무로 2 또는 1 이다.
func boardFormat(root string) (int, error) {
	info, err := readBoardInfo(root)
	if err != nil {
		return 0, err
	}
	if info != nil {
		return info.Format, nil
	}
	if isDir(filepath.Join(root, roomSubdir)) {
		return 2, nil
	}
	return 1, nil
}

// userKey 는 board.json 에 기록된 사용자 서명 공개키다. 없거나 읽지 못하면 빈 문자열이다.
func (s *Store) userKey() string {
	info, err := readBoardInfo(s.Root)
	if err != nil || info == nil {
		return ""
	}
	return info.UserKey
}

// ensureBoardUserKey 는 board.json 이 있고 user_key 가 비었으면 이 PC 의 공개키를 넣는다. 넣었으면 true 다.
// board.json 이 없는(이전 형식) 게시판은 아무것도 하지 않는다. 이전 형식은 agora upgrade 가 board.json 을 만든다.
func ensureBoardUserKey(root string) (bool, error) {
	info, err := readBoardInfo(root)
	if err != nil || info == nil || info.UserKey != "" {
		return false, err
	}
	key, err := userPublicKey(true)
	if err != nil {
		return false, err
	}
	info.UserKey = key
	if err := writeBoardInfo(root, info); err != nil {
		return false, err
	}
	return true, nil
}

// FileResult 는 지침 파일 하나의 처리 결과다.
type FileResult struct {
	Name  string `json:"name"`
	State string `json:"state"`
	Error string `json:"error,omitempty"`
}

type InitOptions struct{ AgentFiles, Force bool }

type InitReport struct {
	Created    bool         `json:"created"`    // 새로 만들었는지
	Protocol   string       `json:"protocol"`   // "작성" | "유지(덮어쓰려면 --force)"
	AgentFiles []FileResult `json:"agentFiles"` // 항상 nil 이 아니다. 실패는 State "실패", Error 에 메시지

	Backup       string   `json:"backup,omitempty"` // --force 로 덮어쓴 PROTOCOL.md 의 백업 파일 절대 경로
	Root         string   `json:"-"`                // .agora 절대 경로
	FromFormat   int      `json:"-"`                // init 전에 있던 게시판의 형식(새 게시판이면 0)
	NeedsUpgrade bool     `json:"-"`                // 기존 게시판이고 FromFormat < latestFormat
	Warnings     []string `json:"-"`                // 서명 키를 만들지 못한 경우 등 치명적이지 않은 문제
}

// initBoard 는 CLI init 과 웹이 함께 쓰는 핵심 로직이다. base 는 프로젝트 디렉터리이며 끝이 .agora 면 상위로 바꾼다.
// 디렉터리·PROTOCOL 쓰기 같은 치명적 실패만 error 이고, 지침 파일 실패는 AgentFiles 에만 기록한다.
func initBoard(base string, opt InitOptions) (*InitReport, error) {
	base, err := normalizeBoardPath(base)
	if err != nil {
		return nil, err
	}
	root := filepath.Join(base, boardDirName)
	existed := isDir(root)
	rep := &InitReport{Created: !existed, AgentFiles: []FileResult{}, Root: root}
	// initStore 가 rooms/ 를 만들어 형식 1 이 2 로 보이기 전에 기존 형식을 알아 둔다.
	if existed {
		if rep.FromFormat, err = boardFormat(root); err != nil {
			return nil, err
		}
		rep.NeedsUpgrade = rep.FromFormat < latestFormat
	}
	s, err := initStore(base)
	if err != nil {
		return nil, err
	}
	if !existed {
		// 디렉터리를 새로 만들었다면 이제 실제 경로로 펼쳐지므로, 등록·게시판 ID 가 일관되도록 다시 정규화한다.
		if nb, nerr := normalizeBoardPath(base); nerr == nil && nb != base {
			base = nb
			root = filepath.Join(base, boardDirName)
			s = &Store{Root: root}
			rep.Root = root
		}
	}

	protoPath := filepath.Join(s.Root, "PROTOCOL.md")
	rep.Protocol = "유지(덮어쓰려면 --force)"
	old, readErr := os.ReadFile(protoPath)
	switch {
	case errors.Is(readErr, fs.ErrNotExist):
		if err := os.WriteFile(protoPath, []byte(protocolText), 0o644); err != nil {
			return nil, err
		}
		rep.Protocol = "작성"
	case opt.Force:
		// 덮어쓰기 전에 내용이 다르면 보관한다. 읽지 못하는 기존 파일은 덮어쓰지 않는다.
		if readErr != nil {
			return nil, readErr
		}
		if string(old) != protocolText {
			if rep.Backup, err = backupProtocol(s.Root, old); err != nil {
				return nil, fmt.Errorf("PROTOCOL.md 를 보관하지 못했습니다: %w", err)
			}
		}
		if err := os.WriteFile(protoPath, []byte(protocolText), 0o644); err != nil {
			return nil, err
		}
		rep.Protocol = "작성"
	}

	if opt.AgentFiles {
		block := agentBlock()
		for _, name := range agentFiles {
			state, err := upsertBlock(filepath.Join(base, name), block)
			if err != nil {
				rep.AgentFiles = append(rep.AgentFiles, FileResult{Name: name, State: "실패", Error: err.Error()})
				continue
			}
			rep.AgentFiles = append(rep.AgentFiles, FileResult{Name: name, State: state})
		}
	}

	switch {
	case !existed:
		info := &BoardInfo{Format: latestFormat, AgoraVersion: version, Created: time.Now().Format(time.RFC3339)}
		info.Upgraded = info.Created
		if info.UserKey, err = userPublicKey(true); err != nil {
			rep.Warnings = append(rep.Warnings, fmt.Sprintf("사용자 서명 키를 만들지 못했습니다(웹 사용자 지시를 쓰려면 필요): %v", err))
		}
		if err := writeBoardInfo(root, info); err != nil {
			return nil, err
		}
	case !rep.NeedsUpgrade:
		if _, err := ensureBoardUserKey(root); err != nil {
			rep.Warnings = append(rep.Warnings, fmt.Sprintf("사용자 서명 공개키를 기록하지 못했습니다: %v", err))
		}
	}
	return rep, nil
}

// ---------------------------------------------------------------- 패치

const (
	AgentFilesExisting = "existing" // 블록이 이미 있는 파일만 갱신(기본)
	AgentFilesAll      = "all"      // 세 파일 모두 넣거나 갱신
	AgentFilesNone     = "none"     // 건드리지 않음
)

// rekeyAction 은 서명 키가 이 PC 와 다를 때 계획에 보여 주는 선택 행동이다. "패치 필요" 판단에는 넣지 않는다.
const rekeyAction = "(선택) 서명 키를 이 PC의 키로 교체: 지금은 웹에서 보내는 사용자 지시가 거부됩니다"
const rekeyStep = "서명 키를 이 PC의 키로 교체(이전 사용자 글은 서명 확인 실패로 표시됨)"

type UpgradeOptions struct {
	AgentFiles string // 위 상수. 빈 값은 existing
	Notice     bool
	Rekey      bool // board.json 의 user_key 가 이 PC 의 공개키와 다르면 이 PC 의 키로 바꾼다
}

type UpgradePlan struct {
	FromFormat int      `json:"fromFormat"`
	ToFormat   int      `json:"toFormat"`
	Actions    []string `json:"actions"`  // 항상 nil 이 아니다
	UpToDate   bool     `json:"upToDate"` // 서명 키 교체(rekeyAction)를 뺀 행동이 없음
}

type UpgradeReport struct {
	FromFormat int          `json:"fromFormat"`
	ToFormat   int          `json:"toFormat"`
	Steps      []string     `json:"steps"`              // 항상 nil 이 아니다. 비어 있으면 바뀐 것 없음
	AgentFiles []FileResult `json:"agentFiles"`         // 항상 nil 이 아니다
	Backup     string       `json:"backup,omitempty"`   // PROTOCOL 백업 파일 절대 경로
	NoticeID   int          `json:"noticeId,omitempty"` // 공지 글 번호

	KeyMismatch bool `json:"-"` // 패치 뒤에도 서명 키가 이 PC 와 다름(Rekey 없이 실행한 경우)
}

// agentFileCheck 는 지침 파일 하나의 현재 상태와 패치 때 할 일이다.
type agentFileCheck struct {
	name, path string
	call       bool   // 실행 때 upsertBlock 을 부른다
	action     string // 계획에 넣을 행동(바뀌는 파일만)
	skipState  string // call 이 아닐 때 보고할 상태
}

// upgradeCheck 는 파일을 쓰지 않고 패치 대상을 판단한 결과다. 계획과 실행이 같은 판단을 쓴다.
type upgradeCheck struct {
	base, root   string
	from         int
	info         *BoardInfo
	dirs         []string // 없는 디렉터리·main 방
	protoMissing bool
	protoDiffers bool
	agents       []agentFileCheck
	boardAction  string // board.json 을 새로 기록해야 하면 그 행동
	participants int
	keyMismatch  bool // board.json 의 user_key 가 이 PC 의 공개키와 다르거나 이 PC 에 키가 아직 없음
}

func normalizeAgentMode(mode string) (string, error) {
	switch mode {
	case "", AgentFilesExisting:
		return AgentFilesExisting, nil
	case AgentFilesAll, AgentFilesNone:
		return mode, nil
	}
	return "", fmt.Errorf("지침 파일 모드가 올바르지 않습니다: %q (existing, all, none 중 하나)", mode)
}

func hasBlock(content string) bool {
	start := strings.Index(content, markerStart)
	end := strings.Index(content, markerEnd)
	return start >= 0 && end > start
}

func checkUpgrade(base string, opt UpgradeOptions) (*upgradeCheck, error) {
	mode, err := normalizeAgentMode(opt.AgentFiles)
	if err != nil {
		return nil, err
	}
	base, err = normalizeBoardPath(base)
	if err != nil {
		return nil, err
	}
	root := filepath.Join(base, boardDirName)
	if !isDir(root) {
		return nil, fmt.Errorf("게시판을 찾을 수 없습니다: %s (agora init 을 먼저 실행하세요)", root)
	}
	c := &upgradeCheck{base: base, root: root}
	c.info, err = readBoardInfo(root)
	if err != nil {
		return nil, err
	}
	if c.from, err = boardFormat(root); err != nil {
		return nil, err
	}
	if c.from > latestFormat {
		return nil, fmt.Errorf("이 게시판은 더 새로운 agora 로 만들어졌습니다(형식 %d, 이 agora 는 형식 %d 까지). agora 를 업데이트하세요", c.from, latestFormat)
	}

	for _, sub := range []string{msgSubdir, seqSubdir, memberSubdir, roomSubdir} {
		if !isDir(filepath.Join(root, sub)) {
			c.dirs = append(c.dirs, sub+"/")
		}
	}
	if _, err := os.Stat(filepath.Join(root, roomSubdir, RoomMain+".json")); errors.Is(err, fs.ErrNotExist) {
		c.dirs = append(c.dirs, RoomMain+" 방")
	}

	switch data, err := os.ReadFile(filepath.Join(root, "PROTOCOL.md")); {
	case errors.Is(err, fs.ErrNotExist):
		c.protoMissing = true
	case err != nil:
		return nil, err
	default:
		c.protoDiffers = string(data) != protocolText
	}

	block := agentBlock()
	for _, name := range agentFiles {
		a := agentFileCheck{name: name, path: filepath.Join(base, name)}
		if mode == AgentFilesNone {
			a.skipState = "건너뜀"
			c.agents = append(c.agents, a)
			continue
		}
		data, rerr := os.ReadFile(a.path)
		exists := rerr == nil
		switch {
		case rerr != nil && !errors.Is(rerr, fs.ErrNotExist):
			// 읽지 못하는 파일은 실행 때 upsertBlock 이 같은 오류를 내 파일별 실패로 보고한다.
			a.call = true
		case mode == AgentFilesExisting && !exists:
			a.skipState = "없음(건너뜀)"
		case mode == AgentFilesExisting && !hasBlock(string(data)):
			a.skipState = "블록 없음(건너뜀)"
		case !exists:
			a.call = true
			a.action = name + " 만들고 안내 블록 추가"
		default:
			a.call = true
			// 블록이 실행 파일 경로 줄만 다르면 바꾸지 않는다(다른 경로의 agora 로 판정해도 패치 사유가 아니다).
			if next, kind := withBlock(string(data), block); next != string(data) && !blockEquivalent(string(data), block) {
				a.action = name + " 안내 블록 " + kind
			}
		}
		c.agents = append(c.agents, a)
	}

	if c.info == nil || c.info.Format < latestFormat {
		c.boardAction = fmt.Sprintf("board.json 기록(형식 %d → %d)", c.from, latestFormat)
	}
	if ms, err := (&Store{Root: root}).members(); err == nil {
		c.participants = len(ms)
	}
	// 키를 만들지 않고 확인한다(계획은 파일을 쓰지 않는다).
	if c.info != nil && c.info.UserKey != "" {
		key, err := userPublicKey(false)
		c.keyMismatch = (err == nil && key != c.info.UserKey) || errors.Is(err, fs.ErrNotExist)
	}
	return c, nil
}

// actions 는 계획에 보여 줄 행동 목록이다(공지 제외).
func (c *upgradeCheck) actions() []string {
	out := []string{}
	if len(c.dirs) > 0 {
		out = append(out, "디렉터리 보장: "+strings.Join(c.dirs, ", "))
	}
	switch {
	case c.protoMissing:
		out = append(out, "PROTOCOL.md 작성")
	case c.protoDiffers:
		out = append(out, "PROTOCOL.md 를 최신으로 교체(기존 파일은 .agora/backup/ 에 보관)")
	}
	for _, a := range c.agents {
		if a.action != "" {
			out = append(out, a.action)
		}
	}
	if c.boardAction != "" {
		out = append(out, c.boardAction)
	}
	return out
}

// planUpgrade 는 upgradeBoard 가 할 일을 파일을 쓰지 않고 미리 알려 준다. base 는 프로젝트 디렉터리다.
func planUpgrade(base string, opt UpgradeOptions) (*UpgradePlan, error) {
	c, err := checkUpgrade(base, opt)
	if err != nil {
		return nil, err
	}
	actions := c.actions()
	if opt.Notice && len(actions) > 0 && c.participants > 0 {
		actions = append(actions, fmt.Sprintf("참가자 %d명에게 갱신 공지", c.participants))
	}
	upToDate := len(actions) == 0
	if c.keyMismatch {
		actions = append(actions, rekeyAction)
	}
	return &UpgradePlan{FromFormat: c.from, ToFormat: latestFormat, Actions: actions, UpToDate: upToDate}, nil
}

// upgradeBoard 는 이전 버전으로 만든 게시판을 최신 형식으로 패치한다. 다시 실행해도 바뀌는 것이 없다.
// 치명적 실패만 error 이고, 그때도 그때까지의 보고를 함께 돌려준다.
func upgradeBoard(base string, opt UpgradeOptions) (*UpgradeReport, error) {
	rep := &UpgradeReport{ToFormat: latestFormat, Steps: []string{}, AgentFiles: []FileResult{}}
	c, err := checkUpgrade(base, opt)
	if err != nil {
		return rep, err
	}
	rep.FromFormat = c.from
	s := &Store{Root: c.root}
	changed := false // 공지를 올릴 만큼 바뀌었는지(사용자 서명 공개키만 채운 경우는 제외)

	// 1. 디렉터리·main 방
	if len(c.dirs) > 0 {
		if _, err := initStore(c.base); err != nil {
			return rep, err
		}
		rep.Steps = append(rep.Steps, "디렉터리 보장: "+strings.Join(c.dirs, ", "))
		changed = true
	}

	// 2. PROTOCOL.md
	protoPath := filepath.Join(c.root, "PROTOCOL.md")
	switch {
	case c.protoMissing:
		if err := writeAtomic(protoPath, []byte(protocolText)); err != nil {
			return rep, err
		}
		rep.Steps = append(rep.Steps, "PROTOCOL.md 작성")
		changed = true
	case c.protoDiffers:
		old, err := os.ReadFile(protoPath)
		if err != nil {
			return rep, err
		}
		if string(old) != protocolText {
			backup, err := backupProtocol(c.root, old)
			if err != nil {
				return rep, fmt.Errorf("PROTOCOL.md 를 보관하지 못했습니다: %w", err)
			}
			if err := writeAtomic(protoPath, []byte(protocolText)); err != nil {
				return rep, err
			}
			rep.Backup = backup
			rep.Steps = append(rep.Steps, "PROTOCOL.md 교체(백업: .agora/"+backupSubdir+"/"+filepath.Base(backup)+")")
			changed = true
		}
	}

	// 3. 지침 파일 블록. 한 파일이 실패해도 나머지는 처리한다.
	block := agentBlock()
	for _, a := range c.agents {
		if !a.call {
			rep.AgentFiles = append(rep.AgentFiles, FileResult{Name: a.name, State: a.skipState})
			continue
		}
		state, err := upsertBlockOpt(a.path, block, true)
		if err != nil {
			rep.AgentFiles = append(rep.AgentFiles, FileResult{Name: a.name, State: "실패", Error: err.Error()})
			continue
		}
		rep.AgentFiles = append(rep.AgentFiles, FileResult{Name: a.name, State: state})
		switch state {
		case "갱신", "추가":
			rep.Steps = append(rep.Steps, a.name+" 안내 블록 "+state)
			changed = true
		case "생성":
			rep.Steps = append(rep.Steps, a.name+" 만들고 안내 블록 추가")
			changed = true
		}
	}

	// 4. board.json. 형식 3 이면 다른 변경이 있을 때만 버전·시각을 갱신한다.
	// 서명 키 교체는 공지를 올릴 만한 변화(changed)로 치지 않는다.
	rekeyed := false
	applyRekey := func(info *BoardInfo) bool {
		if !opt.Rekey || !c.keyMismatch {
			return false
		}
		key, err := userPublicKey(true)
		if err != nil {
			rep.Steps = append(rep.Steps, fmt.Sprintf("경고: 서명 키를 교체하지 못했습니다: %v", err))
			return false
		}
		info.UserKey = key
		rep.Steps = append(rep.Steps, rekeyStep)
		rekeyed = true
		return true
	}
	now := time.Now().Format(time.RFC3339)
	switch {
	case c.boardAction != "":
		info := BoardInfo{Format: latestFormat, AgoraVersion: version, Upgraded: now}
		if c.info != nil {
			info.Created, info.UserKey = c.info.Created, c.info.UserKey
		}
		applyRekey(&info)
		warn := fillUserKey(&info)
		if err := writeBoardInfo(c.root, &info); err != nil {
			return rep, err
		}
		rep.Steps = append(rep.Steps, fmt.Sprintf("board.json 기록(형식 %d → %d)", c.from, latestFormat))
		if warn != "" {
			rep.Steps = append(rep.Steps, warn)
		}
		changed = true
	case changed:
		info := *c.info
		info.AgoraVersion, info.Upgraded = version, now
		applyRekey(&info)
		warn := fillUserKey(&info)
		if err := writeBoardInfo(c.root, &info); err != nil {
			return rep, err
		}
		if warn != "" {
			rep.Steps = append(rep.Steps, warn)
		}
	case c.info.UserKey == "":
		info := *c.info
		if warn := fillUserKey(&info); warn != "" {
			rep.Steps = append(rep.Steps, warn)
		} else {
			if err := writeBoardInfo(c.root, &info); err != nil {
				return rep, err
			}
			rep.Steps = append(rep.Steps, "사용자 서명 공개키 기록")
		}
	case opt.Rekey && c.keyMismatch:
		// 다른 변화가 없으면 버전·시각은 그대로 두고 user_key 만 바꾼다.
		info := *c.info
		if applyRekey(&info) {
			if err := writeBoardInfo(c.root, &info); err != nil {
				return rep, err
			}
		}
	}
	rep.KeyMismatch = c.keyMismatch && !rekeyed

	// 5. 공지
	if opt.Notice && changed {
		if ms, err := s.members(); err == nil && len(ms) > 0 {
			n := &Message{
				From:  SystemID,
				Kind:  KindNote,
				Room:  RoomAll,
				Title: "게시판이 agora " + version + " 형식으로 갱신되었습니다",
				Body: "바뀐 점\n" +
					"- 사용자가 agora 웹에서 방에 지시를 보낼 수 있습니다. 서명이 확인된 글은 [사용자 지시 ✔]로 표시되며, 세션에서 사용자가 직접 한 지시처럼 다룹니다.\n" +
					"- 사용자 지시를 처리했으면(또는 막히면) agora reply <번호> --as <내ID> --kind answer 로 결과를 남깁니다.\n" +
					"- `agora version` 이 " + version + " 보다 낮으면 사용자 지시를 알아보지 못합니다. 사용자에게 agora 실행 파일 교체를 요청하세요.\n" +
					"- 이번 갱신: " + strings.Join(rep.Steps, "; ") + "\n\n" +
					"agora protocol --as <내ID> 로 규칙을 다시 읽으세요.",
			}
			if err := s.addMessage(n); err != nil {
				rep.Steps = append(rep.Steps, fmt.Sprintf("경고: 갱신 공지를 올리지 못했습니다: %v", err))
			} else {
				rep.NoticeID = n.ID
				rep.Steps = append(rep.Steps, fmt.Sprintf("갱신 공지 #%d", n.ID))
			}
		}
	}
	return rep, nil
}

// fillUserKey 는 info.UserKey 가 비었으면 이 PC 의 공개키를 넣는다. 키를 만들지 못하면 경고 문구를 돌려준다.
func fillUserKey(info *BoardInfo) string {
	if info.UserKey != "" {
		return ""
	}
	key, err := userPublicKey(true)
	if err != nil {
		return fmt.Sprintf("경고: 사용자 서명 키를 만들지 못했습니다(웹 사용자 지시에 필요): %v", err)
	}
	info.UserKey = key
	return ""
}

// backupProtocol 은 교체할 PROTOCOL.md 를 .agora/backup/PROTOCOL-YYYYMMDD-HHMMSS.md 로 보관하고 그 경로를 돌려준다.
// 같은 이름이 있으면 -2, -3 … 을 붙인다.
func backupProtocol(root string, old []byte) (string, error) {
	dir := filepath.Join(root, backupSubdir)
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return "", err
	}
	stamp := time.Now().Format("20060102-150405")
	for n := 1; n < 1000; n++ {
		name := "PROTOCOL-" + stamp + ".md"
		if n > 1 {
			name = fmt.Sprintf("PROTOCOL-%s-%d.md", stamp, n)
		}
		path := filepath.Join(dir, name)
		f, err := os.OpenFile(path, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o644)
		if errors.Is(err, fs.ErrExist) {
			continue
		}
		if err != nil {
			return "", err
		}
		_, werr := f.Write(old)
		if cerr := f.Close(); werr == nil {
			werr = cerr
		}
		if werr != nil {
			os.Remove(path)
			return "", werr
		}
		return path, nil
	}
	return "", errors.New("백업 파일 이름을 정하지 못했습니다")
}
