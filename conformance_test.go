package main

import (
	"bytes"
	"crypto/ed25519"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"regexp"
	"runtime"
	"strings"
	"testing"
)

// ---------------------------------------------------------------- 공용 파일(VERSION·assets) 규칙

func TestSharedAssetFiles(t *testing.T) {
	for name, content := range map[string]string{"VERSION": versionFile, "assets/agent-block.md": agentBlockFile, "assets/upgrade-notice.md": upgradeNoticeFile} {
		if strings.Contains(content, "\r") || strings.HasPrefix(content, "\ufeff") {
			t.Errorf("%s 는 LF·BOM 없음이어야 함", name)
		}
		if !strings.HasSuffix(content, "\n") || strings.HasSuffix(content, "\n\n") {
			t.Errorf("%s 는 개행 하나로 끝나야 함", name)
		}
	}
	if !regexp.MustCompile(`^\d+\.\d+\.\d+\n$`).MatchString(versionFile) || version != strings.TrimSuffix(versionFile, "\n") {
		t.Errorf("VERSION 형식: %q", versionFile)
	}

	if !strings.HasPrefix(agentBlockTemplate, markerStart+"\n") || !strings.HasSuffix(agentBlockTemplate, "\n"+markerEnd) {
		t.Errorf("안내 블록 틀은 마커로 시작하고 끝나야 함: %q", agentBlockTemplate)
	}
	if strings.Count(agentBlockTemplate, exeHintPlaceholder) != 1 || !strings.Contains(agentBlockTemplate, "따른다."+exeHintPlaceholder+"\n") {
		t.Error("{{EXE_HINT}} 는 세션 시작 줄 끝에 한 번 있어야 함")
	}
	with := renderAgentBlock(`C:\x\agora.exe`)
	if !strings.Contains(with, "따른다.\n"+exeHintPrefix+`C:\x\agora.exe`+"` 로 실행한다.\n- 게시판은") {
		t.Errorf("경로 줄이 세션 시작 줄 바로 다음에 와야 함: %q", with)
	}
	without := renderAgentBlock("")
	if strings.Contains(without, "{{") || strings.Contains(without, exeHintPrefix) {
		t.Errorf("경로가 없으면 경로 줄과 자리표시가 없어야 함: %q", without)
	}
	if strings.Replace(with, "\n"+exeHintPrefix+`C:\x\agora.exe`+"` 로 실행한다.", "", 1) != without {
		t.Error("경로 줄을 빼면 경로 없는 블록과 같아야 함")
	}

	if noticeTitle == "" || strings.Contains(noticeTitle, "\n") || strings.Contains(noticeTitle, stepsPlaceholder) {
		t.Errorf("공지 제목: %q", noticeTitle)
	}
	if strings.Count(noticeBodyTemplate, stepsPlaceholder) != 1 || strings.HasSuffix(noticeBodyTemplate, "\n") {
		t.Errorf("공지 본문 틀: %q", noticeBodyTemplate)
	}
	title, body := renderUpgradeNotice([]string{"가", "나"})
	if title != "게시판이 agora "+version+" 형식으로 갱신되었습니다" || strings.Contains(title+body, "{{") || !strings.Contains(body, "- 이번 갱신: 가; 나\n\n") {
		t.Errorf("공지 치환 결과: %q %q", title, body)
	}
}

