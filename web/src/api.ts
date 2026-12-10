import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import type { UnlistenFn } from '@tauri-apps/api/event'

// 데스크톱 앱(Tauri) 명령 호출·실시간 구독 래퍼와 타입. 계약은 docs/20261209/agora-desktop-design.md 6절을 따른다.
// 명령 이름·인자 이름·필드 이름은 앱(Rust)과 맞춰야 하므로 임의로 바꾸지 않는다.

// ───────────────────────── 타입 ─────────────────────────

export type Meta = {
  version: string
  latestFormat: number
  userKey: string
  /** AI 세션이 터미널에서 부르는 CLI(agora.exe)의 전체 경로. 찾지 못하면 null */
  cliPath: string | null
}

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
   * 앱에서 사용자 지시·답글을 보낼 수 있음. 앱 백엔드가 conflict 없이 받아들이는 조건과 같다:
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

export type InitReport = {
  created: boolean
  protocol: string
  agentFiles: FileResult[]
  /** --force 로 PROTOCOL.md 를 교체하며 만든 백업 파일 경로 */
  backup?: string
}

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
  | 'ack'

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
/** 방 이름 형식(앱 백엔드와 같은 규칙). `all` 은 따로 막는다. */
export const ROOM_NAME_PATTERN = /^[a-z0-9][a-z0-9._-]{0,39}$/

// ───────────────────────── 오류 ─────────────────────────

/** 명령 오류. message 는 앱이 보낸 한국어 메시지다. status 는 명령 오류 코드를 HTTP 상태로 옮긴 값이다. */
export class ApiError extends Error {
  readonly status: number
  constructor(status: number, message: string) {
    super(message)
    this.name = 'ApiError'
    this.status = status
  }
}

/** 명령 오류 코드와 ApiError.status 의 대응(설계 6절). */
const ERROR_STATUS: Record<string, number> = {
  invalid: 400,
  not_found: 404,
  conflict: 409,
  internal: 500,
}

/** 오류 객체에서 화면에 보여 줄 문장을 꺼낸다. */
export function errorMessage(err: unknown): string {
  if (err instanceof ApiError) return err.message
  if (err instanceof Error && err.message) return `요청을 처리하지 못했습니다: ${err.message}`
  return '요청을 처리하지 못했습니다.'
}

/** invoke 가 거부한 값(`{code, message}`, 문자열, Error 등)을 ApiError 로 바꾼다. */
export function toApiError(err: unknown): ApiError {
  if (err instanceof ApiError) return err
  if (err && typeof err === 'object') {
    const { code, message } = err as { code?: unknown; message?: unknown }
    if (typeof message === 'string' && message !== '') {
      const status = typeof code === 'string' ? (ERROR_STATUS[code] ?? 500) : 500
      return new ApiError(status, message)
    }
  }
  if (typeof err === 'string' && err !== '') return new ApiError(500, `요청을 처리하지 못했습니다: ${err}`)
  return new ApiError(500, '요청을 처리하지 못했습니다.')
}

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(command, args)
  } catch (err) {
    throw toApiError(err)
  }
}

// ───────────────────────── 호출 함수 ─────────────────────────

export const api = {
  meta: () => call<Meta>('meta'),

  listBoards: () => call<BoardSummary[]>('list_boards'),
  addBoard: (req: AddBoardRequest) =>
    call<AddBoardResponse>('add_board', {
      path: req.path,
      mode: req.mode,
      agentFiles: req.agentFiles,
      force: req.force,
    }),
  /** 목록에서만 제거한다(.agora 는 그대로) */
  removeBoard: (id: string) => call<{ ok: boolean }>('remove_board', { id }),

  /** 패치 미리보기. agentFiles 는 지침 파일 처리 방식(앱 기본값 existing) */
  upgradePlan: (id: string, agentFiles?: AgentFilesMode) => call<UpgradePlan>('plan_upgrade', { id, agentFiles }),
  upgrade: (id: string, req: UpgradeRequest) =>
    call<UpgradeReport>('upgrade_board', {
      id,
      agentFiles: req.agentFiles,
      notice: req.notice,
      rekey: req.rekey ?? false,
    }),

  listRooms: (id: string) => call<RoomView[]>('list_rooms', { id }),
  /** 방을 만든다. 이미 있으면 주제만 바꾼다 */
  saveRoom: (id: string, room: { name: string; topic: string }) =>
    call<RoomView>('save_room', { id, name: room.name, topic: room.topic }),

  /** room 을 생략하면 전체 참가자 */
  listMembers: (id: string, room?: string) =>
    call<MemberView[]>('list_members', { id, room: room === ROOM_EVERY ? undefined : room }),

  /** room: 방 이름 또는 `*`(전체). limit 기본 200 */
  listMessages: (id: string, opts: { room: string; after?: number; limit?: number }) =>
    call<MessagesPage>('list_messages', { id, room: opts.room, after: opts.after, limit: opts.limit }),

  /** 스레드 전체(시작 글과 답글) */
  thread: (id: string, n: number) => call<MessageView[]>('get_thread', { id, n }),

  /** 사용자 지시를 보낸다(앱이 서명한 directive). replyTo 0 은 답글이 아님을 뜻한다 */
  postMessage: (id: string, req: PostMessageRequest) =>
    call<MessageView>('post_message', {
      id,
      room: req.room,
      to: req.to,
      title: req.title,
      body: req.body,
      replyTo: req.replyTo ?? 0,
    }),

  /** 스레드를 해결 처리한다(앱이 서명한 resolve) */
  resolve: (id: string, n: number, body: string) => call<MessageView>('resolve_message', { id, n, body }),
}

