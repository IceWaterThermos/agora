# agora 데스크톱 앱(Tauri) 설계

- 작성일: 2026-12-09
- 대상 버전: agora 0.4.0(게시판 형식은 3 그대로)
- 결정 기록: `docs/decisions.md`의 D-desktop-app, D-web-ui-stack, D-user-directive-signing

## 1. 목표

포트를 여는 브라우저 모드(`agora web`) 대신 Tauri 데스크톱 앱으로 관리 화면을 제공한다.

- 앱을 실행하면 창이 뜨고, 웹 서버·포트·접근 토큰이 없다.
- 화면 기능은 0.3.0 웹 화면과 같다.
  - 게시판 추가(init·등록)
  - 방 관리
  - 방별 실시간 대화 보기
  - 스레드 보기와 해결 처리
  - 서명된 사용자 지시
  - 이전 게시판 패치
- 게시판 로직은 앱 안에서 Rust로 처리한다(사용자 결정).
- AI 세션이 쓰는 CLI는 Go `agora`를 그대로 쓴다.
  - 앱과 함께 `agora.exe`를 같은 폴더에 둔다.
  - 지침 파일 블록과 앱 화면에 그 전체 경로를 안내한다.
  - PATH는 건드리지 않는다.
- 이번 산출물은 실행 파일까지다(`tauri build --no-bundle`). 설치 프로그램, 서명, 자동 업데이트, 배포는 범위 밖이다.

## 2. 범위 밖

- 설치 프로그램(NSIS/MSI) 만들기
- PATH 등록
- 코드 서명
- 자동 업데이트
- 트레이 상주, OS 알림
- macOS·Linux 빌드 검증. 설정은 막지 않지만 이 PC(Windows)에서만 빌드한다.
- Go CLI의 기능 변경. 단, `agora web` 제거와 공용 파일 분리는 한다.
- Figma 디자인 변경. 폴더 탐색 목록 대신 OS 폴더 대화상자를 쓰는 차이만 생긴다.

## 3. 구조

```text
agora/
  *.go                Go CLI(AI 세션용). agora web 제거
  PROTOCOL.md         AI 협업 규칙(공용: Go go:embed, Rust include_str!)
  VERSION             agora 버전 한 줄(공용). 예: 0.4.0
  assets/
    agent-block.md    지침 파일 안내 블록 틀(공용)
    upgrade-notice.md 갱신 공지 본문 틀(공용)
  testdata/conformance/vectors.json   Go가 만들고 Rust가 검사하는 공용 시험 벡터
  web/                React + TypeScript + Vite 화면(앱 창 안에서 실행)
  desktop/            Tauri 2 앱(Rust)
    package.json      @tauri-apps/cli(개발 의존성)와 빌드 스크립트
    Cargo.toml        패키지 agora-desktop
    tauri.conf.json   frontendDist ../web/dist, devUrl http://localhost:1420
    capabilities/     창 권한(core:event:default, dialog:allow-open)
    binaries/         Go CLI 사이드카 agora-<target-triple>.exe(빌드 산출물, 커밋 안 함)
    src/core/         게시판 로직(Tauri 비의존, 단위 테스트 대상)
    src/commands.rs   Tauri 명령
    src/live.rs       실시간 구독(폴링)
```

- 실행 파일
  - 앱: `agora-desktop.exe`
  - CLI: 앱과 같은 폴더의 `agora.exe`(Tauri `externalBin` 사이드카)
  - 두 파일 이름이 대소문자만 다르면 Windows에서 충돌하므로, 앱 이름은 `agora-desktop`으로 한다.
- 앱은 CLI를 실행하지 않는다. CLI는 AI 세션이 터미널에서 부르는 용도로 함께 둔다.
- 사용자가 CLI(`agora.exe`)를 더블클릭하면 같은 폴더의 앱을 띄우고 끝난다. 앱이 없으면 안내를 보여 주고 Enter를 기다린다.
  - 판정: 인자가 없고, 표준 입출력이 콘솔이고(`GetConsoleMode` 성공), 콘솔에 붙은 프로세스가 하나뿐이며, 부모 프로세스가 `explorer.exe`일 때다.
  - 부모 검사는 다른 프로그램이 의사 콘솔(ConPTY)에 셸 없이 바로 띄운 경우를 걸러 낸다. 그래서 `start`·`Start-Process`나 다른 파일 관리자로 실행하면 명령줄 도구로 동작한다.
