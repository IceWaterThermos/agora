import { beforeEach, describe, expect, it, vi } from 'vitest'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn() }))

import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { ApiError, ROOM_EVERY, STREAM_EVENT, api, errorMessage, subscribeRoom, toApiError } from './api'
import type { MemberView, MessageView } from './api'

const invokeMock = vi.mocked(invoke)
const listenMock = vi.mocked(listen)

type Listener = (event: { payload: unknown }) => void

/** listen 모의: 등록된 리스너와 해제 함수를 기록한다. */
function setupListen() {
  const state: { handler: Listener | null; unlisten: ReturnType<typeof vi.fn> } = {
    handler: null,
    unlisten: vi.fn(),
  }
  listenMock.mockImplementation(async (_name, handler) => {
    state.handler = handler as unknown as Listener
    return state.unlisten as unknown as () => void
  })
  return state
}

const msg = (id: number): MessageView => ({
  id,
  thread: id,
  replyTo: 0,
  room: 'main',
  from: 'a',
  to: [],
  kind: 'note',
  title: '',
  body: `m${id}`,
  files: [],
  time: '2026-12-09T00:00:00Z',
  verified: false,
  resolved: false,
  replies: 0,
})

const flush = () => new Promise<void>((resolve) => setTimeout(resolve, 0))

beforeEach(() => {
  invokeMock.mockReset()
  listenMock.mockReset()
})

describe('명령 호출', () => {
  it('meta·list_boards 는 인자 없이 부른다', async () => {
    invokeMock.mockResolvedValue({ version: '0.4.0', latestFormat: 3, userKey: 'k', cliPath: null })
    const meta = await api.meta()
    expect(invokeMock).toHaveBeenCalledWith('meta', undefined)
    expect(meta.cliPath).toBeNull()

    invokeMock.mockResolvedValue([])
    await api.listBoards()
    expect(invokeMock).toHaveBeenLastCalledWith('list_boards', undefined)
  })

  it('add_board 는 path·mode·agentFiles·force 를 보낸다', async () => {
    invokeMock.mockResolvedValue({ board: {}, report: {} })
    await api.addBoard({ path: 'C:\\p', mode: 'init', agentFiles: true, force: false })
    expect(invokeMock).toHaveBeenCalledWith('add_board', {
      path: 'C:\\p',
      mode: 'init',
      agentFiles: true,
      force: false,
    })
  })

  it('remove_board·list_rooms·get_thread 는 id(와 n)를 보낸다', async () => {
    invokeMock.mockResolvedValue({ ok: true })
    await api.removeBoard('b1')
    expect(invokeMock).toHaveBeenLastCalledWith('remove_board', { id: 'b1' })
    await api.listRooms('b1')
    expect(invokeMock).toHaveBeenLastCalledWith('list_rooms', { id: 'b1' })
    await api.thread('b1', 7)
    expect(invokeMock).toHaveBeenLastCalledWith('get_thread', { id: 'b1', n: 7 })
  })

  it('plan_upgrade 는 agentFiles 를 보낸다', async () => {
    invokeMock.mockResolvedValue({})
    await api.upgradePlan('b1', 'all')
    expect(invokeMock).toHaveBeenCalledWith('plan_upgrade', { id: 'b1', agentFiles: 'all' })
    await api.upgradePlan('b1')
    expect(invokeMock).toHaveBeenLastCalledWith('plan_upgrade', { id: 'b1', agentFiles: undefined })
  })

  it('upgrade_board 는 rekey 를 생략하면 false 로 보낸다', async () => {
    invokeMock.mockResolvedValue({})
    await api.upgrade('b1', { agentFiles: 'existing', notice: true })
    expect(invokeMock).toHaveBeenCalledWith('upgrade_board', {
      id: 'b1',
      agentFiles: 'existing',
      notice: true,
      rekey: false,
    })
    await api.upgrade('b1', { agentFiles: 'none', notice: false, rekey: true })
    expect(invokeMock).toHaveBeenLastCalledWith('upgrade_board', {
      id: 'b1',
      agentFiles: 'none',
      notice: false,
      rekey: true,
    })
  })

  it('save_room 은 name·topic 을 펼쳐 보낸다', async () => {
    invokeMock.mockResolvedValue({})
    await api.saveRoom('b1', { name: 'dev', topic: '개발' })
    expect(invokeMock).toHaveBeenCalledWith('save_room', { id: 'b1', name: 'dev', topic: '개발' })
  })

  it('list_members 는 전체 보기(*)이면 room 을 뺀다', async () => {
    invokeMock.mockResolvedValue([])
    await api.listMembers('b1', 'dev')
    expect(invokeMock).toHaveBeenLastCalledWith('list_members', { id: 'b1', room: 'dev' })
    await api.listMembers('b1', ROOM_EVERY)
    expect(invokeMock).toHaveBeenLastCalledWith('list_members', { id: 'b1', room: undefined })
  })

  it('list_messages 는 room·after·limit 을 보낸다', async () => {
    invokeMock.mockResolvedValue({ messages: [], last: 0 })
    await api.listMessages('b1', { room: ROOM_EVERY, after: 5, limit: 200 })
    expect(invokeMock).toHaveBeenCalledWith('list_messages', { id: 'b1', room: '*', after: 5, limit: 200 })
  })

  it('post_message 는 replyTo 를 생략하면 0 으로 보낸다', async () => {
    invokeMock.mockResolvedValue(msg(1))
    await api.postMessage('b1', { room: 'dev', to: ['a'], title: 't', body: 'b' })
    expect(invokeMock).toHaveBeenCalledWith('post_message', {
      id: 'b1',
      room: 'dev',
      to: ['a'],
      title: 't',
      body: 'b',
      replyTo: 0,
    })
    await api.postMessage('b1', { room: 'dev', to: [], title: '', body: 'r', replyTo: 9 })
    expect(invokeMock).toHaveBeenLastCalledWith('post_message', {
      id: 'b1',
      room: 'dev',
      to: [],
      title: '',
      body: 'r',
      replyTo: 9,
    })
  })

  it('resolve_message 는 id·n·body 를 보낸다', async () => {
    invokeMock.mockResolvedValue(msg(2))
    await api.resolve('b1', 3, '끝')
    expect(invokeMock).toHaveBeenCalledWith('resolve_message', { id: 'b1', n: 3, body: '끝' })
  })
})

