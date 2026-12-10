import { useLayoutEffect, useMemo, useRef } from 'react'
import type { ReactNode } from 'react'
import type { MemberView, MessageView } from '../../api'
import { MessageItem } from './MessageItem'
import { groupAcks } from './messageState'

export type TimelineProps = {
  messages: MessageView[]
  members: MemberView[]
  showRoom: boolean
  onOpenThread: (thread: number) => void
  onReply: (message: MessageView) => void
  /** 글 대신 보여 줄 상태(불러오는 중, 오류) */
  status?: ReactNode
}

/** 대화 타임라인. 새 글이 맨 아래에 붙으면 맨 아래로 스크롤한다. */
export function Timeline({ messages, members, showRoom, onOpenThread, onReply, status }: TimelineProps) {
  const ref = useRef<HTMLDivElement>(null)
  const byId = useMemo(() => new Map(messages.map((m) => [m.id, m])), [messages])
  const find = useMemo(() => (id: number) => byId.get(id), [byId])
  const lastId = messages.length > 0 ? messages[messages.length - 1].id : 0
  // 확인 응답은 원글 아래에 붙여 보여 준다. 새 확인 응답이 와도 lastId가 바뀌어 맨 아래로 스크롤한다.
  const grouped = useMemo(() => groupAcks(messages), [messages])

  useLayoutEffect(() => {
    const el = ref.current
    if (el) el.scrollTop = el.scrollHeight
  }, [lastId, status])

  return (
    <div ref={ref} className="chat-timeline" role="log" aria-label="대화">
      {status ??
        (messages.length === 0 ? (
          <p className="chat-empty">아직 글이 없습니다. 아래에서 이 방의 AI 세션들에게 지시를 보낼 수 있습니다.</p>
        ) : (
          grouped.items.map((m) => (
            <MessageItem
              key={m.id}
              message={m}
              acks={grouped.acks.get(m.id)}
              find={find}
              members={members}
              showRoom={showRoom}
              onOpenThread={onOpenThread}
              onReply={onReply}
            />
          ))
        ))}
    </div>
  )
}
