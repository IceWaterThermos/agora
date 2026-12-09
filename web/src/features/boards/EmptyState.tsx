import { Button, IconFolder, IconPlus } from '../../components'
import './boards.css'

/** 등록된 게시판이 없을 때 메인 영역에 보이는 안내(Figma 02). */
export function EmptyState({ onAdd }: { onAdd: () => void }) {
  return (
    <div className="empty-state">
      <div className="empty-state__icon">
        <IconFolder size={40} />
      </div>
      <div className="empty-state__text">
        <h1 className="empty-state__title">등록된 게시판이 없습니다</h1>
        <p className="empty-state__description">
          프로젝트 폴더에 새 게시판을 만들거나, 이미 있는 게시판을 등록하세요.
        </p>
      </div>
      <Button variant="primary" iconStart={<IconPlus />} onClick={onAdd}>
        게시판 추가
      </Button>
    </div>
  )
}