describe('오류 변환', () => {
  it.each([
    ['invalid', 400],
    ['not_found', 404],
    ['conflict', 409],
    ['internal', 500],
  ])('%s 는 상태 %i 로 바뀐다', async (code, status) => {
    invokeMock.mockRejectedValue({ code, message: '문구' })
    const err = await api.listBoards().catch((e: unknown) => e)
    expect(err).toBeInstanceOf(ApiError)
    expect((err as ApiError).status).toBe(status)
    expect((err as ApiError).message).toBe('문구')
    expect(errorMessage(err)).toBe('문구')
  })

  it('알 수 없는 코드는 500 이다', () => {
    expect(toApiError({ code: 'weird', message: 'x' }).status).toBe(500)
  })

  it('문자열·Error·빈 값도 ApiError 로 바꾼다', () => {
    const fromString = toApiError('boom')
    expect(fromString.status).toBe(500)
    expect(fromString.message).toContain('boom')
    expect(toApiError(new Error('bad')).status).toBe(500)
    expect(toApiError(undefined).message).toBe('요청을 처리하지 못했습니다.')
    expect(toApiError(null).status).toBe(500)
    expect(toApiError({}).status).toBe(500)
  })
})

describe('subscribeRoom', () => {
  it('subscribe 로 받은 sub 의 이벤트만 처리한다', async () => {
    const ls = setupListen()
    invokeMock.mockResolvedValue({ sub: 7 })
    const onMessage = vi.fn()
    const onMembers = vi.fn()
    const onStatus = vi.fn()
    subscribeRoom('b1', 'dev', 12, { onMessage, onMembers, onStatus })
    await flush()

    expect(listenMock).toHaveBeenCalledWith(STREAM_EVENT, expect.any(Function))
    expect(invokeMock).toHaveBeenCalledWith('subscribe', { id: 'b1', room: 'dev', after: 12 })
    expect(onStatus).toHaveBeenCalledWith(true)

    const members: MemberView[] = []
    ls.handler?.({ payload: { sub: 7, type: 'message', data: msg(13) } })
    ls.handler?.({ payload: { sub: 8, type: 'message', data: msg(99) } })
    ls.handler?.({ payload: { sub: 7, type: 'members', data: members } })
    ls.handler?.({ payload: { sub: 9, type: 'members', data: [] } })

    expect(onMessage).toHaveBeenCalledTimes(1)
    expect(onMessage).toHaveBeenCalledWith(msg(13))
    expect(onMembers).toHaveBeenCalledTimes(1)
    expect(onMembers).toHaveBeenCalledWith(members)
  })

  it('subscribe 응답보다 먼저 온 이벤트는 sub 를 안 뒤에 자기 것만 처리한다', async () => {
    const ls = setupListen()
    let resolveSub: (v: { sub: number }) => void = () => undefined
    invokeMock.mockImplementation(
      () =>
        new Promise((resolve) => {
          resolveSub = resolve as (v: { sub: number }) => void
        }),
    )
    const onMessage = vi.fn()
    subscribeRoom('b1', 'dev', 0, { onMessage })
    await flush()

    ls.handler?.({ payload: { sub: 4, type: 'message', data: msg(1) } })
    ls.handler?.({ payload: { sub: 5, type: 'message', data: msg(2) } })
    expect(onMessage).not.toHaveBeenCalled()

    resolveSub({ sub: 4 })
    await flush()
    expect(onMessage).toHaveBeenCalledTimes(1)
    expect(onMessage).toHaveBeenCalledWith(msg(1))
  })

  it('해제하면 unsubscribe 와 unlisten 을 모두 부르고 이후 이벤트를 무시한다', async () => {
    const ls = setupListen()
    invokeMock.mockResolvedValue({ sub: 3 })
    const onMessage = vi.fn()
    const stop = subscribeRoom('b1', 'dev', 0, { onMessage })
    await flush()

    stop()
    expect(invokeMock).toHaveBeenCalledWith('unsubscribe', { sub: 3 })
    expect(ls.unlisten).toHaveBeenCalledTimes(1)

    ls.handler?.({ payload: { sub: 3, type: 'message', data: msg(1) } })
    expect(onMessage).not.toHaveBeenCalled()

    stop()
    expect(ls.unlisten).toHaveBeenCalledTimes(1)
    expect(invokeMock.mock.calls.filter(([cmd]) => cmd === 'unsubscribe')).toHaveLength(1)
  })

  it('subscribe 응답 전에 해제하면 응답이 오는 즉시 unsubscribe 와 unlisten 을 부른다', async () => {
    const ls = setupListen()
    let resolveSub: (v: { sub: number }) => void = () => undefined
    invokeMock.mockImplementation(
      () =>
        new Promise((resolve) => {
          resolveSub = resolve as (v: { sub: number }) => void
        }),
    )
    const onMessage = vi.fn()
    const onStatus = vi.fn()
    const stop = subscribeRoom('b1', 'dev', 0, { onMessage, onStatus })
    await flush()

    stop()
    expect(invokeMock.mock.calls.filter(([cmd]) => cmd === 'unsubscribe')).toHaveLength(0)

    resolveSub({ sub: 11 })
    await flush()
    expect(invokeMock).toHaveBeenCalledWith('unsubscribe', { sub: 11 })
    expect(ls.unlisten).toHaveBeenCalledTimes(1)
    expect(onMessage).not.toHaveBeenCalled()
    expect(onStatus).not.toHaveBeenCalled()
  })

  it('listen 응답 전에 해제하면 subscribe 를 부르지 않고 unlisten 만 부른다', async () => {
    const unlisten = vi.fn()
    let resolveListen: (fn: () => void) => void = () => undefined
    listenMock.mockImplementation(
      () =>
        new Promise((resolve) => {
          resolveListen = resolve as (fn: () => void) => void
        }),
    )
    const stop = subscribeRoom('b1', 'dev', 0, { onMessage: vi.fn() })
    stop()
    resolveListen(unlisten)
    await flush()

    expect(unlisten).toHaveBeenCalledTimes(1)
    expect(invokeMock).not.toHaveBeenCalled()
  })

  it('subscribe 가 실패하면 unlisten 하고 연결 안 됨을 알린다', async () => {
    const ls = setupListen()
    invokeMock.mockRejectedValue({ code: 'not_found', message: '없음' })
    const onStatus = vi.fn()
    subscribeRoom('b1', 'dev', 0, { onMessage: vi.fn(), onStatus })
    await flush()

    expect(ls.unlisten).toHaveBeenCalledTimes(1)
    expect(onStatus).toHaveBeenCalledWith(false)
  })
})
