// agora web API 호출·SSE 래퍼와 타입. 계약은 docs/20261209/agora-web-design.md 5.1절을 따른다.
// 필드 이름과 경로는 백엔드(Go)와 맞춰야 하므로 임의로 바꾸지 않는다.

// ───────────────────────── 타입(5.1절) ─────────────────────────

export type Meta = { version: string; latestFormat: number; userKey: string }

export type FsEntry = { name: string; path: string; hasAgora: boolean }
export type FsRoot = { name: string; path: string }
export type FsListing = { path: string; parent: string; entries: FsEntry[]; roots: FsRoot[] }

export type BoardSummary = {
  id: string
  name: string
  path: string
  /** .agora 가 지금도 있는지 */
  exists: boolean
  format: number
  latestFormat: number
  needsUpgrade: boolean
  upgradeReasons: string[]
  /** board.json user_key 가 이 PC 키와 다름 */
  keyMismatch: boolean
  /**
   * 웹에서 사용자 지시·답글을 보낼 수 있음. 서버가 409 없이 받아들이는 조건과 같다:
   * 게시판이 있고, board.json 에 사용자 공개키가 있고, 그 키가 이 PC 의 키와 같다.
   * 입력창 경고는 needsUpgrade 가 아니라 이 값으로 판단한다.
   */
  canDirect: boolean
  rooms: number
  members: number
  activeMembers: number
  openPosts: number
  lastActivity: string | null
}

export type FileResult = { name: string; state: string; error?: string }

export type InitReport = { created: boolean; protocol: string; agentFiles: FileResult[] }

export type AddBoardRequest = { path: string; mode: 'init' | 'register'; agentFiles: boolean; force: boolean }
export type AddBoardResponse = { board: BoardSummary; report: InitReport }

export type UpgradePlan = { fromFormat: number; toFormat: number; actions: string[]; upToDate: boolean }
export type AgentFilesMode = 'existing' | 'all' | 'none'
/** rekey: board.json user_key 를 이 PC 의 키로 바꾼다(keyMismatch 일 때만 의미, 기본 false) */
export type UpgradeRequest = { agentFiles: AgentFilesMode; notice: boolean; rekey?: boolean }
export type UpgradeReport = {
  fromFormat: number
  toFormat: number
  steps: string[]
  agentFiles: FileResult[]
  backup?: string
  noticeId?: number
}

export type RoomView = {
  name: string
  topic: string
  created: string
  members: number
  open: number
  total: number
  last: string | null
}

export type MemberState = 'waiting' | 'active' | ''
export type MemberView = {
  id: string
  model: string
  family: string
  focus: string
  rooms: string[]
  state: MemberState
  lastSeen: string
  /** waiting 이거나 lastSeen 10분 이내 */
  online: boolean
}

export type MessageKind =
  | 'work'
  | 'question'
  | 'note'
  | 'feedback'
  | 'answer'
  | 'reply'
  | 'lesson'
  | 'resolve'
  | 'directive'

export type MessageView = {
  id: number
  thread: number
  replyTo: number
  room: string
  from: string
  to: string[]
  kind: MessageKind
  title: string
  body: string
  files: string[]
  time: string
  /** from === "user" 이고 서명 검증됨 */
  verified: boolean
  /** 이 글(스레드 시작 글)이 해결 처리됨 */
  resolved: boolean
  /** 스레드의 답글 수(시작 글에만 의미) */
  replies: number
}

export type MessagesPage = { messages: MessageView[]; last: number }

export type PostMessageRequest = { room: string; to: string[]; title: string; body: string; replyTo?: number }

/** 사용자 글의 보낸 사람 ID(예약어) */
export const USER_ID = 'user'
/** 게시판 시스템 글의 보낸 사람 ID */
export const SYSTEM_ID = 'agora'
/** 모든 방에 가는 글의 방 이름 */
export const ROOM_ALL = 'all'
/** 메시지 조회·구독에서 "전체 보기"를 뜻하는 방 값 */
export const ROOM_EVERY = '*'
/** 방 이름 형식(서버와 같은 규칙). `all` 은 따로 막는다. */
export const ROOM_NAME_PATTERN = /^[a-z0-9][a-z0-9._-]{0,39}$/

