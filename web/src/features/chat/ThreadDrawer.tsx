import { useEffect, useMemo, useRef, useState } from 'react'
import type { KeyboardEvent, ReactNode } from 'react'
import { Button, Drawer, IconCheck, IconSend, InputField, Tag, TextareaField } from '../../components'
import { api, errorMessage, type BoardSummary, type MemberView, type MessageView } from '../../api'
import { MessageItem } from './MessageItem'
import { directBlockedMessage } from './directGuard'
import { isSendShortcut } from './Composer'
import { groupAcks, isThreadResolved, sortById, summaryOf } from './messageState'
import './ThreadDrawer.css'

export type ThreadDrawerProps = {
  board: BoardSummary
  /** 스레드 번호(시작 글 번호) */
  thread: number
  /** 워크스페이스가 가진 글. 이 스레드의 글은 앱 백엔드에서 받은 것보다 우선한다 */
  messages: MessageView[]
  members: MemberView[]
  showRoom: boolean
  onClose: () => void
  /** 앱 백엔드가 돌려준 새 글(답글·해결 글) */
  onSent: (message: MessageView) => void
}

type LoadStatus = 'loading' | 'ready' | 'error'

/** 스레드 보기 오른쪽 서랍. 부모가 `key={thread}` 로 마운트한다. */
export function ThreadDrawer({ board, thread, messages, members, showRoom, onClose, onSent }: ThreadDrawerProps) {
  const [fetched, setFetched] = useState<MessageView[]>([])
  const [status, setStatus] = useState<LoadStatus>('loading')
  const [loadError, setLoadError] = useState('')
  const [reloadKey, setReloadKey] = useState(0)

  const [text, setText] = useState('')
  const [sending, setSending] = useState(false)
  const [sendError, setSendError] = useState('')

  const [resolveOpen, setResolveOpen] = useState(false)
  const [summary, setSummary] = useState('')
  const [resolving, setResolving] = useState(false)
  const [resolveError, setResolveError] = useState('')

  const textRef = useRef<HTMLTextAreaElement>(null)
  const endRef = useRef<HTMLDivElement>(null)
  const wasSending = useRef(false)

  useEffect(() => {
    let cancelled = false
    api
      .thread(board.id, thread)
      .then((list) => {
        if (cancelled) return
        setFetched(list)
        setLoadError('')
        setStatus('ready')
      })
      .catch((err: unknown) => {
        if (cancelled) return
        setLoadError(errorMessage(err))
        setStatus('error')
      })
    return () => {
      cancelled = true
    }
  }, [board.id, thread, reloadKey])

  // 앱 백엔드에서 받은 글과 워크스페이스 글을 번호로 합친다(같은 번호는 워크스페이스 쪽 우선).
  const items = useMemo(() => {
    const map = new Map<number, MessageView>()
    for (const m of fetched) map.set(m.id, m)
    for (const m of messages) if (m.thread === thread) map.set(m.id, m)
    return sortById([...map.values()])
  }, [fetched, messages, thread])
  const byId = useMemo(() => new Map(items.map((m) => [m.id, m])), [items])
  const find = useMemo(() => (id: number) => byId.get(id), [byId])

  const root = byId.get(thread)
  const resolved = isThreadResolved(root, items)
  const replyCount = items.filter((m) => m.id !== thread && m.kind !== 'resolve' && m.kind !== 'ack').length
  const grouped = useMemo(() => groupAcks(items), [items])
  const lastId = items.length > 0 ? items[items.length - 1].id : 0
  const busy = sending || resolving
  const blockedMessage = directBlockedMessage(board)

  // 새 항목이 오면 맨 아래로 스크롤한다.
  useEffect(() => {
    endRef.current?.scrollIntoView({ block: 'end' })
  }, [lastId, status])

  // 전송이 끝나면 입력칸으로 돌아온다(전송 중에는 입력칸이 비활성이다).
  useEffect(() => {
    if (wasSending.current && !sending) textRef.current?.focus()
    wasSending.current = sending
  }, [sending])

  async function send() {
    const body = text.trim()
    if (!body || sending || !root) return
    setSending(true)
    setSendError('')
    try {
      const created = await api.postMessage(board.id, { room: root.room, to: [], title: '', body, replyTo: thread })
      setText('')
      onSent(created)
    } catch (err) {
      setSendError(errorMessage(err))
    } finally {
      setSending(false)
    }
  }

  async function resolve() {
    const body = summary.trim()
    if (!body || resolving) return
    setResolving(true)
    setResolveError('')
    try {
      const created = await api.resolve(board.id, thread, body)
      setResolveOpen(false)
      setSummary('')
      onSent(created)
      setReloadKey((k) => k + 1)
    } catch (err) {
      setResolveError(errorMessage(err))
    } finally {
      setResolving(false)
    }
  }

  function onReplyKeyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (isSendShortcut(event)) {
      event.preventDefault()
      void send()
    }
  }

  function onSummaryKeyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (event.key === 'Enter' && !event.nativeEvent.isComposing) {
      event.preventDefault()
      void resolve()
    }
  }

  function retry() {
    setStatus('loading')
    setReloadKey((k) => k + 1)
  }

  const subtitle = root ? `${showRoom ? `#${root.room} · ` : ''}${summaryOf(root) || '(제목 없음)'} · 답글 ${replyCount}` : undefined

  const headerActions = resolved ? (
    <Tag scheme="positive">해결됨</Tag>
  ) : (
    <Button
      variant="neutral"
      size="small"
      iconStart={<IconCheck />}
      disabled={!root || busy || resolveOpen}
      onClick={() => {
        setResolveError('')
        setResolveOpen(true)
      }}
    >
      해결 처리
    </Button>
  )

  let body: ReactNode
  if (status === 'loading' && items.length === 0) {
    body = (
      <p className="thread-state" role="status">
        불러오는 중…
      </p>
    )
  } else if (status === 'error' && items.length === 0) {
    body = (
      <div className="thread-state thread-state--error">
        <p role="alert">{loadError}</p>
        <Button variant="neutral" size="small" onClick={retry}>
          다시 시도
        </Button>
      </div>
    )
  } else if (items.length === 0) {
    body = <p className="thread-state">이 스레드의 글을 찾지 못했습니다.</p>
  } else {
    body = grouped.items.map((m) => (
      <MessageItem
        key={m.id}
        message={m}
        acks={grouped.acks.get(m.id)}
        find={find}
        members={members}
        showRoom={showRoom}
        onReply={() => textRef.current?.focus()}
      />
    ))
  }

  const footer = (
    <div className="thread-footer">
      {resolveOpen ? (
        <div className="thread-resolve">
          <InputField
            label="해결 요약"
            placeholder="어떻게 해결했는지 한 줄로 적습니다"
            value={summary}
            disabled={resolving}
            error={resolveError || undefined}
            onChange={(e) => setSummary(e.target.value)}
            onKeyDown={onSummaryKeyDown}
            autoFocus
          />
          <div className="thread-resolve__actions">
            <Button
              variant="neutral"
              size="small"
              disabled={resolving}
              onClick={() => {
                setResolveOpen(false)
                setResolveError('')
              }}
            >
              취소
            </Button>
            <Button
              variant="primary"
              size="small"
              iconStart={<IconCheck />}
              disabled={resolving || !summary.trim()}
              onClick={() => void resolve()}
            >
              확인
            </Button>
          </div>
        </div>
      ) : null}
      <div className="thread-footer__chip">
        <Tag scheme="neutral">{`#${thread}에 답글`}</Tag>
      </div>
      <TextareaField
        ref={textRef}
        className="thread-reply"
        label="답글 내용"
        hideLabel
        placeholder="이 스레드에 답글로 지시를 보냅니다"
        value={text}
        disabled={sending}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={onReplyKeyDown}
      />
      {blockedMessage ? (
        <p className="thread-footer__warn" role="status">
          {blockedMessage}
        </p>
      ) : null}
      {sendError ? (
        <p className="thread-footer__error" role="alert">
          {sendError}
        </p>
      ) : null}
      <div className="thread-footer__row">
        <p className="thread-footer__note">서명되어 사용자 지시로 전달됩니다</p>
        <Button
          variant="primary"
          size="medium"
          iconStart={<IconSend />}
          disabled={sending || !root || !text.trim()}
          onClick={() => void send()}
        >
          답글 보내기
        </Button>
      </div>
    </div>
  )

  return (
    <Drawer
      open
      onClose={onClose}
      title={`스레드 #${thread}`}
      subtitle={subtitle}
      headerActions={headerActions}
      footer={footer}
      busy={busy}
    >
      {body}
      <div ref={endRef} className="thread-end" aria-hidden="true" />
    </Drawer>
  )
}
