// 사용자 지시·답글을 보낼 수 있는지와 막혔을 때 안내 문구.
import type { BoardSummary } from '../../api'

/**
 * 앱에서 사용자 지시를 보낼 수 없을 때의 안내 문구. 보낼 수 있으면 null.
 * 판단은 앱 백엔드가 계산한 canDirect 만 따른다(needsUpgrade 만으로는 막히지 않는다).
 * 서명 키가 이 PC와 다르면 키 교체를, 그 밖(키 없는 형식 등)이면 패치를 안내한다.
 */
export function directBlockedMessage(board: Pick<BoardSummary, 'canDirect' | 'keyMismatch'>): string | null {
  if (board.canDirect) return null
  if (board.keyMismatch) {
    return '이 게시판의 서명 키가 이 PC와 달라 지시를 보낼 수 없습니다. 패치에서 서명 키를 바꾸세요'
  }
  return '게시판을 패치해야 사용자 지시를 보낼 수 있습니다'
}
