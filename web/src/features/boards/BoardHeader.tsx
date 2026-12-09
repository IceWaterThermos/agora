import type { BoardSummary, Meta } from '../../api'
import { Button, IconMoreHorizontal, IconPlus, Menu, Tag } from '../../components'
import { formatLabel } from './format'
import './boards.css'

type BoardHeaderProps = {
  board: BoardSummary
  meta: Meta | null
  onUpgrade: () => void
  onCreateRoom: () => void
  onRemove: () => void
}

/** 게시판 화면 상단: 이름·형식·패치 상태·경로와 방 만들기·더보기. */
export function BoardHeader({ board, meta, onUpgrade, onCreateRoom, onRemove }: BoardHeaderProps) {
  return (
    <header className="board-header">
      <div className="board-header__block">
        <div className="board-header__title-row">
          <h1 className="board-header__title" title={board.name}>
            {board.name}
          </h1>
          <Tag scheme="neutral">{formatLabel(board.format, meta, board.latestFormat)}</Tag>
          {board.needsUpgrade ? (
            <>
              <Tag scheme="warning" variant="primary" title={board.upgradeReasons.join('\n')}>
                패치 필요
              </Tag>
              <Button variant="primary" size="small" onClick={onUpgrade}>
                패치
              </Button>
            </>
          ) : null}
          {board.keyMismatch ? <Tag scheme="warning">서명 키 불일치</Tag> : null}
          {!board.exists ? <Tag scheme="danger">폴더 없음</Tag> : null}
        </div>
        <p className="board-header__path mono" title={board.path}>
          {board.path}
        </p>
      </div>
      <div className="board-header__actions">
        <Button variant="neutral" size="small" iconStart={<IconPlus />} onClick={onCreateRoom} disabled={!board.exists}>
          방 만들기
        </Button>
        <Menu
          appearance="icon"
          triggerLabel="더보기"
          trigger={<IconMoreHorizontal size={20} />}
          items={[{ key: 'remove', label: '목록에서 제거', danger: true, onSelect: onRemove }]}
        />
      </div>
    </header>
  )
}
