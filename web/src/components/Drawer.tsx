import { useId } from 'react'
import type { ReactNode } from 'react'
import { IconButton } from './IconButton'
import { IconX } from './icons'
import { useBackdropClose, useModalDialog } from './useModal'
import './Drawer.css'

export type DrawerProps = {
  open: boolean
  onClose: () => void
  title: ReactNode
  subtitle?: ReactNode
  children?: ReactNode
  /** 아래에 고정하는 영역 */
  footer?: ReactNode
  /** 머리줄에서 닫기 버튼 앞에 놓는 동작(예: 해결 처리 버튼) */
  headerActions?: ReactNode
  /** true 면 Esc·배경 클릭·닫기 버튼으로 닫지 않는다 */
  busy?: boolean
  className?: string
}

export function Drawer({
  open,
  onClose,
  title,
  subtitle,
  children,
  footer,
  headerActions,
  busy = false,
  className,
}: DrawerProps) {
  const titleId = useId()
  const subtitleId = useId()
  const ref = useModalDialog(open, '.sds-drawer__scope')
  const backdrop = useBackdropClose(!busy, onClose)
  const classes = ['sds-drawer', className ?? ''].filter(Boolean).join(' ')
  return (
    <dialog
      ref={ref}
      className={classes}
      aria-labelledby={titleId}
      aria-describedby={subtitle ? subtitleId : undefined}
      onCancel={(event) => {
        event.preventDefault()
        if (!busy) onClose()
      }}
      {...backdrop}
    >
      {open ? (
        <div className="sds-drawer__surface">
          <header className="sds-drawer__header">
            <div className="sds-drawer__titles">
              <h2 id={titleId} className="sds-drawer__title">
                {title}
              </h2>
              {subtitle ? (
                <p id={subtitleId} className="sds-drawer__subtitle">
                  {subtitle}
                </p>
              ) : null}
            </div>
            {headerActions}
            <IconButton label="닫기" icon={<IconX />} disabled={busy} onClick={onClose} />
          </header>
          <div className="sds-drawer__scope">
            <div className="sds-drawer__body">{children}</div>
            {footer ? <div className="sds-drawer__footer">{footer}</div> : null}
          </div>
        </div>
      ) : null}
    </dialog>
  )
}
