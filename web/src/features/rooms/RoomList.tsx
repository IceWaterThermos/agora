import type { BoardSummary, RoomView } from '../../api'
import { ROOM_EVERY } from '../../api'
import { Button } from '../../components'
import { relativeTime } from '../../lib/time'
import './rooms.css'

type RoomListProps = {
  board: BoardSummary
  /** null: 아직 읽지 못함 */
  rooms: RoomView[] | null
  error: string | null
  /** 방 이름 또는 '*'(전체 보기) */
  selected: string
  onSelect: (room: string) => void
  onRetry: () => void
}

type RoomItemProps = {
  title: string
  subtitle: string
  members: number
  open: number
  time: string
  selected: boolean
  onSelect: () => void
}

function RoomItem({ title, subtitle, members, open, time, selected, onSelect }: RoomItemProps) {
  return (
    <li>
      <button
        type="button"
        className={`room-item${selected ? ' room-item--selected' : ''}`}
        aria-current={selected ? 'true' : undefined}
        onClick={onSelect}
      >
        <span className="room-item__row">
          <span className="room-item__name">{title}</span>
          <span className="room-item__time">{time}</span>
        </span>
        <span className="room-item__topic" title={subtitle}>
          {subtitle}
        </span>
        <span className="room-item__stats">
          참가 {members} · 열린 글 {open}
        </span>
      </button>
    </li>
  )
}

/** 방 목록 열(Figma Room List). 첫 항목은 모든 방을 합친 "전체 보기"다. */
export function RoomList({ board, rooms, error, selected, onSelect, onRetry }: RoomListProps) {
  return (
    <nav className="room-list" aria-label="방">
      <p className="room-list__label">방</p>
      {error ? (
        <div className="room-list__error">
          <p role="alert">{error}</p>
          <Button variant="neutral" size="small" onClick={onRetry}>
            다시 시도
          </Button>
        </div>
      ) : rooms === null ? (
        <p className="room-list__hint" role="status">
          불러오는 중…
        </p>
      ) : (
        <ul className="room-list__items">
          <RoomItem
            title="전체 보기"
            subtitle="모든 방의 글"
            members={board.members}
            open={board.openPosts}
            time={relativeTime(board.lastActivity)}
            selected={selected === ROOM_EVERY}
            onSelect={() => onSelect(ROOM_EVERY)}
          />
          {rooms.map((room) => (
            <RoomItem
              key={room.name}
              title={`#${room.name}`}
              subtitle={room.topic || '주제 없음'}
              members={room.members}
              open={room.open}
              time={relativeTime(room.last)}
              selected={selected === room.name}
              onSelect={() => onSelect(room.name)}
            />
          ))}
        </ul>
      )}
    </nav>
  )
}