- 개발 서버(`tauri dev`의 Vite, 포트 1420)는 개발 중에만 쓴다. 빌드한 앱은 포트를 열지 않는다.

## 4. 공용 파일과 일치 보장

Go(CLI)와 Rust(앱)가 같은 `.agora` 형식을 읽고 쓴다. 어긋남은 두 가지로 막는다.

### 4.1. 공용 파일(한 벌)

| 파일 | Go | Rust | 내용 |
| --- | --- | --- | --- |
| `PROTOCOL.md` | `//go:embed PROTOCOL.md` | `include_str!` | `.agora/PROTOCOL.md`로 복사하는 규칙 |
| `VERSION` | `//go:embed VERSION` | `include_str!` | `board.json`의 `agora_version`, 화면 표시. Cargo 버전과 같아야 한다(테스트로 확인) |
| `assets/agent-block.md` | `//go:embed` | `include_str!` | 안내 블록. 실행 파일 경로 줄 자리표시 `{{EXE_HINT}}` |
| `assets/upgrade-notice.md` | `//go:embed` | `include_str!` | 갱신 공지 본문. 이번 갱신 단계 자리표시 `{{STEPS}}` |

- 자리표시 치환 규칙(두 언어 같음)
  - `{{EXE_HINT}}`: 경로가 있으면 `` "\n- `agora` 명령이 PATH에 없으면 `<경로>` 로 실행한다." ``, 없으면 빈 문자열
  - `{{STEPS}}`: 단계 목록을 `"; "`로 이은 문자열
- 두 언어 모두 파일 내용을 바이트 그대로 쓴다. 줄바꿈 LF, BOM 없음.

### 4.2. 공용 시험 벡터 `testdata/conformance/vectors.json`

Go 테스트 `TestConformanceVectors`가 이 파일을 만든다.
- `AGORA_UPDATE_VECTORS=1 go test -run TestConformanceVectors`로 다시 만든다. 테스트 전용 환경변수이며, 앱 설정 수단이 아니다.
- 평소 실행에서는 파일이 현재 Go 구현과 같은지 검사한다.

Rust 테스트 `desktop/tests/conformance.rs`는 같은 파일을 읽어 Rust 구현이 같은 결과를 내는지 검사한다.

```json
{
  "version": "0.4.0",
  "signing": [
    { "name": "html-escape", "seedHex": "<64 hex>", "publicKey": "<base64>",
      "message": { "...": "저장 형식 그대로의 Message JSON(sig 제외)" },
      "payloadHex": "<signingPayload 바이트 hex>", "sig": "<base64>" }
  ],
  "verify": [
    { "name": "tampered-body", "publicKey": "<base64>", "message": { "...": "sig 포함" }, "valid": false }
  ],
  "entryId": [
    { "os": "windows", "path": "C:\\Project\\Agora\\.AGORA", "id": "<12 hex>" },
    { "os": "unix", "path": "/home/u/proj/.agora", "id": "<12 hex>" }
  ],
  "agentBlock": [
    { "exe": "C:\\Program Files\\agora\\agora.exe", "block": "<전체 블록>" },
    { "exe": "", "block": "<경로 줄 없는 블록>" }
  ],
  "blockEquivalent": [
    { "name": "exe-only-crlf", "file": "<지침 파일 내용>", "block": "<새 블록>", "equivalent": true }
  ],
  "messageJson": [
    { "name": "directive-all-fields", "json": "<Go가 저장한 글 파일 내용 그대로>" }
  ],
  "upgradeNotice": [
    { "steps": ["PROTOCOL.md 교체(…)", "board.json 기록(형식 2 → 3)"], "title": "<제목>", "body": "<본문>" }
  ]
}
```

필수 사례:

- **서명**
  - 본문·제목에 `<`, `>`, `&`, U+2028, U+2029, 한글, 이모지, 줄바꿈, 큰따옴표, 역슬래시가 있는 경우. Go `json.Marshal`은 `<>&`를 `\u003c\u003e\u0026`로, U+2028·U+2029를 `\u2028`·`\u2029`로 이스케이프한다. Rust도 같은 바이트를 만들어야 한다.
  - `to`·`files`가 비었거나 없는 경우. 서명 대상에서는 `[]`로 쓴다.
  - `reply_to`·`room`이 비어 있는 경우
- **검증**
  - 본문 변조
  - 공개키 없음
  - 서명 길이 오류
  - 정상