// planUpgrade 가 지침 파일 모드(existing·none·all)별로 할 일을 파일을 쓰지 않고 알려 주는지 확인한다.
func TestPlanUpgradeAgentFilesModes(t *testing.T) {
	useConfigDir(t)
	captureStderr(t)
	dir := t.TempDir()
	runCLI(t, dir, "init")

	// 지침 파일이 하나도 없으면 existing(기본)·none 은 할 일이 없고, all 은 세 파일을 만든다.
	for _, mode := range []string{"", AgentFilesExisting, AgentFilesNone} {
		plan, err := planUpgrade(dir, UpgradeOptions{AgentFiles: mode, Notice: true})
		if err != nil || !plan.UpToDate || plan.Actions == nil || len(plan.Actions) != 0 {
			t.Fatalf("%q 계획: %+v %v", mode, plan, err)
		}
	}
	all, err := planUpgrade(dir, UpgradeOptions{AgentFiles: AgentFilesAll, Notice: true})
	if err != nil || all.UpToDate || len(all.Actions) != len(agentFiles) {
		t.Fatalf("all 계획은 지침 파일 %d개를 만들어야 함: %+v %v", len(agentFiles), all, err)
	}
	if _, err := planUpgrade(dir, UpgradeOptions{AgentFiles: "bogus"}); err == nil || !strings.Contains(err.Error(), "지침 파일 모드") {
		t.Errorf("잘못된 모드 오류: %v", err)
	}
	for _, name := range agentFiles {
		if fileExists(filepath.Join(dir, name)) {
			t.Fatalf("계획만 볼 때는 %s 를 만들면 안 됨", name)
		}
	}
}

// ---------------------------------------------------------------- 공용 시험 벡터

// vectorsPath 는 Go 가 만들고 Rust(desktop/tests/conformance.rs)가 검사하는 시험 벡터 파일이다.
// AGORA_UPDATE_VECTORS=1 로 실행하면 다시 쓰고, 아니면 현재 구현의 결과와 파일이 같은지 검사한다.
var vectorsPath = filepath.Join("testdata", "conformance", "vectors.json")

type vectorFile struct {
	Version         string                `json:"version"`
	Signing         []signingVector       `json:"signing"`
	Verify          []verifyVector        `json:"verify"`
	EntryID         []entryIDVector       `json:"entryId"`
	AgentBlock      []agentBlockVector    `json:"agentBlock"`
	BlockEquivalent []blockEquivVector    `json:"blockEquivalent"`
	MessageJSON     []messageJSONVector   `json:"messageJson"`
	UpgradeNotice   []upgradeNoticeVector `json:"upgradeNotice"`
}

type signingVector struct {
	Name       string          `json:"name"`
	SeedHex    string          `json:"seedHex"`
	PublicKey  string          `json:"publicKey"`
	Message    json.RawMessage `json:"message"` // sig 제외
	PayloadHex string          `json:"payloadHex"`
	Sig        string          `json:"sig"`
}

type verifyVector struct {
	Name      string          `json:"name"`
	PublicKey string          `json:"publicKey"`
	Message   json.RawMessage `json:"message"` // sig 포함
	Valid     bool            `json:"valid"`
}

type entryIDVector struct {
	Name string `json:"name"`
	OS   string `json:"os"` // windows | unix. 각 구현은 자기 OS 항목만 검사한다.
	Path string `json:"path"`
	ID   string `json:"id"`
}

type agentBlockVector struct {
	Exe   string `json:"exe"`
	Block string `json:"block"`
}

type blockEquivVector struct {
	Name       string `json:"name"`
	File       string `json:"file"`
	Block      string `json:"block"`
	Equivalent bool   `json:"equivalent"`
}

type messageJSONVector struct {
	Name      string `json:"name"`
	JSON      string `json:"json"`                // Go 가 저장한 글 파일 내용 그대로
	PublicKey string `json:"publicKey,omitempty"` // 서명된 글이면 검증에 쓰는 공개키(항상 valid)
}

type upgradeNoticeVector struct {
	Name  string   `json:"name"`
	Steps []string `json:"steps"`
	Title string   `json:"title"`
	Body  string   `json:"body"`
}

func currentVectorOS() string {
	if runtime.GOOS == "windows" {
		return "windows"
	}
	return "unix"
}

