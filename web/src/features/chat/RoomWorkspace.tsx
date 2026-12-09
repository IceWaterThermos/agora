import { useEffect, useRef, useState } from 'react'
import { Button } from '../../components'
import {
  ROOM_EVERY,
  api,
  errorMessage,
  subscribeRoom,
  type BoardSummary,
  type MemberView,
  type MessageView,
  type RoomView,
} from '../../api'
import { MembersPanel } from '../members'
import { ChatHeader } from './ChatHeader'
import { Composer } from './Composer'
import { ThreadDrawer } from './ThreadDrawer'
import { Timeline } from './Timeline'
import { addMessage, sortById } from './messageState'
import './chat.css'

export type RoomWorkspaceProps = {
  board: BoardSummary
  /** 방 이름 또는 '*'(전체 보기) */
  room: string
  rooms: RoomView[]
  /** 새 글을 받거나 보냈을 때 부른다(방 목록 갱신용) */
  onActivity?: () => void
  /** 패치 다이얼로그를 연다 */
  onRequestUpgrade: () => void
}

type LoadStatus = 'loading' | 'ready' | 'error'

/** 방 하나의 대화 열, 참가자 패널, 스레드 서랍. */
export function RoomWorkspace({ board, room, rooms, onActivity, onRequestUpgrade }: RoomWorkspaceProps) {
  const [messages, setMessages] = useState<MessageView[]>([])
  const [members, setMembers] = useState<MemberView[]>([])
  const [status, setStatus] = useState<LoadStatus>('loading')
  const [errorText, setErrorText] = useState('')
  const [reloadKey, setReloadKey] = useState(0)
  const [connected, setConnected] = useState(true)
  const [replyTo, setReplyTo] = useState<MessageView | null>(null)
  const [drawerThread, setDrawerThread] = useState<number | null>(null)

  // 구독 콜백이 최신 onActivity 를 쓰도록 ref 에 둔다(부모가 매 렌더 새 함수를 줘도 구독을 다시 만들지 않는다).
  const onActivityRef = useRef(onActivity)
  useEffect(() => {
    onActivityRef.current = onActivity
  }, [onActivity])

  useEffect(() => {
    let cancelled = false
    let unsubscribe: (() => void) | undefined
    Promise.all([api.listMessages(board.id, { room, limit: 200 }), api.listMembers(board.id, room)])
      .then(([page, list]) => {
        if (cancelled) return
        setMessages(sortById(page.messages))
        setMembers(list)
        setErrorText('')
        setStatus('ready')
        unsubscribe = subscribeRoom(board.id, room, page.last, {
          onMessage: (m) => {
            setMessages((prev) => addMessage(prev, m))
            onActivityRef.current?.()
          },
          onMembers: setMembers,
          onStatus: setConnected,
        })
      })
      .catch((err: unknown) => {
        if (cancelled) return
        setErrorText(errorMessage(err))
        setStatus('error')
      })
    return () => {
      cancelled = true
      unsubscribe?.()
    }
  }, [board.id, room, reloadKey])

  const every = room === ROOM_EVERY
  const topic = rooms.find((r) => r.name === room)?.topic ?? ''

  function handleSent(m: MessageView) {
    setMessages((prev) => addMessage(prev, m))
    onActivity?.()
  }

  let timelineStatus
  if (status === 'loading') {
    timelineStatus = (
      <p className="chat-state" role="status">
        불러오는 중…
      </p>
    )
  } else if (status === 'error') {
    timelineStatus = (
      <div className="chat-state chat-state--error">
        <p role="alert">{errorText}</p>
        <Button
          variant="neutral"
          size="small"
          onClick={() => {
            setStatus('loading')
            setReloadKey((k) => k + 1)
          }}
        >
          다시 시도
        </Button>
      </div>
    )
  }

  return (
    <div className="chat-workspace">
      <div className="chat-main">
        <ChatHeader room={room} topic={topic} members={members} />
        {!connected ? (
          <p className="chat-offline" role="status">
            실시간 구독을 시작하지 못했습니다. 방을 다시 열면 다시 시도합니다.
          </p>
        ) : null}
        <Timeline
          messages={messages}
          members={members}
          showRoom={every}
          onOpenThread={setDrawerThread}
          onReply={setReplyTo}
          status={timelineStatus}
        />
        <Composer
          board={board}
          room={room}
          members={members}
          replyTo={replyTo}
          onCancelReply={() => setReplyTo(null)}
          onSent={handleSent}
          onRequestUpgrade={onRequestUpgrade}
        />
      </div>
      <MembersPanel members={members} messages={messages} onOpenThread={setDrawerThread} />
      {drawerThread !== null ? (
        <ThreadDrawer
          key={drawerThread}
          board={board}
          thread={drawerThread}
          messages={messages}
          members={members}
          showRoom={every}
          onClose={() => setDrawerThread(null)}
          onSent={handleSent}
        />
      ) : null}
    </div>
  )
}