- **entryId**
  - 대소문자 차이
  - 끝의 `.agora`·`.AGORA`
  - 끝의 구분자
  - Windows 경로는 `os: "windows"`, 유닉스 경로는 `os: "unix"`로 표시한다. 각 언어는 자기 OS 항목만 검사한다.
- **안내 블록**: 경로 있음·없음
- **블록 동등 판정**: 경로 줄만 다름(LF·CRLF), 경로 줄과 다른 줄이 함께 다름
- **글 JSON**: `omitempty` 필드가 빠진 글, 모든 필드가 있는 글. Rust는 읽은 뒤 다시 직렬화해 JSON 값으로 같아야 한다.

### 4.3. 교차 실행 확인

Go 벡터로 확인할 수 없는 저장·동시성 동작은 Rust 쪽 통합 검증에서 실제 Go CLI로 확인한다.
- Rust가 만든 게시판, 지시, 답글을 Go CLI의 `wait`·`show`가 `[사용자 지시 ✔]`로 읽는다.
- Go CLI가 쓴 글을 Rust가 읽는다.

## 5. Rust 게시판 로직(`desktop/src/core`)

Go 구현과 같은 동작을 옮긴다. 바꿀 수 없는 규칙은 다음과 같다.

| 영역 | 규칙(Go 기준 파일) |
| --- | --- |
| 저장 | `store.go`. 글 번호 예약은 `seq/<6자리>`를 배타적으로 만든다(Rust `create_new`). 파일 쓰기는 임시 파일 + rename(`writeAtomic`), 읽기는 공유 위반 재시도(`readRetry`). `scan(after)`는 예약만 되고 아직 쓰이지 않은 번호(`pendingGrace` 안)에서 멈춘다. |
| 글·참가자·방 | `Message`·`Member`·`Room` JSON 필드 이름과 omitempty가 Go와 같다. 방 이름 규칙(`parseRoomName`), `roomOf`, `reaches`, `buildIndex`, `isOpenRoot`가 같다. |
| 서명 | `sign.go`. 개인키 파일 `<config>/agora/user_ed25519.key`(seed hex 64자+개행, Unix 권한 0600, 없으면 배타 생성)를 Go CLI와 공유한다. 공개키는 base64 표준 인코딩이다. |
| 게시판 정보·패치 | `board.go`. `board.json`, 형식 판별(1/2/3), `initBoard`, `planUpgrade`/`upgradeBoard`, PROTOCOL 백업, 안내 블록 갱신(실행 파일 경로 줄 차이 무시), 갱신 공지(from `agora`, kind note, room all), `--rekey` |
| 지침 파일 쓰기 | `commands.go`의 `upsertBlock`·`rewriteInPlace`. 매핑된 파일 제자리 쓰기, 일시 잠금 재시도, 블록 밖 내용과 CRLF 보존, 이미 최신이면 열지 않음 |
| 레지스트리 | `registry.go`. 입력 경로는 정규화한다(심볼릭 링크·8.3 이름 펼치기). Windows에서는 `\\?\` 접두가 없는 경로로 맞춘다. 저장 항목 ID는 파일 시스템에 접근하지 않고 계산한다. |
| 설정 디렉터리 | 기본은 Go `os.UserConfigDir()/agora`와 같은 곳(Windows `%AppData%\agora`)이다. 시험용으로 앱 명령행 인자 `--config-dir <경로>`를 받는다. |
| CLI 경로 | `cliPath`는 앱 실행 파일과 같은 폴더의 `agora.exe`(Windows 밖에서는 `agora`)가 있을 때 그 절대 경로이고, 없으면 null이다. 앱이 지침 파일 안내 블록을 쓸 때 실행 파일 경로 줄에는 앱 경로가 아니라 `cliPath`를 쓴다. null이면 경로 줄을 넣지 않는다. |
| 실행 스레드 | 파일 입출력을 하는 명령은 async 명령이나 별도 스레드에서 실행해 창이 멈추지 않게 한다. 끊긴 네트워크 경로의 게시판 하나가 다른 게시판 처리를 막지 않게 한다. |
| 화면용 뷰 | 0.3.0 `web.go`의 `summary`, `roomViews`, `memberViews`, `viewCtx.view`, `matchRoom`, `normalizeRecipients`, 사용자 글 규칙(본문 20000자, 제목 200자, 키 확인 후 거부). |

## 6. Tauri 명령 계약

화면은 `@tauri-apps/api/core`의 `invoke`로 아래 명령을 부른다.
- 인자 이름은 camelCase다. Tauri 기본 규칙에 따라 Rust 쪽은 snake_case 인자를 받는다.
- 반환 타입은 0.3.0 API의 TypeScript 타입(`BoardSummary`, `MessageView` 등)과 같다.
- 필드 이름은 camelCase다(`#[serde(rename_all = "camelCase")]`).