// ───────────────────────── 오류·401 ─────────────────────────

/** API 오류. message 는 서버가 보낸 `{error}` 한국어 메시지(없으면 일반 안내)다. */
export class ApiError extends Error {
  readonly status: number
  constructor(status: number, message: string) {
    super(message)
    this.name = 'ApiError'
    this.status = status
  }
}

type UnauthorizedListener = () => void
const unauthorizedListeners = new Set<UnauthorizedListener>()

/** 401 을 받으면 호출할 함수를 등록한다. 해제 함수를 돌려준다. */
export function onUnauthorized(listener: UnauthorizedListener): () => void {
  unauthorizedListeners.add(listener)
  return () => {
    unauthorizedListeners.delete(listener)
  }
}

function notifyUnauthorized() {
  for (const l of unauthorizedListeners) l()
}

/** 오류 객체에서 화면에 보여 줄 문장을 꺼낸다. */
export function errorMessage(err: unknown): string {
  if (err instanceof ApiError) return err.message
  if (err instanceof Error && err.message) return `요청을 처리하지 못했습니다: ${err.message}`
  return '요청을 처리하지 못했습니다.'
}

async function request<T>(method: 'GET' | 'POST' | 'DELETE', path: string, body?: unknown): Promise<T> {
  const init: RequestInit = { method, credentials: 'same-origin', headers: { Accept: 'application/json' } }
  if (method !== 'GET') {
    // 백엔드는 쓰기 요청에 Content-Type: application/json 을 요구한다(CSRF 방지).
    init.headers = { Accept: 'application/json', 'Content-Type': 'application/json' }
    init.body = JSON.stringify(body ?? {})
  }
  let res: Response
  try {
    res = await fetch(path, init)
  } catch {
    throw new ApiError(0, 'agora web 서버에 연결할 수 없습니다. 서버가 실행 중인지 확인하세요.')
  }
  const text = await res.text()
  let data: unknown = undefined
  if (text) {
    try {
      data = JSON.parse(text)
    } catch {
      data = undefined
    }
  }
  if (!res.ok) {
    if (res.status === 401) notifyUnauthorized()
    const msg =
      data && typeof data === 'object' && 'error' in data && typeof (data as { error: unknown }).error === 'string'
        ? (data as { error: string }).error
        : `요청이 실패했습니다(HTTP ${res.status}).`
    throw new ApiError(res.status, msg)
  }
  return data as T
}

const enc = encodeURIComponent

function query(params: Record<string, string | number | undefined>): string {
  const parts: string[] = []
  for (const [k, v] of Object.entries(params)) {
    if (v === undefined) continue
    parts.push(`${enc(k)}=${enc(String(v))}`)
  }
  return parts.length ? `?${parts.join('&')}` : ''
}

// ───────────────────────── 호출 함수 ─────────────────────────