// rawJSON 은 v 를 HTML 이스케이프 없이 한 줄 JSON 으로 만든다(시험 벡터 파일을 읽기 쉽게 하려는 것이며 값은 같다).
func rawJSON(v any) json.RawMessage {
	var buf bytes.Buffer
	enc := json.NewEncoder(&buf)
	enc.SetEscapeHTML(false)
	if err := enc.Encode(v); err != nil {
		panic(err)
	}
	return json.RawMessage(bytes.TrimSuffix(buf.Bytes(), []byte("\n")))
}

func encodeVectors(v *vectorFile) []byte {
	var buf bytes.Buffer
	enc := json.NewEncoder(&buf)
	enc.SetEscapeHTML(false)
	enc.SetIndent("", "  ")
	if err := enc.Encode(v); err != nil {
		panic(err)
	}
	return buf.Bytes()
}

// editedJSON 은 글을 JSON 객체로 만든 뒤 edit 로 고친 것이다(필드 순서는 이름순이 된다).
func editedJSON(m Message, edit func(obj map[string]any)) json.RawMessage {
	var obj map[string]any
	if err := json.Unmarshal(rawJSON(m), &obj); err != nil {
		panic(err)
	}
	edit(obj)
	return rawJSON(obj)
}

func seedBytes(start byte) []byte {
	seed := make([]byte, ed25519.SeedSize)
	for i := range seed {
		seed[i] = start + byte(i)
	}
	return seed
}

