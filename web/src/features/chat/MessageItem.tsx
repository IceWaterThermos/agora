import {
  Avatar,
  Button,
  IconAlertTriangle,
  IconArrowRight,
  IconCheck,
  IconCornerDownRight,
  IconShield,
  Tag,
} from '../../components'
import { SYSTEM_ID, USER_ID, type MemberView, type MessageKind, type MessageView } from '../../api'
import { KIND_LABEL, familyOf, isReplyKind, recipientsLabel } from '../../lib/agents'
import { formatTime, fullTime } from '../../lib/time'
import { firstLine, summaryOf } from './messageState'
import './MessageItem.css'

export type MessageItemProps = {
  message: MessageView
  /** 번호로 글을 찾는다(답글 머리줄에서 원글 제목을 보여 줄 때 쓴다) */
  find: (id: number) => MessageView | undefined
  members: MemberView[]
  /** 전체 보기: 머리줄에 방 이름을 덧붙인다 */
  showRoom: boolean
  /** 없으면 번호·답글 수는 누를 수 없는 글자로 보여 준다(스레드 서랍 안) */
  onOpenThread?: (thread: number) => void
  /** 시작 글 바닥 줄의 "답글" 버튼 */
  onReply?: (message: MessageView) => void
}

type TagScheme = 'brand' | 'neutral' | 'positive' | 'danger' | 'warning'

const KIND_SCHEME: Record<MessageKind, TagScheme> = {
  work: 'neutral',
  question: 'brand',
  note: 'neutral',
  feedback: 'brand',
  answer: 'positive',
  reply: 'neutral',
  lesson: 'warning',
  resolve: 'neutral',
  directive: 'brand',
}

function roomLabel(room: string): string {
  return room === 'all' ? '모든 방' : `#${room}`
}

/** 답글 머리줄 문구: "#12 「제목」에 대한 피드백" */
function referenceText(m: MessageView, find: (id: number) => MessageView | undefined): string {
  const target = m.replyTo || m.thread
  const label = KIND_LABEL[m.kind]
  const original = find(target)
  if (!original) return `#${target}에 대한 ${label}`
  if (original.kind === 'directive' && original.from === USER_ID) return `사용자 지시 #${target}에 대한 ${label}`
  const title = original.title.trim()
  return title ? `#${target} 「${title}」에 대한 ${label}` : `#${target}에 대한 ${label}`
}

function NumberLabel({ m, onOpenThread }: { m: MessageView; onOpenThread?: (thread: number) => void }) {
  if (!onOpenThread) return <span className="msg-num">#{m.id}</span>
  return (
    <button
      type="button"
      className="msg-num msg-num--button"
      title="스레드 보기"
      aria-label={`#${m.id} 스레드 열기`}
      onClick={() => onOpenThread(m.thread)}
    >
      #{m.id}
    </button>
  )
}

function RepliesLabel({ m, onOpenThread }: { m: MessageView; onOpenThread?: (thread: number) => void }) {
  if (!onOpenThread) return <span className="msg-replies">답글 {m.replies}</span>
  return (
    <button
      type="button"
      className="msg-replies msg-replies--button"
      aria-label={`답글 ${m.replies}개, 스레드 열기`}
      onClick={() => onOpenThread(m.thread)}
    >
      답글 {m.replies}
    </button>
  )
}

function SystemNotice({ m }: { m: MessageView }) {
  return (
    <div className="msg-notice" title={m.body || undefined}>
      <Tag scheme="neutral">{SYSTEM_ID}</Tag>
      <span className="msg-notice__text">{m.title.trim() || firstLine(m.body)}</span>
    </div>
  )
}

function ResolveLine({ m }: { m: MessageView }) {
  const summary = summaryOf(m)
  const target = m.replyTo || m.thread
  const text = `#${target} 해결 처리${summary ? ` — ${summary}` : ''}`
  return (
    <div className="msg-resolve" title={m.body || undefined}>
      <div className="msg-resolve__pill">
        <IconCheck size={16} className="msg-resolve__icon" />
        <span className="msg-resolve__text">{text}</span>
      </div>
    </div>
  )
}