export const api = {
  meta: () => request<Meta>('GET', '/api/meta'),

  /** 폴더 탐색. path 가 비면 루트 목록 */
  fs: (path = '') => request<FsListing>('GET', `/api/fs${query({ path })}`),

  listBoards: () => request<BoardSummary[]>('GET', '/api/boards'),
  addBoard: (req: AddBoardRequest) => request<AddBoardResponse>('POST', '/api/boards', req),
  /** 목록에서만 제거한다(.agora 는 그대로) */
  removeBoard: (id: string) => request<{ ok: boolean }>('DELETE', `/api/boards/${enc(id)}`),

  /** 패치 미리보기. agentFiles 는 지침 파일 처리 방식(서버 기본값 existing) */
  upgradePlan: (id: string, agentFiles?: AgentFilesMode) =>
    request<UpgradePlan>('GET', `/api/boards/${enc(id)}/upgrade${query({ agentFiles })}`),
  upgrade: (id: string, req: UpgradeRequest) => request<UpgradeReport>('POST', `/api/boards/${enc(id)}/upgrade`, req),

  listRooms: (id: string) => request<RoomView[]>('GET', `/api/boards/${enc(id)}/rooms`),
  /** 방을 만든다. 이미 있으면 주제만 바꾼다 */
  saveRoom: (id: string, room: { name: string; topic: string }) =>
    request<RoomView>('POST', `/api/boards/${enc(id)}/rooms`, room),

  /** room 을 생략하면 전체 참가자 */
  listMembers: (id: string, room?: string) =>
    request<MemberView[]>('GET', `/api/boards/${enc(id)}/members${query({ room: room === ROOM_EVERY ? undefined : room })}`),

  /** room: 방 이름 또는 `*`(전체). limit 기본 200 */
  listMessages: (id: string, opts: { room: string; after?: number; limit?: number }) =>
    request<MessagesPage>(
      'GET',
      `/api/boards/${enc(id)}/messages${query({ room: opts.room, after: opts.after, limit: opts.limit })}`,
    ),

  /** 스레드 전체(시작 글과 답글) */
  thread: (id: string, n: number) => request<MessageView[]>('GET', `/api/boards/${enc(id)}/threads/${n}`),

  /** 사용자 지시를 보낸다(서버가 서명한 directive) */
  postMessage: (id: string, req: PostMessageRequest) =>
    request<MessageView>('POST', `/api/boards/${enc(id)}/messages`, req),

  /** 스레드를 해결 처리한다(서버가 서명한 resolve) */
  resolve: (id: string, n: number, body: string) =>
    request<MessageView>('POST', `/api/boards/${enc(id)}/messages/${n}/resolve`, { body }),
}

// ───────────────────────── 실시간(SSE) ─────────────────────────

export type StreamHandlers = {
  onMessage: (m: MessageView) => void
  onMembers?: (members: MemberView[]) => void
  /** 연결 상태가 바뀌면 호출한다(true: 연결됨) */
  onStatus?: (connected: boolean) => void
}

/**
 * 방의 새 글을 구독한다. 연결이 끊기면 마지막으로 받은 글 번호부터 다시 연결한다.
 * EventSource 의 자동 재연결은 처음 URL(처음 after)로 다시 붙어 글을 중복으로 받으므로 쓰지 않고 직접 다시 연결한다.
 * 돌려주는 함수를 부르면 구독을 끝낸다.
 */
export function subscribeRoom(boardId: string, room: string, after: number, handlers: StreamHandlers): () => void {
  let last = after
  let es: EventSource | null = null
  let timer: ReturnType<typeof setTimeout> | undefined
  let closed = false
  let retry = 0

  const connect = () => {
    if (closed) return
    es = new EventSource(`/api/boards/${enc(boardId)}/stream${query({ room, after: last })}`)
    es.onopen = () => {
      retry = 0
      handlers.onStatus?.(true)
    }
    es.addEventListener('message', (ev) => {
      try {
        const m = JSON.parse((ev as MessageEvent<string>).data) as MessageView
        if (m.id > last) last = m.id
        handlers.onMessage(m)
      } catch {
        // 형식이 잘못된 이벤트는 무시한다
      }
    })
    es.addEventListener('members', (ev) => {
      try {
        handlers.onMembers?.(JSON.parse((ev as MessageEvent<string>).data) as MemberView[])
      } catch {
        // 무시
      }
    })
    es.onerror = () => {
      es?.close()
      es = null
      if (closed) return
      handlers.onStatus?.(false)
      // EventSource 는 401 을 알려 주지 않으므로, 가벼운 요청으로 토큰이 아직 유효한지 확인한다(401 이면 전체 화면 안내).
      api.meta().catch(() => undefined)
      const delay = Math.min(1000 * 2 ** retry, 15000)
      retry++
      timer = setTimeout(connect, delay)
    }
  }

  connect()
  return () => {
    closed = true
    if (timer) clearTimeout(timer)
    es?.close()
    es = null
  }
}
