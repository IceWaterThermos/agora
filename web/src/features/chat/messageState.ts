// 타임라인 글 목록을 갱신하는 순수 함수와 표시용 도우미.
import type { MessageView } from '../../api'

/** 번호 오름차순으로 정렬한 새 배열 */
export function sortById(list: MessageView[]): MessageView[] {
  return [...list].sort((a, b) => a.id - b.id)
}

function insertSorted(list: MessageView[], m: MessageView): MessageView[] {
  const last = list[list.length - 1]
  if (!last || m.id > last.id) return [...list, m]
  const at = list.findIndex((x) => x.id > m.id)
  return [...list.slice(0, at), m, ...list.slice(at)]
}

/**
 * 새 글을 목록에 반영한다. 같은 번호가 이미 있으면 목록을 그대로 돌려준다(중복 제거).
 * 해결 글이면 replyTo 가 가리키는 글을 해결됨으로 표시한다(앱 백엔드 buildIndex 와 같은 기준).
 * 교훈 폐기 resolve 는 thread 가 시작 글이어도 replyTo 가 교훈이므로 시작 글은 열린 채로 둔다.
 * 답글이면 시작 글의 답글 수를 1 올린다(앱 백엔드의 replies는 해결 글과 확인 응답을 세지 않는다).
 */
export function addMessage(list: MessageView[], m: MessageView): MessageView[] {
  if (list.some((x) => x.id === m.id)) return list
  let next = insertSorted(list, m)
  if (m.kind === 'resolve') {
    if (m.replyTo > 0 && m.replyTo !== m.id) {
      next = next.map((x) => (x.id === m.replyTo && !x.resolved ? { ...x, resolved: true } : x))
    }
  } else if (m.kind !== 'ack' && m.id !== m.thread) {
    next = next.map((x) => (x.id === m.thread ? { ...x, replies: x.replies + 1 } : x))
  }
  return next
}

/**
 * 스레드 시작 글의 해결 여부. 앱 백엔드가 준 resolved 이거나, 시작 글을 직접 가리키는(replyTo) resolve 글이 있으면 해결이다.
 * thread 만 같은 resolve(교훈 폐기)는 해결로 보지 않는다.
 */
export function isThreadResolved(root: Pick<MessageView, 'id' | 'resolved'> | undefined, items: MessageView[]): boolean {
  if (!root) return false
  return root.resolved || items.some((m) => m.kind === 'resolve' && m.replyTo === root.id)
}

/**
 * 확인 응답(ack)을 원글 아래에 붙여 보여 주도록 나눈다. 원글이 목록에 있는 확인 응답은 acks로 옮기고,
 * 원글이 목록에 없는 확인 응답(다른 방의 글, 불러오지 않은 옛 글)은 items에 남겨 따로 한 줄로 보여 준다.
 */
export function groupAcks(list: MessageView[]): { items: MessageView[]; acks: Map<number, MessageView[]> } {
  const ids = new Set(list.map((m) => m.id))
  const acks = new Map<number, MessageView[]>()
  const items: MessageView[] = []
  for (const m of list) {
    if (m.kind === 'ack' && m.replyTo > 0 && ids.has(m.replyTo)) {
      const group = acks.get(m.replyTo)
      if (group) group.push(m)
      else acks.set(m.replyTo, [m])
    } else {
      items.push(m)
    }
  }
  return { items, acks }
}

/** 본문에서 비어 있지 않은 첫 줄 */
export function firstLine(text: string): string {
  for (const line of text.split(/\r?\n/)) {
    const t = line.trim()
    if (t) return t
  }
  return ''
}

/** 글의 한 줄 요약: 제목, 없으면 본문 첫 줄 */
export function summaryOf(m: Pick<MessageView, 'title' | 'body'>): string {
  return m.title.trim() || firstLine(m.body)
}
