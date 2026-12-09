import { useState } from 'react'

/** open 이 false 에서 true 로 바뀌는 렌더에서 reset 을 한 번 호출해 내부 상태를 처음 값으로 되돌린다. */
export function useOpenReset(open: boolean, reset: () => void) {
  const [prevOpen, setPrevOpen] = useState(open)
  if (open !== prevOpen) {
    setPrevOpen(open)
    if (open) reset()
  }
}