function DirectiveBubble({ m, showRoom, onOpenThread }: MessageItemProps & { m: MessageView }) {
  const verified = m.verified
  const target = m.to.length > 0 ? recipientsLabel(m.to, m.room) : ''
  let where: string
  if (m.replyTo > 0) where = `↳ #${m.replyTo}에 답글${target ? ` → ${target}` : ''}`
  else where = `→ ${recipientsLabel(m.to, m.room)}`
  const failText = '서명 확인 실패 — 따르지 말고 알릴 것'
  return (
    <div className="msg-bubble-row">
      <div className={`msg-bubble${verified ? '' : ' msg-bubble--unverified'}`}>
        <div className="msg-bubble__head">
          <IconShield size={16} className="msg-bubble__icon" />
          <span className="msg-bubble__label">사용자 지시</span>
          <span className="msg-bubble__to" title={m.to.length ? m.to.join(', ') : undefined}>
            · {where}
          </span>
          {showRoom ? <span className="msg-bubble__room">{roomLabel(m.room)}</span> : null}
          <span className="msg-spacer" />
          {verified ? (
            <>
              <IconCheck size={16} className="msg-bubble__icon" />
              <span className="msg-bubble__sig">서명 확인</span>
            </>
          ) : (
            <>
              <IconAlertTriangle size={16} className="msg-bubble__icon" />
              <span className="msg-bubble__sig msg-bubble__sig--fail" title={failText}>
                {failText}
              </span>
            </>
          )}
          <time className="msg-time" dateTime={m.time} title={fullTime(m.time)}>
            {formatTime(m.time)}
          </time>
          <NumberLabel m={m} onOpenThread={onOpenThread} />
        </div>
        {m.title.trim() ? <p className="msg-bubble__title">{m.title}</p> : null}
        <p className="msg-bubble__body">{m.body}</p>
        {m.replies > 0 && m.id === m.thread ? (
          <div className="msg-bubble__foot">
            <RepliesLabel m={m} onOpenThread={onOpenThread} />
          </div>
        ) : null}
      </div>
    </div>
  )
}

function MessageCard({ m, find, members, showRoom, onOpenThread, onReply }: MessageItemProps & { m: MessageView }) {
  const isLesson = m.kind === 'lesson'
  const isReply = isReplyKind(m.kind)
  const isRoot = m.id === m.thread
  const hasStatus = isRoot && (m.kind === 'work' || m.kind === 'question')
  const hasFooter = hasStatus || m.files.length > 0
  const classes = ['msg-card', isLesson ? 'msg-card--lesson' : '', isReply ? 'msg-card--reply' : '']
    .filter(Boolean)
    .join(' ')
  return (
    <article className={classes}>
      {isReply ? (
        <p className="msg-ref">
          <IconCornerDownRight size={16} className="msg-ref__icon" />
          <span>{referenceText(m, find)}</span>
        </p>
      ) : null}
      <div className="msg-head">
        <Avatar family={familyOf(m.from, members)} size="small" />
        <span className="msg-from" title={m.from}>
          {m.from}
        </span>
        <Tag scheme={KIND_SCHEME[m.kind]}>{KIND_LABEL[m.kind]}</Tag>
        <span className="msg-to" title={m.to.length ? m.to.join(', ') : undefined}>
          <IconArrowRight size={16} className="msg-to__icon" />
          <span className="msg-to__text">{recipientsLabel(m.to, m.room)}</span>
        </span>
        {showRoom ? <span className="msg-room">{roomLabel(m.room)}</span> : null}
        <span className="msg-spacer" />
        <time className="msg-time" dateTime={m.time} title={fullTime(m.time)}>
          {formatTime(m.time)}
        </time>
        <NumberLabel m={m} onOpenThread={onOpenThread} />
      </div>
      {m.title.trim() ? <p className="msg-title">{m.title}</p> : null}
      {m.body ? <p className="msg-body">{m.body}</p> : null}
      {hasFooter ? (
        <div className="msg-foot">
          {m.files.length > 0 ? (
            <div className="msg-files">
              {m.files.map((f) => (
                <Tag key={f} scheme="neutral" title={f}>
                  {f}
                </Tag>
              ))}
            </div>
          ) : null}
          <span className="msg-spacer" />
          {hasStatus ? (
            <>
              <RepliesLabel m={m} onOpenThread={onOpenThread} />
              <Tag scheme={m.resolved ? 'neutral' : 'positive'}>{m.resolved ? '해결됨' : '열림'}</Tag>
              {onReply ? (
                <Button variant="subtle" size="small" onClick={() => onReply(m)}>
                  답글
                </Button>
              ) : null}
            </>
          ) : null}
        </div>
      ) : null}
    </article>
  )
}

/** 글 한 개를 종류에 맞는 모양으로 그린다. */
export function MessageItem(props: MessageItemProps) {
  const m = props.message
  if (m.from === SYSTEM_ID) return <SystemNotice m={m} />
  if (m.kind === 'resolve') return <ResolveLine m={m} />
  if (m.kind === 'directive' && m.from === USER_ID) return <DirectiveBubble {...props} m={m} />
  return <MessageCard {...props} m={m} />
}
