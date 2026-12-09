import { Avatar, AvatarGroup } from '../../components'
import type { MemberView } from '../../api'
import { ROOM_EVERY } from '../../api'
import { familyOf } from '../../lib/agents'

export type ChatHeaderProps = {
  room: string
  topic: string
  members: MemberView[]
}

/** 대화 위쪽 줄: #방이름, 주제, 참가자 아바타 묶음(접속 중인 참가자 먼저). */
export function ChatHeader({ room, topic, members }: ChatHeaderProps) {
  const every = room === ROOM_EVERY
  const sorted = [...members].sort((a, b) => Number(b.online) - Number(a.online))
  return (
    <header className="chat-head">
      <h2 className="chat-head__name">{every ? '전체 보기' : `#${room}`}</h2>
      {(every ? '모든 방의 글' : topic) ? (
        <p className="chat-head__topic" title={every ? undefined : topic}>
          {every ? '모든 방의 글' : topic}
        </p>
      ) : null}
      <span className="chat-head__spacer" />
      {sorted.length > 0 ? (
        <AvatarGroup max={5} size="small">
          {sorted.map((m) => (
            <Avatar key={m.id} family={familyOf(m.id, members)} size="small" title={m.id} />
          ))}
        </AvatarGroup>
      ) : null}
    </header>
  )
}
