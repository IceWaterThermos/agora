import { useCallback, useEffect, useRef, useState } from 'react'
import type { BoardSummary, Meta, RoomView } from '../../api'
import { ROOM_EVERY } from '../../api'
import { Button } from '../../components'
import { RoomWorkspace } from '../chat'
import { CreateRoomDialog, UpgradeDialog } from '../dialogs'
import { RoomList, useRooms } from '../rooms'
import { BoardHeader } from './BoardHeader'
import { RemoveBoardDialog } from './RemoveBoardDialog'
import { readStored, roomStorageKey, writeStored } from './storage'
import './boards.css'

const ACTIVITY_DEBOUNCE_MS = 1000

type BoardViewProps = {
  board: BoardSummary
  meta: Meta | null
  /** 게시판 요약(참가·열린 글 수, 패치 상태)을 다시 읽는다. */
  onBoardsChanged: () => void
  /** 목록에서 제거를 마쳤다. */
  onRemoved: () => void
}

/** 선택한 게시판 화면: 헤더 + 방 목록 + 방 작업 영역과 게시판 단위 다이얼로그. */
export function BoardView({ board, meta, onBoardsChanged, onRemoved }: BoardViewProps) {
  const { rooms, error, reload, upsert } = useRooms(board.id, board.exists)
  // null: 사용자가 아직 고르지 않음(저장된 값이 없음)
  const [chosen, setChosen] = useState<string | null>(() => readStored(roomStorageKey(board.id)))
  const [createOpen, setCreateOpen] = useState(false)
  const [upgradeOpen, setUpgradeOpen] = useState(false)
  const [removeOpen, setRemoveOpen] = useState(false)

  const room = resolveRoom(chosen, rooms)

  function selectRoom(name: string) {
    setChosen(name)
    writeStored(roomStorageKey(board.id), name)
  }

  // 새 글이 오면 방 목록(마지막 활동·열린 글 수)과 게시판 요약을 잠시 뒤 한 번만 다시 읽는다.
  const timer = useRef<number | undefined>(undefined)
  const handleActivity = useCallback(() => {
    window.clearTimeout(timer.current)
    timer.current = window.setTimeout(() => {
      void reload()
      onBoardsChanged()
    }, ACTIVITY_DEBOUNCE_MS)
  }, [reload, onBoardsChanged])
  useEffect(() => () => window.clearTimeout(timer.current), [])

  function handleRoomSaved(saved: RoomView) {
    upsert(saved)
    selectRoom(saved.name)
    void reload()
  }

  function handleUpgradeDone() {
    onBoardsChanged()
    void reload()
  }

  return (
    <div className="board-view">
      <BoardHeader
        board={board}
        meta={meta}
        onUpgrade={() => setUpgradeOpen(true)}
        onCreateRoom={() => setCreateOpen(true)}
        onRemove={() => setRemoveOpen(true)}
      />
      {board.exists ? (
        <div className="board-view__body">
          <RoomList
            board={board}
            rooms={rooms}
            error={rooms ? null : error}
            selected={room}
            onSelect={selectRoom}
            onRetry={() => void reload()}
          />
          {rooms ? (
            <RoomWorkspace
              key={`${board.id}/${room}`}
              board={board}
              room={room}
              rooms={rooms}
              onActivity={handleActivity}
              onRequestUpgrade={() => setUpgradeOpen(true)}
            />
          ) : (
            <div className="board-view__pending" role="status">
              {error ? '방 목록을 불러오지 못했습니다.' : '불러오는 중…'}
            </div>
          )}
        </div>
      ) : (
        <div className="board-view__missing">
          <div className="board-view__missing-text">
            <h2 className="board-view__missing-title">프로젝트 폴더에서 .agora를 찾을 수 없습니다</h2>
            <p className="board-view__missing-description">
              폴더가 옮겨졌거나 삭제됐을 수 있습니다. 더 이상 쓰지 않는 게시판이면 목록에서 제거하세요.
            </p>
          </div>
          <Button variant="primary" onClick={() => setRemoveOpen(true)}>
            목록에서 제거
          </Button>
        </div>
      )}
      <CreateRoomDialog
        open={createOpen}
        onClose={() => setCreateOpen(false)}
        boardId={board.id}
        rooms={rooms ?? []}
        onSaved={handleRoomSaved}
      />
      <UpgradeDialog
        open={upgradeOpen}
        onClose={() => setUpgradeOpen(false)}
        board={board}
        onDone={handleUpgradeDone}
      />
      <RemoveBoardDialog
        open={removeOpen}
        board={board}
        onClose={() => setRemoveOpen(false)}
        onRemoved={onRemoved}
      />
    </div>
  )
}

/** 저장된 방 → 없으면 main → 없으면 전체 보기. 고른 방이 사라졌으면 전체 보기. */
function resolveRoom(chosen: string | null, rooms: RoomView[] | null): string {
  if (chosen !== null) {
    if (chosen === ROOM_EVERY) return ROOM_EVERY
    return rooms && rooms.some((r) => r.name === chosen) ? chosen : ROOM_EVERY
  }
  return rooms && rooms.some((r) => r.name === 'main') ? 'main' : ROOM_EVERY
}