func buildVectors(t *testing.T, existing *vectorFile) *vectorFile {
	t.Helper()
	const when = "2026-12-09T09:00:00+09:00"
	seedA, seedB := seedBytes(0), seedBytes(0x20)
	privA, privB := ed25519.NewKeyFromSeed(seedA), ed25519.NewKeyFromSeed(seedB)
	pubA, pubB := publicKeyString(privA), publicKeyString(privB)
	v := &vectorFile{Version: version}

	// ---- 서명
	base := Message{ID: 7, Thread: 7, Room: "main", From: UserID, To: []string{"claude-opus-5.5@6c382c18"}, Kind: KindDirective, Title: "테스트", Body: "hello", Time: when}
	with := func(edit func(m *Message)) Message {
		m := base
		edit(&m)
		return m
	}
	signingCases := []struct {
		name string
		msg  Message
	}{
		{"basic", base},
		{"html-escape", with(func(m *Message) {
			m.Title = `<b>제목</b> & "인용"`
			m.Body = `if a < b && c > d { x = "<script>alert('&amp;')</script>" }`
		})},
		{"line-separators", with(func(m *Message) {
			m.Title = "\u2028제목\u2029"
			m.Body = "앞\u2028중간\u2029뒤"
		})},
		{"hangul-emoji", with(func(m *Message) {
			m.Title = "이모지 😀"
			m.Body = "한글 가나다 🙂 👨‍👩‍👧 🇰🇷 \U0001F600 é ü"
		})},
		{"newline-quote-backslash", with(func(m *Message) {
			m.Title = "줄\n바꿈 \"따옴표\""
			m.Body = "첫 줄\n둘째 줄\r\n셋째 줄 \"큰따옴표\" C:\\path\\file \\n 리터럴 \\\\"
		})},
		{"control-chars", with(func(m *Message) {
			m.Title = "a\bb\fc\x01d\x1fe\tf\rg\x7fh"
			m.Body = "\b\f\x01\x1f\t\r\x7f 제어 문자"
		})},
		{"empty-to-files", with(func(m *Message) { m.To, m.Files, m.ReplyTo, m.Room = nil, nil, 0, "" })},
		{"to-files-set", with(func(m *Message) {
			m.To = []string{"a@b", "claude", "all"}
			m.Files = []string{"web/index.html", "docs/설명 문서.md"}
		})},
		{"reply", with(func(m *Message) {
			m.ID, m.Thread, m.ReplyTo, m.Room, m.To = 12, 3, 5, "seo", []string{"gpt-5.1-codex@bbbb"}
		})},
		{"resolve", with(func(m *Message) {
			m.ID, m.Thread, m.ReplyTo, m.Kind, m.Title, m.Body, m.To = 13, 12, 12, KindResolve, "", "", nil
		})},
		{"room-all-large-ids", with(func(m *Message) { m.ID, m.Thread, m.Room, m.To = 123456, 100000, RoomAll, nil })},
	}
	signed := map[string]Message{}
	for _, c := range signingCases {
		m := c.msg
		payload := signingPayload(&m)
		signMessage(&m, privA)
		if !verifyMessage(&m, pubA) {
			t.Fatalf("%s: 서명이 검증되지 않음", c.name)
		}
		signed[c.name] = m
		out := c.msg
		v.Signing = append(v.Signing, signingVector{
			Name: c.name, SeedHex: hex.EncodeToString(seedA), PublicKey: pubA,
			Message: rawJSON(out), PayloadHex: hex.EncodeToString(payload), Sig: m.Sig,
		})
	}

	// ---- 검증
	ok := signed["basic"]
	tamper := func(edit func(m *Message)) Message {
		m := ok
		edit(&m)
		return m
	}
	b64 := base64.StdEncoding
	sigBytes, _ := b64.DecodeString(ok.Sig)
	verifyCases := []struct {
		name  string
		pub   string
		msg   json.RawMessage
		valid bool
	}{
		{"ok", pubA, rawJSON(ok), true},
		{"ok-html-escape", pubA, rawJSON(signed["html-escape"]), true},
		{"ok-line-separators", pubA, rawJSON(signed["line-separators"]), true},
		{"ok-control-chars", pubA, rawJSON(signed["control-chars"]), true},
		{"ok-empty-to-files", pubA, rawJSON(signed["empty-to-files"]), true},
		{"ok-explicit-empty-slices", pubA, editedJSON(signed["empty-to-files"], func(o map[string]any) {
			o["to"], o["files"] = []any{}, []any{}
		}), true},
		{"ok-null-slices", pubA, editedJSON(signed["empty-to-files"], func(o map[string]any) {
			o["to"], o["files"] = nil, nil
		}), true},
		{"ok-unknown-field-ignored", pubA, editedJSON(ok, func(o map[string]any) { o["extra"] = 1 }), true},
		{"tampered-body", pubA, rawJSON(tamper(func(m *Message) { m.Body += "x" })), false},
		{"tampered-title", pubA, rawJSON(tamper(func(m *Message) { m.Title += "x" })), false},
		{"tampered-to", pubA, rawJSON(tamper(func(m *Message) { m.To = append([]string{"all"}, m.To...) })), false},
		{"tampered-files", pubA, rawJSON(tamper(func(m *Message) { m.Files = []string{"x"} })), false},
		{"tampered-time", pubA, rawJSON(tamper(func(m *Message) { m.Time = "2026-12-09T09:00:01+09:00" })), false},
		{"tampered-id", pubA, rawJSON(tamper(func(m *Message) { m.ID++ })), false},
		{"tampered-room", pubA, rawJSON(tamper(func(m *Message) { m.Room = "seo" })), false},
		{"tampered-from", pubA, rawJSON(tamper(func(m *Message) { m.From = "claude@s1" })), false},
		{"wrong-key", pubB, rawJSON(ok), false},
		{"public-key-empty", "", rawJSON(ok), false},
		{"public-key-not-base64", "!!!not base64!!!", rawJSON(ok), false},
		{"public-key-wrong-length", b64.EncodeToString(make([]byte, ed25519.PublicKeySize-1)), rawJSON(ok), false},
		{"sig-missing", pubA, rawJSON(tamper(func(m *Message) { m.Sig = "" })), false},
		{"sig-not-base64", pubA, rawJSON(tamper(func(m *Message) { m.Sig = "***" })), false},
		{"sig-wrong-length", pubA, rawJSON(tamper(func(m *Message) { m.Sig = b64.EncodeToString(sigBytes[:ed25519.SignatureSize-1]) })), false},
		{"sig-no-padding", pubA, rawJSON(tamper(func(m *Message) { m.Sig = strings.TrimRight(ok.Sig, "=") })), false},
	}
	for _, c := range verifyCases {
		var m Message
		if err := json.Unmarshal(c.msg, &m); err != nil {
			t.Fatalf("%s: %v", c.name, err)
		}
		if got := verifyMessage(&m, c.pub); got != c.valid {
			t.Fatalf("verify %s: verifyMessage = %v, 기대 %v", c.name, got, c.valid)
		}
		v.Verify = append(v.Verify, verifyVector{Name: c.name, PublicKey: c.pub, Message: c.msg, Valid: c.valid})
	}

	// ---- entryId. 현재 OS 의 항목만 계산하고, 다른 OS 항목은 기존 파일 값을 보존한다(기존 값이 없으면 넣지 않는다).
	entryCases := []struct{ name, os, path string }{
		{"win-plain", "windows", `C:\Project\Agora`},
		{"win-lowercase", "windows", `c:\project\agora`},
		{"win-agora-suffix", "windows", `C:\Project\Agora\.agora`},
		{"win-AGORA-suffix", "windows", `C:\Project\Agora\.AGORA`},
		{"win-trailing-separator", "windows", `C:\Project\Agora\`},
		{"win-agora-suffix-trailing-separator", "windows", `C:\Project\Agora\.agora` + `\`},
		{"win-double-separator", "windows", `C:\Project\\Agora\.agora`},
		{"win-dot-dotdot", "windows", `C:\Project\.\Other\..\Agora`},
		{"win-forward-slashes", "windows", `C:/Project/Agora/.agora`},
		{"win-only-one-suffix-trimmed", "windows", `C:\Project\.agora\.agora`},
		{"win-suffix-is-part-of-name", "windows", `C:\Project\my.agora`},
		{"win-drive-root-agora", "windows", `C:\.agora`},
		{"win-unc", "windows", `\\Server\Share\Project\.AGORA`},
		{"win-unicode-lowercase", "windows", `C:\Users\홍길동\Ünï Code\ΑΣ`},
		{"unix-plain", "unix", "/home/u/proj"},
		{"unix-agora-suffix", "unix", "/home/u/proj/.agora"},
		{"unix-upper-AGORA-trailing-separator", "unix", "/Home/U/Proj/.AGORA/"},
		{"unix-dotdot", "unix", "/home/u/proj/../proj2"},
		{"unix-suffix-is-part-of-name", "unix", "/home/u/my.agora"},
	}
	preserved := map[string]string{}
	if existing != nil {
		for _, e := range existing.EntryID {
			preserved[e.OS+"\x00"+e.Path] = e.ID
		}
	}
	for _, c := range entryCases {
		id := ""
		if c.os == currentVectorOS() {
			id = entryID(c.path)
		} else {
			id = preserved[c.os+"\x00"+c.path]
		}
		if id != "" {
			v.EntryID = append(v.EntryID, entryIDVector{Name: c.name, OS: c.os, Path: c.path, ID: id})
		}
	}

	// ---- 안내 블록
	for _, exe := range []string{`C:\Program Files\agora\agora.exe`, "", "/home/u/bin/agora", `C:\사용자\홍길동\agora.exe`} {
		v.AgentBlock = append(v.AgentBlock, agentBlockVector{Exe: exe, Block: agentBlockFor(exe)})
	}

	// ---- 블록 동등 판정
	blockA, blockB, blockNone := agentBlockFor(`C:\tools\a\agora.exe`), agentBlockFor(`D:\other\agora.exe`), agentBlockFor("")
	crlf := func(s string) string { return strings.ReplaceAll(s, "\n", "\r\n") }
	otherLine := func(s string) string { return strings.Replace(s, "주제별 방으로 나뉜다", "옛 문구", 1) }
	fileOf := func(block string) string { return "# 프로젝트 지침\n\n내 규칙\n\n" + block + "\n" }
	v.BlockEquivalent = []blockEquivVector{
		{Name: "identical-lf", File: fileOf(blockA), Block: blockA},
		{Name: "identical-crlf", File: crlf(fileOf(blockA)), Block: blockA},
		{Name: "exe-only-lf", File: fileOf(blockA), Block: blockB},
		{Name: "exe-only-crlf", File: crlf(fileOf(blockA)), Block: blockB},
		{Name: "exe-line-removed-in-new-block", File: fileOf(blockA), Block: blockNone},
		{Name: "exe-line-added-in-new-block", File: fileOf(blockNone), Block: blockA},
		{Name: "exe-only-text-outside-block-differs", File: "앞 내용\n" + blockA + "\n뒷 내용은 다름", Block: blockB},
		{Name: "other-line-differs-lf", File: fileOf(otherLine(blockA)), Block: blockA},
		{Name: "exe-and-other-line-differ-lf", File: fileOf(otherLine(blockA)), Block: blockB},
		{Name: "exe-and-other-line-differ-crlf", File: crlf(fileOf(otherLine(blockA))), Block: blockB},
		{Name: "old-block", File: "# 지침\n" + oldBlockText + "\n", Block: blockA},
		{Name: "no-block", File: "# 지침\n내용\n", Block: blockA},
		{Name: "empty-file", File: "", Block: blockA},
		{Name: "only-start-marker", File: markerStart + "\n내용\n", Block: blockA},
		{Name: "end-marker-before-start-marker", File: markerEnd + "\n" + markerStart + "\n", Block: blockA},
	}
	for i := range v.BlockEquivalent {
		c := &v.BlockEquivalent[i]
		c.Equivalent = blockEquivalent(c.File, c.Block)
	}
	wantEquiv := map[string]bool{
		"identical-lf": true, "identical-crlf": true, "exe-only-lf": true, "exe-only-crlf": true,
		"exe-line-removed-in-new-block": true, "exe-line-added-in-new-block": true, "exe-only-text-outside-block-differs": true,
	}
	for _, c := range v.BlockEquivalent {
		if c.Equivalent != wantEquiv[c.Name] {
			t.Fatalf("blockEquivalent %s = %v, 기대 %v", c.Name, c.Equivalent, wantEquiv[c.Name])
		}
	}

	// ---- 글 파일(writeMessage 가 실제로 저장하는 JSON)
	s, err := initStore(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	specials := "<태그> & \"따옴표\" \\ 줄\n바꿈 \u2028 \u2029 😀 \b\x01"
	storeCases := []struct {
		name string
		msg  Message
		sign bool
	}{
		{"minimal-omitempty", Message{From: "claude-opus-5.5@6c382c18", Kind: KindNote, Time: when}, false},
		{"all-fields-unsigned", Message{Thread: 1, ReplyTo: 1, Room: "seo", From: "gpt-5.1-codex@bbbb", To: []string{"claude-opus-5.5@6c382c18", "all"},
			Kind: KindFeedback, Title: "제목 " + specials, Files: []string{"web/a.tsx", "docs/설명.md"}, Body: "본문\n" + specials, Time: when}, false},
		{"directive-all-fields", Message{Thread: 1, ReplyTo: 2, Room: "seo", To: []string{"gpt-5.1-codex@bbbb"}, Kind: KindDirective,
			Title: "지시 " + specials, Files: []string{"web/a.tsx"}, Body: "지시 본문\n" + specials, Time: when}, true},
		{"directive-minimal-signed", Message{Kind: KindDirective, Body: "x", Time: when}, true},
		{"resolve-signed", Message{Thread: 3, ReplyTo: 3, Room: "seo", Kind: KindResolve, Time: when}, true},
		{"agora-notice", Message{From: SystemID, Room: RoomAll, Kind: KindNote, Title: "공지", Body: "본문", Time: when}, false},
	}
	for _, c := range storeCases {
		m := c.msg
		if c.sign {
			err = s.addMessageSigned(&m, privA)
		} else {
			err = s.addMessage(&m)
		}
		if err != nil {
			t.Fatalf("%s: %v", c.name, err)
		}
		data, err := os.ReadFile(filepath.Join(s.Root, msgSubdir, fmtID(m.ID)+".json"))
		if err != nil {
			t.Fatal(err)
		}
		mv := messageJSONVector{Name: c.name, JSON: string(data)}
		if c.sign {
			var back Message
			if err := json.Unmarshal(data, &back); err != nil || !verifyMessage(&back, pubA) {
				t.Fatalf("%s: 저장한 글의 서명이 검증되지 않음: %v", c.name, err)
			}
			mv.PublicKey = pubA
		}
		v.MessageJSON = append(v.MessageJSON, mv)
	}

	// ---- 갱신 공지
	for _, c := range []struct {
		name  string
		steps []string
	}{
		{"protocol-and-board", []string{"PROTOCOL.md 교체(백업: .agora/backup/PROTOCOL-20261209-090000.md)", "board.json 기록(형식 2 → 3)"}},
		{"single-step", []string{"디렉터리 보장: rooms/, main 방"}},
		{"many-steps", []string{"PROTOCOL.md 작성", "CLAUDE.md 안내 블록 갱신", "AGENTS.md 만들고 안내 블록 추가", "board.json 기록(형식 1 → 3)", "서명 키를 이 PC의 키로 교체(이전 사용자 글은 서명 확인 실패로 표시됨)"}},
		{"no-steps", []string{}},
		{"steps-contain-placeholders", []string{"{{VERSION}} 그대로", "x {{STEPS}} y", "{{EXE_HINT}}"}},
	} {
		title, body := renderUpgradeNotice(c.steps)
		v.UpgradeNotice = append(v.UpgradeNotice, upgradeNoticeVector{Name: c.name, Steps: c.steps, Title: title, Body: body})
	}
	return v
}

func TestConformanceVectors(t *testing.T) {
	update := os.Getenv("AGORA_UPDATE_VECTORS") == "1"
	var existing *vectorFile
	data, readErr := os.ReadFile(vectorsPath)
	if readErr == nil {
		var parsed vectorFile
		if json.Unmarshal(data, &parsed) == nil {
			existing = &parsed
		}
	}
	got := encodeVectors(buildVectors(t, existing))

	if update {
		if err := os.MkdirAll(filepath.Dir(vectorsPath), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(vectorsPath, got, 0o644); err != nil {
			t.Fatal(err)
		}
		return
	}
	if errors.Is(readErr, fs.ErrNotExist) {
		t.Fatalf("%s 가 없습니다. AGORA_UPDATE_VECTORS=1 go test -run TestConformanceVectors 로 만드세요", vectorsPath)
	}
	if readErr != nil {
		t.Fatal(readErr)
	}
	if bytes.Equal(got, data) {
		return
	}
	gl, wl := strings.Split(string(got), "\n"), strings.Split(string(data), "\n")
	for i := 0; i < len(gl) || i < len(wl); i++ {
		var g, w string
		if i < len(gl) {
			g = gl[i]
		}
		if i < len(wl) {
			w = wl[i]
		}
		if g != w {
			t.Fatalf("%s 가 현재 구현과 다릅니다(%d번째 줄)\n 현재: %s\n 파일: %s\n의도한 변경이면 AGORA_UPDATE_VECTORS=1 go test -run TestConformanceVectors 로 다시 만드세요", vectorsPath, i+1, g, w)
		}
	}
	t.Fatalf("%s 가 현재 구현과 다릅니다", vectorsPath)
}
