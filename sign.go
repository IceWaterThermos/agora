package main

import (
	"crypto/ed25519"
	"crypto/rand"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
	"time"
)

// 사용자 글(앱에서 보낸 지시·해결 처리)은 Ed25519 로 서명한다. 서명 키는 이 PC 의 설정 디렉터리에 있고,
// 게시판에는 공개키만 board.json 으로 남는다. AI 세션이 사용자 지시를 흉내 낸 글을 써도 서명이 맞지 않아 표시가 달라진다.
// (같은 PC 에서 개인키 파일을 고의로 읽는 프로세스까지는 막지 못한다.)

const userKeyFileName = "user_ed25519.key"

// signingPayload 는 서명 대상 바이트다. 필드 순서가 고정된 구조체를 JSON 으로 직렬화한다.
// To·Files 는 nil 이든 빈 슬라이스든 [] 로 직렬화해, 저장 뒤 다시 읽어도(omitempty 로 nil 이 됨) 같은 바이트가 나오게 한다.
func signingPayload(m *Message) []byte {
	to, files := m.To, m.Files
	if to == nil {
		to = []string{}
	}
	if files == nil {
		files = []string{}
	}
	data, _ := json.Marshal(struct {
		ID      int      `json:"id"`
		Thread  int      `json:"thread"`
		ReplyTo int      `json:"reply_to"`
		Room    string   `json:"room"`
		From    string   `json:"from"`
		To      []string `json:"to"`
		Kind    string   `json:"kind"`
		Title   string   `json:"title"`
		Files   []string `json:"files"`
		Body    string   `json:"body"`
		Time    string   `json:"time"`
	}{m.ID, m.Thread, m.ReplyTo, m.Room, m.From, to, m.Kind, m.Title, files, m.Body, m.Time})
	return data
}

// signMessage 는 priv 로 글에 서명해 m.Sig 를 정한다.
func signMessage(m *Message, priv ed25519.PrivateKey) {
	m.Sig = base64.StdEncoding.EncodeToString(ed25519.Sign(priv, signingPayload(m)))
}

// verifyMessage 는 글의 서명이 게시판의 사용자 공개키(base64)로 확인되는지 알려 준다.
// 공개키가 비었거나 잘못됐거나 서명이 없으면 거짓이다.
func verifyMessage(m *Message, userKey string) bool {
	if userKey == "" || m.Sig == "" {
		return false
	}
	pub, err := base64.StdEncoding.DecodeString(userKey)
	if err != nil || len(pub) != ed25519.PublicKeySize {
		return false
	}
	sig, err := base64.StdEncoding.DecodeString(m.Sig)
	if err != nil || len(sig) != ed25519.SignatureSize {
		return false
	}
	return ed25519.Verify(ed25519.PublicKey(pub), signingPayload(m), sig)
}

// loadUserKey 는 이 PC 의 사용자 서명 개인키를 읽는다. 파일은 seed 32바이트의 hex(64자)+개행이다.
// create 이면 없을 때 새로 만든다(동시에 만들어 이미 있으면 그 키를 읽는다).
// create 가 아니고 없으면 fs.ErrNotExist 를 감싼 오류를 돌려준다.
func loadUserKey(create bool) (ed25519.PrivateKey, error) {
	dir, err := agoraConfigDir()
	if err != nil {
		return nil, err
	}
	path := filepath.Join(dir, userKeyFileName)
	key, err := readUserKey(path)
	if err == nil || !errors.Is(err, fs.ErrNotExist) {
		return key, err
	}
	if !create {
		return nil, fmt.Errorf("사용자 서명 키가 아직 없습니다(%s): %w", path, err)
	}
	if _, err := ensureConfigDir(); err != nil {
		return nil, err
	}
	seed := make([]byte, ed25519.SeedSize)
	if _, err := rand.Read(seed); err != nil {
		return nil, err
	}
	f, err := os.OpenFile(path, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
	if err != nil {
		if errors.Is(err, fs.ErrExist) {
			return readUserKey(path)
		}
		return nil, err
	}
	_, werr := f.WriteString(hex.EncodeToString(seed) + "\n")
	if cerr := f.Close(); werr == nil {
		werr = cerr
	}
	if werr != nil {
		os.Remove(path)
		return nil, werr
	}
	return ed25519.NewKeyFromSeed(seed), nil
}

// readUserKey 는 키 파일을 읽는다. 다른 프로세스가 막 만드는 중이라 내용이 덜 쓰였을 수 있어 잠시 재시도한다.
func readUserKey(path string) (ed25519.PrivateKey, error) {
	var lastErr error
	for i := 0; i < 5; i++ {
		data, err := os.ReadFile(path)
		if err != nil {
			return nil, err
		}
		seed, derr := hex.DecodeString(strings.TrimSpace(string(data)))
		if derr == nil && len(seed) == ed25519.SeedSize {
			return ed25519.NewKeyFromSeed(seed), nil
		}
		lastErr = fmt.Errorf("서명 키 파일이 손상되었습니다: %s", path)
		time.Sleep(20 * time.Millisecond)
	}
	return nil, lastErr
}

// publicKeyString 은 공개키를 board.json 에 쓰는 base64 문자열로 바꾼다.
func publicKeyString(priv ed25519.PrivateKey) string {
	return base64.StdEncoding.EncodeToString(priv.Public().(ed25519.PublicKey))
}

// userPublicKey 는 이 PC 사용자 서명 키의 공개키 문자열을 돌려준다.
func userPublicKey(create bool) (string, error) {
	priv, err := loadUserKey(create)
	if err != nil {
		return "", err
	}
	return publicKeyString(priv), nil
}
