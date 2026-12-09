import { describe, expect, it } from 'vitest'
import type { MessageView } from '../../api'
import { addMessage, isThreadResolved } from './messageState'

function msg(over: Partial<MessageView> & { id: number }): MessageView {
  return {
    thread: over.id,
    replyTo: 0,
    room: 'main',
    from: 'claude@a',
    to: [],
    kind: 'work',
    title: '',
    body: '',
    files: [],
    time: '2026-12-09T00:00:00Z',
    verified: false,
    resolved: false,
    replies: 0,
    ...over,
  }
}

describe('addMessage 해결 처리', () => {
  it('시작 글을 가리키는 resolve 는 시작 글을 해결됨으로 바꾼다', () => {
    const list = [msg({ id: 1, kind: 'question' })]
    const next = addMessage(list, msg({ id: 2, thread: 1, replyTo: 1, kind: 'resolve', from: 'user' }))
    expect(next.find((m) => m.id === 1)?.resolved).toBe(true)
    // 해결 글은 답글 수를 올리지 않는다.
    expect(next.find((m) => m.id === 1)?.replies).toBe(0)
  })

  it('교훈 폐기 resolve(thread=시작 글, replyTo=교훈)는 시작 글을 열린 채로 둔다', () => {
    const list = [msg({ id: 1, kind: 'work' }), msg({ id: 2, thread: 1, replyTo: 1, kind: 'lesson', replies: 0 })]
    const next = addMessage(list, msg({ id: 3, thread: 1, replyTo: 2, kind: 'resolve' }))
    expect(next.find((m) => m.id === 1)?.resolved).toBe(false)
    expect(next.find((m) => m.id === 2)?.resolved).toBe(true)
  })

  it('같은 번호를 다시 받으면 목록을 그대로 돌려준다', () => {
    const list = [msg({ id: 1 })]
    const again = addMessage(list, msg({ id: 1 }))
    expect(again).toBe(list)
  })

  it('실시간으로 들어온 순서와 상관없이 번호 순서를 유지한다', () => {
    const list = [msg({ id: 1 }), msg({ id: 3 })]
    const next = addMessage(list, msg({ id: 2, thread: 1, replyTo: 1, kind: 'feedback' }))
    expect(next.map((m) => m.id)).toEqual([1, 2, 3])
    expect(next[0].replies).toBe(1)
  })

  it('replyTo 가 0 인 resolve 는 아무 글도 해결로 바꾸지 않는다', () => {
    const list = [msg({ id: 1 })]
    const next = addMessage(list, msg({ id: 2, thread: 1, replyTo: 0, kind: 'resolve' }))
    expect(next.find((m) => m.id === 1)?.resolved).toBe(false)
  })
})

describe('isThreadResolved', () => {
  const root = msg({ id: 1 })

  it('시작 글이 없으면 해결이 아니다', () => {
    expect(isThreadResolved(undefined, [])).toBe(false)
  })

  it('서버가 준 resolved 를 따른다', () => {
    expect(isThreadResolved({ ...root, resolved: true }, [root])).toBe(true)
  })

  it('시작 글을 가리키는 resolve 가 있으면 해결이다', () => {
    const items = [root, msg({ id: 2, thread: 1, replyTo: 1, kind: 'resolve' })]
    expect(isThreadResolved(root, items)).toBe(true)
  })

  it('교훈 폐기 resolve 만 있으면 해결이 아니다', () => {
    const items = [root, msg({ id: 2, thread: 1, replyTo: 1, kind: 'lesson' }), msg({ id: 3, thread: 1, replyTo: 2, kind: 'resolve' })]
    expect(isThreadResolved(root, items)).toBe(false)
  })
})
