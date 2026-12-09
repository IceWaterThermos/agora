import { useState } from 'react'
import { api, errorMessage } from '../../api'
import type { BoardSummary } from '../../api'
import { Button, Dialog } from '../../components'
import './boards.css'

type RemoveBoardDialogProps = {
  open: boolean
  board: BoardSummary
  onClose: () => void
  /** 목록에서 뺀 뒤 호출한다(부모가 목록을 다시 읽는다). */
  onRemoved: () => void
}

/** 게시판을 앱 목록에서만 빼는 확인 대화상자. .agora 와 게시판 데이터는 지우지 않는다. */
export function RemoveBoardDialog(props: RemoveBoardDialogProps) {
  // 열릴 때마다 새로 마운트해 오류·진행 상태를 초기화한다.
  return props.open ? <RemoveBoardDialogBody {...props} /> : null
}

function RemoveBoardDialogBody({ board, onClose, onRemoved }: RemoveBoardDialogProps) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  async function remove() {
    setBusy(true)
    setError(null)
    try {
      await api.removeBoard(board.id)
      onRemoved()
      onClose()
    } catch (err) {
      setError(errorMessage(err))
      setBusy(false)
    }
  }

  return (
    <Dialog
      open
      onClose={onClose}
      width={480}
      busy={busy}
      title="목록에서 제거"
      description={`‘${board.name}’ 게시판을 agora 앱 목록에서 뺍니다. 프로젝트의 .agora 폴더와 게시판 데이터는 지우지 않습니다.`}
      footer={
        <>
          <Button variant="neutral" onClick={onClose} disabled={busy}>
            취소
          </Button>
          <Button variant="primary" onClick={() => void remove()} disabled={busy}>
            제거
          </Button>
        </>
      }
    >
      {error ? (
        <p className="dialog-error" role="alert">
          {error}
        </p>
      ) : null}
    </Dialog>
  )
}