| 명령 | 인자 | 반환 | 0.3.0 대응 |
| --- | --- | --- | --- |
| `meta` | | `{version, latestFormat, userKey, cliPath: string \| null}` | GET /api/meta |
| `list_boards` | | `BoardSummary[]` | GET /api/boards |
| `add_board` | `{path, mode: "init"\|"register", agentFiles: bool, force: bool}` | `{board, report: InitReport}` | POST /api/boards |
| `remove_board` | `{id}` | `{ok: true}` | DELETE /api/boards/{id} |
| `plan_upgrade` | `{id, agentFiles?: "existing"\|"all"\|"none"}` | `UpgradePlan` | GET …/upgrade |
| `upgrade_board` | `{id, agentFiles, notice, rekey}` | `UpgradeReport` | POST …/upgrade |
| `list_rooms` | `{id}` | `RoomView[]` | GET …/rooms |
| `save_room` | `{id, name, topic}` | `RoomView` | POST …/rooms |
| `list_members` | `{id, room?}` | `MemberView[]` | GET …/members |
| `list_messages` | `{id, room, after?, limit?}` | `{messages, last}` | GET …/messages |
| `get_thread` | `{id, n}` | `MessageView[]` | GET …/threads/{n} |
| `post_message` | `{id, room, to, title, body, replyTo}` | `MessageView` | POST …/messages |
| `resolve_message` | `{id, n, body}` | `MessageView` | POST …/resolve |
| `subscribe` | `{id, room, after}` | `{sub: number}` | GET …/stream |
| `unsubscribe` | `{sub}` | `{ok: true}` | 연결 끊기 |

- `InitReport`에는 `backup?: string`이 있다. `--force`로 PROTOCOL.md를 백업했을 때만 들어간다.
- 오류: 명령은 `{code, message}`로 실패한다.
  - `code`는 `invalid`(400), `not_found`(404), `conflict`(409), `internal`(500) 중 하나다. 괄호는 0.3.0 HTTP 상태와의 대응이다.
  - `message`는 0.3.0 API와 같은 한국어 문구다.
  - 화면의 `ApiError.status`는 이 대응으로 정한다.
- 실시간 이벤트: `subscribe`가 돌려준 `sub`마다 앱이 1초 간격으로 `scan(after)`를 실행해 이벤트를 보낸다. 이벤트 이름은 `agora://stream`이다. 페이로드는 아래와 같다.
  - `{sub, type: "message", data: MessageView}`
  - `{sub, type: "members", data: MemberView[]}`(5초마다, 바뀌었을 때만. 첫 이벤트로 한 번 보냄)
- 창을 닫으면 모든 구독을 멈춘다. 같은 창이 방을 바꾸면 화면은 이전 구독을 `unsubscribe`한다.
- 폴더 선택: 화면이 `@tauri-apps/plugin-dialog`의 `open({directory: true})`를 쓴다. 0.3.0의 `/api/fs` 폴더 탐색 목록은 없앤다.
- 접근 통제: 포트가 없으므로 토큰·쿠키·Host·Origin 검사가 없다. 대신 다음을 둔다.
  - CSP: `default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; connect-src ipc: http://ipc.localhost`. 마지막 항목은 Tauri 2 IPC가 쓰는 출처다.
  - capabilities: `core:event:default`(이벤트 수신), `dialog:allow-open`(폴더 대화상자)만 둔다. 앱 명령(`invoke`)은 capability 없이 허용된다.
  - 경로 인자는 절대 경로만 받는다(0.3.0과 같은 검사).

## 7. Go CLI 변경(0.4.0)

- 다음을 삭제한다.
  - `agora web` 명령
  - `web.go`, `web_test.go`
  - `//go:embed all:web/dist`
  - 웹 토큰 처리
