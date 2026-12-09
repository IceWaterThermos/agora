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

/** 접근 토큰이 없거나 틀려 서버가 401 을 돌려줬을 때의 전체 화면 안내. */
export function AuthRequired() {
  return (
    <div className="status-screen">
      <div className="status-screen__text">
        <h1 className="status-screen__title">접근 토큰이 필요합니다</h1>
        <p className="status-screen__lead">터미널에 표시된 주소(토큰 포함)로 다시 여세요</p>
        <p className="status-screen__description">
          <code>agora web</code>을 실행하면 터미널에 <code>http://127.0.0.1:&lt;포트&gt;/?token=…</code> 형태의 주소가
          출력됩니다. 그 주소를 브라우저에서 열어야 이 화면을 사용할 수 있습니다.
        </p>
      </div>
    </div>
  )
}
