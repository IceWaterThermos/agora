import { useCallback, useEffect, useRef, useState } from 'react'
import { api, errorMessage, onUnauthorized } from './api'
import type { BoardSummary, Meta } from './api'
import {
  AuthRequired,
  BOARD_STORAGE_KEY,
  BoardView,
  EmptyState,
  LoadErrorScreen,
  LoadingScreen,
  Sidebar,
  readStored,
  writeStored,
} from './features/boards'
import { AddBoardDialog } from './features/dialogs'
import './App.css'

const BOARD_POLL_MS = 15_000

export default function App() {
  const [unauthorized, setUnauthorized] = useState(false)
  const [meta, setMeta] = useState<Meta | null>(null)
  // null: 아직 읽지 못함
  const [boards, setBoards] = useState<BoardSummary[] | null>(null)
  const [loadError, setLoadError] = useState<string | null>(null)
  const [selectedId, setSelectedId] = useState<string | null>(() => readStored(BOARD_STORAGE_KEY))
  const [addOpen, setAddOpen] = useState(false)
  // 첫 목록을 읽은 뒤에는 주기 갱신이 실패해도 화면을 바꾸지 않고 이전 목록을 유지한다.
  const loaded = useRef(false)

  useEffect(() => onUnauthorized(() => setUnauthorized(true)), [])

  const load = useCallback(async () => {
    setLoadError(null)
    try {
      const [m, list] = await Promise.all([api.meta(), api.listBoards()])
      setMeta(m)
      setBoards(list)
      loaded.current = true
    } catch (err) {
      setLoadError(errorMessage(err))
    }
  }, [])

  const refreshBoards = useCallback(async () => {
    try {
      setBoards(await api.listBoards())
      loaded.current = true
    } catch (err) {
      if (!loaded.current) setLoadError(errorMessage(err))
    }
  }, [])

  useEffect(() => {
    void load()
  }, [load])

  // 15초마다 게시판 목록을 다시 읽는다. 창이 숨겨져 있으면 건너뛰고, 다시 보이면 바로 읽는다.
  useEffect(() => {
    if (unauthorized) return
    const tick = () => {
      if (loaded.current && !document.hidden) void refreshBoards()
    }
    const timer = window.setInterval(tick, BOARD_POLL_MS)
    document.addEventListener('visibilitychange', tick)
    return () => {
      window.clearInterval(timer)
      document.removeEventListener('visibilitychange', tick)
    }
  }, [refreshBoards, unauthorized])

  const selectBoard = useCallback((id: string) => {
    setSelectedId(id)
    writeStored(BOARD_STORAGE_KEY, id)
  }, [])

  // BoardView 가 활동 알림 처리 함수의 의존성으로 쓰므로 참조를 유지한다.
  const reloadBoards = useCallback(() => {
    void refreshBoards()
  }, [refreshBoards])

  async function handleAdded(added: BoardSummary) {
    await refreshBoards()
    selectBoard(added.id)
  }

  if (unauthorized) return <AuthRequired />
  if (loadError && boards === null) return <LoadErrorScreen message={loadError} onRetry={() => void load()} />
  if (boards === null) return <LoadingScreen />

  // 선택한 게시판이 목록에서 사라지면 첫 게시판을 고른다.
  const board = boards.find((b) => b.id === selectedId) ?? boards[0]

  return (
    <div className="app">
      <Sidebar
        boards={boards}
        selectedId={board?.id ?? null}
        onSelect={selectBoard}
        onAdd={() => setAddOpen(true)}
      />
      <main className="app__main">
        {board ? (
          <BoardView
            key={board.id}
            board={board}
            meta={meta}
            onBoardsChanged={reloadBoards}
            onRemoved={reloadBoards}
          />
        ) : (
          <EmptyState onAdd={() => setAddOpen(true)} />
        )}
      </main>
      <AddBoardDialog open={addOpen} onClose={() => setAddOpen(false)} onAdded={(b) => void handleAdded(b)} />
    </div>
  )
}