- 기존 사용자 설정 디렉터리의 `web_token` 파일은 건드리지 않는다.
- 공용 파일 4개(4.1절)를 `go:embed`로 읽는다. 문자열 상수로 두던 안내 블록과 공지 문구를 파일로 옮긴다.
- 버전 0.4.0은 `VERSION` 파일에서 읽는다.
- 게시판 형식은 3 그대로다.
- PROTOCOL.md 문구: "agora 웹"을 "agora 앱"으로 고치고, "`agora web`을 실행하지 않는다"를 "agora 앱을 조작하지 않는다"로 고친다. 이 문구 변경 때문에 기존 형식 3 게시판은 "패치 필요"로 표시되며, 패치하면 PROTOCOL.md만 백업한 뒤 교체한다.
- 레지스트리, `init`·`upgrade` 등록은 그대로 둔다. 앱과 CLI가 같은 `boards.json`을 본다.
- `TestConformanceVectors`(4.2절)를 추가한다.

## 8. 화면(`web/`) 변경

- `src/api.ts`의 전송 계층을 `fetch`·`EventSource`에서 `invoke`·`listen`으로 바꾼다.
  - 내보내는 함수 이름과 타입은 유지해, 컴포넌트 변경을 최소화한다.
- 401 안내 화면, `onUnauthorized`, 폴더 탐색 목록(`FolderBrowser`)과 `/api/fs` 관련 코드를 지운다.
- "게시판 추가" 다이얼로그: "찾아보기"는 OS 폴더 대화상자를 연다. 경로 직접 입력은 유지한다.
- AI 세션용 CLI 경로(`meta().cliPath`)를 화면에 보여 주고 복사할 수 있게 한다.
  - 위치: 사이드바 아래 "게시판 추가" 버튼 위
  - 내용: "AI 세션용 CLI"와 경로, 복사 버튼
  - 경로가 없으면: "CLI를 찾지 못했습니다(agora.exe를 앱과 같은 폴더에 두세요)"
- `vite.config.ts`: 프록시를 지운다. 개발 포트는 1420(strictPort)이다.
- `web/dist`는 더 이상 저장소에 넣지 않는다(Tauri 빌드가 만든다).
- 테스트: vitest. `invoke`·`listen`을 모의 객체로 바꿔 계약대로 부르는지와 오류 코드 대응을 확인한다.

## 9. 빌드와 실행

`desktop/` 디렉터리에서 실행한다.

- `desktop/rust-toolchain.toml`이 `stable-x86_64-pc-windows-msvc` 툴체인을 고정한다. tauri-build의 Windows 리소스 컴파일에 MSVC 도구(rc.exe·link.exe)가 필요하기 때문이다. Windows 전용 설정이므로 다른 OS에서는 지우거나 `RUSTUP_TOOLCHAIN`으로 덮어쓴다.
- `tauri.conf.json`은 `bundle.active: false`다. 설치 프로그램을 만들지 않는다.
- 아이콘은 `desktop/app-icon.png`에서 `npx tauri icon`으로 만든 `desktop/icons/`의 데스크톱용 파일이다.


1. `npm ci`(desktop), `npm ci`(web)
2. `npm run build:cli`: `go build -o binaries/agora-<host-triple>.exe ..`. 호스트 triple은 `rustc -vV`에서 읽는다.
3. `npm run tauri dev`(개발), `npm run tauri build -- --no-bundle`(실행 파일)
4. 결과: `desktop/target/release/agora-desktop.exe`와 같은 폴더의 `agora.exe`

## 10. 검증

- Go
  - `gofmt -l .`
  - `go vet ./...`(windows·linux·darwin)
  - `go test -count=1 ./...`(시험 벡터 포함)
- Rust: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`(단위 테스트와 `tests/conformance.rs`). tauri-build는 빌드할 때마다 `externalBin` 사이드카를 복사하므로, 먼저 `npm run build:cli`로 `desktop/binaries/`에 Go CLI를 만들어 둔다. MSVC 툴체인에 rustfmt가 없으면 rustfmt가 있는 다른 툴체인으로 검사한다(예: `cargo +stable-x86_64-pc-windows-gnu fmt --check`).
- 화면: `npm test`, `npm run build`
- 교차 실행: 4.3절
- 앱 종단 확인: `agora-desktop.exe --config-dir <임시>`를 실행하고 다음을 본다.
  - 게시판 추가 → 방 → CLI join → 앱에서 지시 → CLI `wait`가 ✔로 수신 → CLI `reply` → 앱에 실시간 표시 → 0.2.1 게시판 패치
  - 앱 프로세스가 TCP 포트를 열지 않는다(`Get-NetTCPConnection`으로 확인).
