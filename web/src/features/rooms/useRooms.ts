import { useCallback, useEffect, useRef, useState } from 'react'
import { api, errorMessage } from '../../api'
import type { RoomView } from '../../api'

const POLL_MS = 15_000

/** 게시판의 방 목록을 읽고 15초마다(창이 보일 때만) 다시 읽는다. enabled 가 false 면 읽지 않는다. */
export function useRooms(boardId: string, enabled: boolean) {
  const [rooms, setRooms] = useState<RoomView[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  // 늦게 도착한 이전 응답이 최신 상태를 덮어쓰지 않게 한다.
  const seq = useRef(0)

  const reload = useCallback(async () => {
    const mine = ++seq.current
    try {
      const list = await api.listRooms(boardId)
      if (mine !== seq.current) return
      setRooms(list)
      setError(null)
    } catch (err) {
      if (mine !== seq.current) return
      setError(errorMessage(err))
    }
  }, [boardId])

  useEffect(() => {
    if (!enabled) return
    void reload()
    const timer = window.setInterval(() => {
      if (!document.hidden) void reload()
    }, POLL_MS)
    return () => {
      window.clearInterval(timer)
      seq.current++
    }
  }, [enabled, reload])

  /** 방을 만들거나 주제를 바꾼 직후, 다시 읽기 전에 목록에 바로 반영한다. */
  const upsert = useCallback((room: RoomView) => {
    setRooms((prev) => {
      const list = prev ?? []
      return list.some((r) => r.name === room.name)
        ? list.map((r) => (r.name === room.name ? room : r))
        : [...list, room]
    })
  }, [])

  return { rooms, error, reload, upsert }
}
