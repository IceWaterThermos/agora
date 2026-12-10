import { useEffect, useRef, useState } from 'react'
import type { KeyboardEvent } from 'react'
import { Button, IconAlertTriangle, IconSend, Menu, Tag, TextareaField } from '../../components'
import {
  ROOM_ALL,
  ROOM_EVERY,
  api,
  errorMessage,
  type BoardSummary,
  type MemberView,
  type MessageView,
  type PostMessageRequest,
} from '../../api'
import { displayName } from '../../lib/agents'
import { directBlockedMessage } from './directGuard'
import './Composer.css'

export type ComposerProps = {
  board: BoardSummary
  /** 방 이름 또는 '*'(전체 보기) */
  room: string
  members: MemberView[]
  /** 답글 모드일 때 대상이 되는 시작 글 */
  replyTo: MessageView | null
  onCancelReply: () => void
  /** 앱 백엔드가 돌려준 새 글 */
  onSent: (message: MessageView) => void
  onRequestUpgrade: () => void
}

/** Ctrl+Enter(맥은 Cmd+Enter)인지. 한글 조합 중에는 보내지 않는다. */
export function isSendShortcut(event: KeyboardEvent): boolean {
  return event.key === 'Enter' && (event.ctrlKey || event.metaKey) && !event.nativeEvent.isComposing
}

/** 하단 고정 입력창: 받는 사람 선택, 지시 입력, 보내기. */
export function Composer({ board, room, members, replyTo, onCancelReply, onSent, onRequestUpgrade }: ComposerProps) {
  const [text, setText] = useState('')
  const [targets, setTargets] = useState<string[]>([])
  const [sending, setSending] = useState(false)
  const [error, setError] = useState('')
  const textRef = useRef<HTMLTextAreaElement>(null)
  const wasSending = useRef(false)

  const everyRoom = room === ROOM_EVERY
  const allLabel = everyRoom ? '모든 방' : '방 전체'
  // 참가자 목록에서 사라진 사람은 받는 사람에서 뺀다.
  const selected = targets.filter((id) => members.some((m) => m.id === id))
  // 앱 백엔드가 사용자 지시를 받아 줄지는 canDirect 로만 판단한다. 막혀 있어도 보내기는 막지 않고 앱 백엔드 응답을 그대로 보여 준다.
  const blockedMessage = directBlockedMessage(board)

  // 답글 모드로 들어가면 입력칸으로 이동한다.
  useEffect(() => {
    if (replyTo) textRef.current?.focus()
  }, [replyTo])

  // 전송이 끝나면 입력칸으로 돌아온다(전송 중에는 입력칸이 비활성이다).
  useEffect(() => {
    if (wasSending.current && !sending) textRef.current?.focus()
    wasSending.current = sending
  }, [sending])

  let targetLabel: string
  if (replyTo) targetLabel = `받는 사람: ${displayName(replyTo.from)}`
  else if (selected.length === 0) targetLabel = `받는 사람: ${allLabel}`
  else if (selected.length === 1) targetLabel = `받는 사람: ${displayName(selected[0])}`
  else targetLabel = `받는 사람: ${selected.length}명`
  // 칸이 좁아 세션 ID가 잘리므로, 툴팁으로 받는 사람 전체 ID를 보여 준다.
  let targetTitle: string
  if (replyTo) targetTitle = `받는 사람: ${displayName(replyTo.from)}`
  else if (selected.length === 0) targetTitle = `받는 사람: ${allLabel}`
  else targetTitle = `받는 사람: ${selected.map(displayName).join(', ')}`

  function toggle(id: string) {
    setTargets((prev) => (prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id]))
  }

  async function send() {
    const body = text.trim()
    if (!body || sending) return
    setSending(true)
    setError('')
    try {
      const req: PostMessageRequest = replyTo
        ? { room: replyTo.room, to: [], title: '', body, replyTo: replyTo.id }
        : { room: everyRoom ? ROOM_ALL : room, to: selected, title: '', body }
      const created = await api.postMessage(board.id, req)
      setText('')
      onCancelReply()
      onSent(created)
    } catch (err) {
      setError(errorMessage(err))
    } finally {
      setSending(false)
    }
  }

  function onKeyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (isSendShortcut(event)) {
      event.preventDefault()
      void send()
    }
  }

  return (
    <section className="composer" aria-label="지시 보내기">
      {blockedMessage ? (
        <div className="composer-warn" role="status">
          <IconAlertTriangle size={16} className="composer-warn__icon" />
          <p className="composer-warn__text">{blockedMessage}</p>
          <Button variant="primary" size="small" onClick={onRequestUpgrade}>
            패치
          </Button>
        </div>
      ) : null}
      <div className="composer__body">
        {replyTo ? (
          <div className="composer__reply">
            <Tag scheme="neutral" onRemove={onCancelReply} removeLabel="답글 취소">
              {`#${replyTo.id}에 답글`}
            </Tag>
          </div>
        ) : null}
        <div className="composer__row">
          <TextareaField
            ref={textRef}
            className="composer__text"
            label="지시 내용"
            hideLabel
            placeholder="이 방의 AI 세션들에게 지시할 내용을 입력하세요"
            value={text}
            disabled={sending}
            onChange={(e) => setText(e.target.value)}
            onKeyDown={onKeyDown}
          />
          <div className="composer__side">
            <Menu
              appearance="select"
              placement="top"
              align="start"
              triggerLabel="받는 사람 선택"
              trigger={targetLabel}
              triggerTitle={targetTitle}
              disabled={sending || replyTo !== null}
              items={[
                {
                  key: '__all',
                  label: allLabel,
                  checked: selected.length === 0,
                  onSelect: () => setTargets([]),
                },
                ...members.map((m) => ({
                  key: m.id,
                  label: m.id,
                  checked: selected.includes(m.id),
                  keepOpen: true,
                  onSelect: () => toggle(m.id),
                })),
              ]}
            />
            <Button
              variant="primary"
              size="medium"
              fullWidth
              iconStart={<IconSend />}
              disabled={sending || !text.trim()}
              onClick={() => void send()}
            >
              지시 보내기
            </Button>
          </div>
        </div>
        {error ? (
          <p className="composer__error" role="alert">
            {error}
          </p>
        ) : null}
        <p className="composer__note">보낸 지시는 서명되어 AI 세션에 사용자 지시로 전달됩니다</p>
      </div>
    </section>
  )
}
