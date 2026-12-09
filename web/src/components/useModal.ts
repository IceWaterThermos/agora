import { useEffect, useRef } from 'react'
import type { MouseEvent, RefObject } from 'react'

const FOCUSABLE =
  'input:not([disabled]):not([type="hidden"]), select:not([disabled]), textarea:not([disabled]), button:not([disabled]), a[href], [tabindex]:not([tabindex="-1"])'

/**
 * `<dialog>` 를 open 값에 맞춰 모달로 열고 닫는다.
 * 열 때 initialFocusRef 또는 focusScope 안의 첫 포커스 가능 요소로 포커스를 옮기고,
 * 닫을 때(또는 제거될 때) 열기 전에 포커스가 있던 요소로 되돌린다.
 */
export function useModalDialog(
  open: boolean,
  focusScope: string,
  initialFocusRef?: RefObject<HTMLElement | null>,
) {
  const ref = useRef<HTMLDialogElement>(null)

  useEffect(() => {
    const dialog = ref.current
    if (!open || !dialog) return
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null
    if (!dialog.open) dialog.showModal()
    const target = initialFocusRef?.current ?? dialog.querySelector<HTMLElement>(`${focusScope} :is(${FOCUSABLE})`)
    target?.focus()
    return () => {
      if (dialog.open) dialog.close()
      if (previous && previous.isConnected) previous.focus()
    }
    // initialFocusRef 는 열 때 한 번만 읽는다.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, focusScope])

  return ref
}

/** 배경(::backdrop) 클릭으로 닫는 핸들러. 누르기와 떼기가 모두 배경일 때만 닫는다(텍스트 선택 드래그 보호). */
export function useBackdropClose(enabled: boolean, onClose: () => void) {
  const pressedOnBackdrop = useRef(false)
  return {
    onMouseDown: (event: MouseEvent<HTMLDialogElement>) => {
      pressedOnBackdrop.current = event.target === event.currentTarget
    },
    onClick: (event: MouseEvent<HTMLDialogElement>) => {
      const hit = event.target === event.currentTarget && pressedOnBackdrop.current
      pressedOnBackdrop.current = false
      if (hit && enabled) onClose()
    },
  }
}
