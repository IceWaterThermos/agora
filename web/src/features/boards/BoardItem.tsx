import type { BoardSummary } from '../../api'
import { Tag } from '../../components'
import { shortPath } from './format'

type BoardItemProps = {
  board: BoardSummary
  selected: boolean
  onSelect: () => void
}

/** 사이드바의 게시판 항목(Figma Board Item). */
export function BoardItem({ board, selected, onSelect }: BoardItemProps) {
  const hasTags = board.needsUpgrade || !board.exists || board.keyMismatch
  return (
    <li>
      <button
        type="button"
        className={`board-item${selected ? ' board-item--selected' : ''}`}
        aria-current={selected ? 'true' : undefined}
        title={board.path}
        onClick={onSelect}
      >
        <span className="board-item__row">
          <span className="board-item__name">{board.name}</span>
          <span
            className="board-item__active"
            title={`활성 참가자 ${board.activeMembers}명`}
          >
            <span
              className={`board-item__dot${board.activeMembers > 0 ? ' board-item__dot--on' : ''}`}
              aria-hidden="true"
            />
            <span className="sr-only">활성 참가자 </span>
            {board.activeMembers}
          </span>
        </span>
        <span className="board-item__path mono">{shortPath(board.path)}</span>
        {hasTags ? (
          <span className="board-item__tags">
            {!board.exists ? <Tag scheme="danger">폴더 없음</Tag> : null}
            {board.needsUpgrade ? <Tag scheme="warning">패치 필요</Tag> : null}
            {board.keyMismatch ? <Tag scheme="warning">서명 키 불일치</Tag> : null}
          </span>
        ) : null}
      </button>
    </li>
  )
}