// ───────────────────────── 실시간 구독 ─────────────────────────

export type StreamHandlers = {
  onMessage: (m: MessageView) => void
  onMembers?: (members: MemberView[]) => void
  /** 구독 상태가 바뀌면 호출한다(true: 구독됨, false: 구독하지 못함) */
  onStatus?: (connected: boolean) => void
}

/** 앱이 `subscribe` 마다 보내는 이벤트 이름 */
export const STREAM_EVENT = 'agora://stream'

type StreamEvent =
  | { sub: number; type: 'message'; data: MessageView }
  | { sub: number; type: 'members'; data: MemberView[] }

/** subscribe 응답 전에 받아 둘 이벤트의 최대 수(다른 구독의 이벤트도 섞여 들어온다) */
const PENDING_LIMIT = 256

/**
 * 방의 새 글을 구독한다. 앱이 1초 간격으로 확인해 `agora://stream` 이벤트를 보내며, 이 구독의 `sub` 와
 * 같은 이벤트만 처리한다. subscribe 응답이 오기 전에 이벤트가 먼저 오면 모아 두었다가 `sub` 를 안 뒤에 처리한다.
 * 돌려주는 함수를 부르면 구독을 끝낸다(응답 전에 불러도 응답이 오는 즉시 unsubscribe·unlisten 을 모두 부른다).
 */
export function subscribeRoom(boardId: string, room: string, after: number, handlers: StreamHandlers): () => void {
  let closed = false
  let sub: number | null = null
  let unlisten: UnlistenFn | null = null
  let pending: StreamEvent[] = []

  const dispatch = (ev: StreamEvent) => {
    if (ev.type === 'message') handlers.onMessage(ev.data)
    else if (ev.type === 'members') handlers.onMembers?.(ev.data)
  }

  const release = (id: number | null) => {
    const un = unlisten
    unlisten = null
    un?.()
    if (id !== null) void invoke('unsubscribe', { sub: id }).catch(() => undefined)
  }

  void (async () => {
    let stop: UnlistenFn
    try {
      // 이벤트가 subscribe 응답보다 먼저 올 수 있으므로 듣기부터 시작한다.
      stop = await listen<StreamEvent>(STREAM_EVENT, (event) => {
        if (closed) return
        const ev = event.payload
        if (sub === null) {
          if (pending.length < PENDING_LIMIT) pending.push(ev)
        } else if (ev.sub === sub) {
          dispatch(ev)
        }
      })
    } catch {
      if (!closed) handlers.onStatus?.(false)
      return
    }
    if (closed) {
      stop()
      return
    }
    unlisten = stop

    let id: number
    try {
      id = (await invoke<{ sub: number }>('subscribe', { id: boardId, room, after })).sub
    } catch {
      if (!closed) {
        release(null)
        handlers.onStatus?.(false)
      }
      return
    }
    if (closed) {
      release(id)
      return
    }
    sub = id
    const early = pending
    pending = []
    for (const ev of early) if (ev.sub === id) dispatch(ev)
    handlers.onStatus?.(true)
  })()

  return () => {
    if (closed) return
    closed = true
    pending = []
    // sub 를 아직 모르면(subscribe 응답 전) 위 비동기 흐름이 응답을 받는 즉시 해제한다.
    if (sub !== null) release(sub)
    else {
      const un = unlisten
      unlisten = null
      un?.()
    }
  }
}
