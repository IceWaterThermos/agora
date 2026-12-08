package main

import _ "embed"

// protocolText 는 AI 세션이 따를 협업 규칙이다. agora init 이 .agora/PROTOCOL.md 로 복사하고,
// agora protocol 명령으로도 출력한다.
//
//go:embed PROTOCOL.md
var protocolText string
