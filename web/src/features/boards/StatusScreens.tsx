import { Button } from '../../components'
import './boards.css'

/** 첫 목록을 불러오는 동안의 화면. */
export function LoadingScreen() {
  return (
    <div className="status-screen" role="status">
      <p className="status-screen__description">불러오는 중…</p>
    </div>
  )
}

/** 게시판 목록을 처음 읽지 못했을 때의 화면. */
export function LoadErrorScreen({ message, onRetry }: { message: string; onRetry: () => void }) {
  return (
    <div className="status-screen">
      <div className="status-screen__text">
        <h1 className="status-screen__title">게시판 목록을 불러오지 못했습니다</h1>
        <p className="status-screen__description" role="alert">
          {message}
        </p>
      </div>
      <Button variant="primary" onClick={onRetry}>
        다시 시도
      </Button>
    </div>
  )
}
