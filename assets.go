package main

import (
	_ "embed"
	"strings"
)

// 아래 파일은 agora 앱(Rust)과 함께 쓰는 공용 파일이다. 두 구현이 같은 바이트를 읽고 같은 규칙으로 치환한다.
// 치환 결과는 testdata/conformance/vectors.json 의 시험 벡터로 고정한다.

//go:embed VERSION
var versionFile string

// version 은 VERSION 파일의 내용에서 앞뒤 공백(끝 개행 포함)을 뗀 값이다.
var version = strings.TrimSpace(versionFile)

//go:embed assets/agent-block.md
var agentBlockFile string

//go:embed assets/upgrade-notice.md
var upgradeNoticeFile string

const (
	exeHintPlaceholder = "{{EXE_HINT}}"
	versionPlaceholder = "{{VERSION}}"
	stepsPlaceholder   = "{{STEPS}}"
)

// agentBlockTemplate 은 안내 블록 틀이다. 파일 내용에서 끝의 "\n" 하나만 뗀 것이며,
// 마커(<!-- agora:start -->, <!-- agora:end -->)를 포함한다.
var agentBlockTemplate = strings.TrimSuffix(agentBlockFile, "\n")

// noticeTitle, noticeBodyTemplate 은 갱신 공지 파일을 나눈 것이다. 첫 줄이 제목, 둘째 줄은 빈 줄,
// 셋째 줄부터가 본문 틀이며 본문은 파일 끝의 "\n" 하나를 뗀다.
var noticeTitle, noticeBodyTemplate = splitNoticeFile(upgradeNoticeFile)

func splitNoticeFile(s string) (title, body string) {
	title, rest, ok := strings.Cut(s, "\n")
	if !ok || !strings.HasPrefix(rest, "\n") {
		panic("assets/upgrade-notice.md 형식 오류: 첫 줄 제목, 둘째 줄 빈 줄, 셋째 줄부터 본문이어야 합니다")
	}
	return title, strings.TrimSuffix(rest[1:], "\n")
}

// renderAgentBlock 은 안내 블록 틀의 {{EXE_HINT}} 를 채운다. exe 가 있으면 "\n" + exeHintPrefix + exe + "` 로 실행한다.",
// 없으면 빈 문자열이다.
func renderAgentBlock(exe string) string {
	hint := ""
	if exe != "" {
		hint = "\n" + exeHintPrefix + exe + "` 로 실행한다."
	}
	return strings.ReplaceAll(agentBlockTemplate, exeHintPlaceholder, hint)
}

// renderUpgradeNotice 는 갱신 공지의 제목과 본문을 만든다. {{VERSION}} 을 먼저 version 으로 바꾸고,
// 그다음 {{STEPS}} 를 steps 를 "; " 로 이은 문자열로 바꾼다(단계 문구 안의 자리표시는 다시 치환하지 않는다).
func renderUpgradeNotice(steps []string) (title, body string) {
	title = strings.ReplaceAll(noticeTitle, versionPlaceholder, version)
	body = strings.ReplaceAll(noticeBodyTemplate, versionPlaceholder, version)
	body = strings.ReplaceAll(body, stepsPlaceholder, strings.Join(steps, "; "))
	return title, body
}
