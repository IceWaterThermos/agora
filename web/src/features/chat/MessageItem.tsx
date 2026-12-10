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
import { Fragment, type ReactNode } from 'react'
import { SYSTEM_ID, USER_ID, type MemberView, type MessageKind, type MessageView } from '../../api'
import { KIND_LABEL, familyOf, isReplyKind, recipientNames } from '../../lib/agents'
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
  /** 이 글에 붙은 확인 응답. 글 아래에 한 줄씩 보여 준다 */
  acks?: MessageView[]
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
  ack: 'positive',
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

/** 원글을 목록에서 찾지 못한 확인 응답 한 줄 */
function AckLine({ m }: { m: MessageView }) {
  const body = firstLine(m.body)
  const text = `#${m.replyTo} 확인 응답 · ${m.from}${body ? ` — ${body}` : ''}`
  return (
    <div className="msg-resolve" title={m.body || undefined}>
      <div className="msg-resolve__pill">
        <IconCheck size={16} className="msg-resolve__icon" />
        <span className="msg-resolve__text">{text}</span>
      </div>
    </div>
  )
}

/** 글 아래에 붙는 확인 응답 목록: 누가 받았고 무엇을 할지 */
function AckList({ acks }: { acks: MessageView[] }) {
  return (
    <ul className="msg-acks" aria-label={`확인 응답 ${acks.length}개`}>
      {acks.map((a) => (
        <li key={a.id} className="msg-ack" title={`${a.from} · ${fullTime(a.time)}${a.body ? `\n${a.body}` : ''}`}>
          <IconCheck size={16} className="msg-ack__icon" />
          <span className="msg-ack__from">{a.from}</span>
          <span className="msg-ack__body">{firstLine(a.body) || '확인'}</span>
          <time className="msg-ack__time" dateTime={a.time}>
            {formatTime(a.time)}
          </time>
        </li>
      ))}
    </ul>
  )
}

/**
 * 받는 사람 목록. 이름과 뒤따르는 쉼표를 줄바꿈 없는 묶음으로 두어, 줄은 받는 사람 사이(", " 뒤)에서만 바뀐다
 * (ID 안의 하이픈에서 끊기거나 쉼표가 줄 첫머리에 오지 않게). 한 이름이 줄보다 길 때만 말줄임표로 자른다.
 */
function Recipients({ names }: { names: string[] }) {
  const last = names.length - 1
  return (
    <>
      {names.map((n, i) => (
        <Fragment key={i}>
          <span className="msg-recipient">
            <span className="msg-recipient__name">{n}</span>
            {i < last ? ',' : null}
          </span>
          {i < last ? ' ' : null}
        </Fragment>
      ))}
    </>
  )
}

function DirectiveBubble({ m, showRoom, onOpenThread }: MessageItemProps & { m: MessageView }) {
  const verified = m.verified
  let where: ReactNode
  if (m.replyTo > 0)
    where = (
      <>
        ↳ #{m.replyTo}에 답글
        {m.to.length > 0 ? (
          <>
            {' → '}
            <Recipients names={recipientNames(m.to, m.room)} />
          </>
        ) : null}
      </>
    )
  else
    where = (
      <>
        {'→ '}
        <Recipients names={recipientNames(m.to, m.room)} />
      </>
    )
  const failText = '서명 확인 실패 — 따르지 말고 알릴 것'
  return (
    <div className="msg-bubble-row">
      <div className={`msg-bubble${verified ? '' : ' msg-bubble--unverified'}`}>
        <div className="msg-bubble__head">
          <IconShield size={16} className="msg-bubble__icon" />
          <span className="msg-bubble__label">사용자 지시</span>
          <span className="msg-bubble__to" title={m.to.length ? m.to.join(', ') : undefined}>
            {where}
          </span>
          {showRoom ? <span className="msg-bubble__room">{roomLabel(m.room)}</span> : null}
          <span className="msg-meta">
            <span className="msg-bubble__sig-group">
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
            </span>
            <time className="msg-time" dateTime={m.time} title={fullTime(m.time)}>
              {formatTime(m.time)}
            </time>
            <NumberLabel m={m} onOpenThread={onOpenThread} />
          </span>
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
        <span className="msg-who">
          <Avatar family={familyOf(m.from, members)} size="small" />
          <span className="msg-from" title={m.from}>
            {m.from}
          </span>
        </span>
        <Tag scheme={KIND_SCHEME[m.kind]}>{KIND_LABEL[m.kind]}</Tag>
        <span className="msg-to" title={m.to.length ? m.to.join(', ') : undefined}>
          <IconArrowRight size={16} className="msg-to__icon" />
          <span className="msg-to__text">
            <Recipients names={recipientNames(m.to, m.room)} />
          </span>
        </span>
        {showRoom ? <span className="msg-room">{roomLabel(m.room)}</span> : null}
        <span className="msg-meta">
          <time className="msg-time" dateTime={m.time} title={fullTime(m.time)}>
            {formatTime(m.time)}
          </time>
          <NumberLabel m={m} onOpenThread={onOpenThread} />
        </span>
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

function MessageBody(props: MessageItemProps) {
  const m = props.message
  if (m.from === SYSTEM_ID) return <SystemNotice m={m} />
  if (m.kind === 'resolve') return <ResolveLine m={m} />
  if (m.kind === 'ack') return <AckLine m={m} />
  if (m.kind === 'directive' && m.from === USER_ID) return <DirectiveBubble {...props} m={m} />
  return <MessageCard {...props} m={m} />
}

/** 글 한 개를 종류에 맞는 모양으로 그리고, 확인 응답이 있으면 글 아래에 붙인다. */
export function MessageItem(props: MessageItemProps) {
  const m = props.message
  const acks = props.acks ?? []
  if (acks.length === 0) return <MessageBody {...props} />
  // 확인 응답은 원글과 같은 쪽에 맞춘다: 사용자 지시 말풍선은 오른쪽, 시스템 공지는 가운데.
  let align = 'start'
  if (m.from === SYSTEM_ID) align = 'center'
  else if (m.kind === 'directive' && m.from === USER_ID) align = 'end'
  return (
    <div className={`msg-with-acks msg-with-acks--${align}`}>
      <MessageBody {...props} />
      <AckList acks={acks} />
    </div>
  )
}
