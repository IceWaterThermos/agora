import { useEffect, useMemo, useState } from 'react'
import type { MemberView, MessageView } from '../../api'
import { isOpenableKind } from '../../lib/agents'
import { firstLine } from '../chat/messageState'
import { MemberCard } from './MemberCard'
import './members.css'

export type MembersPanelProps = {
  members: MemberView[]
  /** 열린 글을 찾을 글 목록(워크스페이스가 가진 글) */
  messages: MessageView[]
  onOpenThread: (thread: number) => void
}

/** 오른쪽 참가자 패널: 참가자 카드 목록과 열린 글 목록. Figma Members Panel(7:503). */
export function MembersPanel({ members, messages, onOpenThread }: MembersPanelProps) {
  // 상대 시간을 갱신하려고 30초마다 현재 시각을 다시 잡는다.
  const [now, setNow] = useState(() => new Date())
  useEffect(() => {
    const timer = setInterval(() => setNow(new Date()), 30_000)
    return () => clearInterval(timer)
  }, [])

  const openPosts = useMemo(
    () => messages.filter((m) => m.id === m.thread && isOpenableKind(m.kind) && !m.resolved).sort((a, b) => b.id - a.id),
    [messages],
  )

  return (
    <aside className="members-panel" aria-label="참가자와 열린 글">
      <section className="members-panel__section">
        <h3 className="members-panel__label">참가자 {members.length}</h3>
        {members.length === 0 ? (
          <p className="members-panel__empty">아직 참가자가 없습니다</p>
        ) : (
          <ul className="members-panel__list">
            {members.map((m) => (
              <MemberCard key={m.id} member={m} now={now} />
            ))}
          </ul>
        )}
      </section>
      <section className="members-panel__section">
        <h3 className="members-panel__label">열린 글 {openPosts.length}</h3>
        {openPosts.length === 0 ? (
          <p className="members-panel__empty">열린 글이 없습니다</p>
        ) : (
          <ul className="members-panel__list members-panel__list--tight">
            {openPosts.map((m) => {
              const title = m.title.trim() || firstLine(m.body) || '(제목 없음)'
              return (
                <li key={m.id}>
                  <button type="button" className="open-post" title={title} onClick={() => onOpenThread(m.id)}>
                    <span className="open-post__num">#{m.id}</span>
                    <span className="open-post__title">{title}</span>
                  </button>
                </li>
              )
            })}
          </ul>
        )}
      </section>
    </aside>
  )
}
