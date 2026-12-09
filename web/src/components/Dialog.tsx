import { useId } from 'react'
import type { CSSProperties, ReactNode, RefObject } from 'react'
import { IconButton } from './IconButton'
import { IconX } from './icons'
import { useBackdropClose, useModalDialog } from './useModal'
import './Dialog.css'

export type DialogProps = {
  open: boolean
  onClose: () => void
  title: string
  description?: ReactNode
  children?: ReactNode
  footer?: ReactNode
  /** 대화상자 폭(px). 기본 480 */
  width?: number
  initialFocusRef?: RefObject<HTMLElement | null>
  /** 배경 클릭으로 닫기. 기본 true */
  closeOnBackdrop?: boolean
  /** true 면 Esc·배경 클릭·닫기 버튼으로 닫지 않는다 */
  busy?: boolean
  className?: string
}

export function Dialog({
  open,
  onClose,
  title,
  description,
  children,
  footer,
  width = 480,
  initialFocusRef,
  closeOnBackdrop = true,
  busy = false,
  className,
}: DialogProps) {
  const titleId = useId()
  const descriptionId = useId()
  const ref = useModalDialog(open, '.sds-dialog__content', initialFocusRef)
  const backdrop = useBackdropClose(closeOnBackdrop && !busy, onClose)
  const classes = ['sds-dialog', className ?? ''].filter(Boolean).join(' ')
  const style = { '--sds-dialog-width': `${width}px` } as CSSProperties
  return (
    <dialog
      ref={ref}
      className={classes}
      style={style}
      aria-labelledby={titleId}
      aria-describedby={description ? descriptionId : undefined}
      onCancel={(event) => {
        event.preventDefault()
        if (!busy) onClose()
      }}
      {...backdrop}
    >
      {open ? (
        <div className="sds-dialog__surface">
          <div className="sds-dialog__header">
            <h2 id={titleId} className="sds-dialog__title">
              {title}
            </h2>
            {description ? (
              <div id={descriptionId} className="sds-dialog__description">
                {description}
              </div>
            ) : null}
          </div>
          <div className="sds-dialog__content">
            {children ? <div className="sds-dialog__body">{children}</div> : null}
            {footer ? <div className="sds-dialog__footer">{footer}</div> : null}
          </div>
          <IconButton
            className="sds-dialog__close"
            label="닫기"
            icon={<IconX />}
            disabled={busy}
            onClick={onClose}
          />
        </div>
      ) : null}
    </dialog>
  )
}
