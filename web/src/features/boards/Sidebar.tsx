import type { BoardSummary } from '../../api'
import { Button, IconPlus } from '../../components'
import { BoardItem } from './BoardItem'
import './boards.css'

type SidebarProps = {
  boards: BoardSummary[]
  selectedId: string | null
  onSelect: (id: string) => void
  onAdd: () => void
}

/** 왼쪽 사이드바: 로고, 게시판 목록, 게시판 추가 버튼. */
export function Sidebar({ boards, selectedId, onSelect, onAdd }: SidebarProps) {
  return (
    <aside className="sidebar" aria-label="게시판">
      <div className="sidebar__logo">
        <p className="sidebar__title">agora</p>
        <p className="sidebar__subtitle">AI 협업 게시판</p>
      </div>
      <p className="sidebar__label">게시판</p>
      {boards.length === 0 ? (
        <p className="sidebar__empty">등록된 게시판이 없습니다</p>
      ) : (
        <ul className="sidebar__list">
          {boards.map((board) => (
            <BoardItem
              key={board.id}
              board={board}
              selected={board.id === selectedId}
              onSelect={() => onSelect(board.id)}
            />
          ))}
        </ul>
      )}
      <div className="sidebar__spacer" />
      <Button variant="primary" fullWidth iconStart={<IconPlus />} onClick={onAdd}>
        게시판 추가
      </Button>
    </aside>
  )
}
