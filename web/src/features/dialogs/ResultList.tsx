import { IconCheck, Tag } from '../../components'
import type { FileResult } from '../../api'

type Scheme = 'neutral' | 'positive' | 'danger'

/** 앱 백엔드가 준 상태 문구를 태그 색으로 옮긴다. 문구 자체는 그대로 보여 준다. */
export function stateScheme(item: FileResult): Scheme {
  if (item.error || item.state.includes('실패')) return 'danger'
  if (/건너뜀|변경 없음|유지|없음/.test(item.state)) return 'neutral'
  return 'positive'
}

/** 파일 이름(고정폭)과 처리 상태 태그의 목록. 오류가 있으면 아래에 오류 문구를 덧붙인다. */
export function FileResultList({ items, label }: { items: FileResult[]; label: string }) {
  if (items.length === 0) return null
  return (
    <ul className="dlg-results" aria-label={label}>
      {items.map((item) => (
        <li key={item.name} className="dlg-results__item">
          <div className="dlg-results__row">
            <span className="dlg-results__name mono">{item.name}</span>
            <Tag scheme={stateScheme(item)}>{item.state}</Tag>
          </div>
          {item.error ? <p className="dlg-results__error">{item.error}</p> : null}
        </li>
      ))}
    </ul>
  )
}

/** 체크 아이콘이 앞에 붙는 문장 목록(패치 미리보기·처리 내용). */
export function CheckList({ items, label }: { items: string[]; label: string }) {
  if (items.length === 0) return null
  return (
    <ul className="dlg-checklist" aria-label={label}>
      {items.map((text, index) => (
        <li key={`${index}-${text}`} className="dlg-checklist__item">
          <IconCheck size={16} className="dlg-checklist__icon" />
          <span>{text}</span>
        </li>
      ))}
    </ul>
  )
}
