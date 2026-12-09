import type { ReactNode } from 'react'
import { IconX } from './icons'
import './Tag.css'

export type TagProps = {
  scheme?: 'brand' | 'neutral' | 'positive' | 'danger' | 'warning'
  /** secondary: 연한 배경, primary: 진한 배경 */
  variant?: 'primary' | 'secondary'
  children: ReactNode
  icon?: ReactNode
  onRemove?: () => void
  removeLabel?: string
  title?: string
  className?: string
}

export function Tag({
  scheme = 'neutral',
  variant = 'secondary',
  children,
  icon,
  onRemove,
  removeLabel = '제거',
  title,
  className,
}: TagProps) {
  const classes = ['sds-tag', `sds-tag--${scheme}-${variant}`, className ?? ''].filter(Boolean).join(' ')
  return (
    <span className={classes} title={title}>
      {icon}
      <span className="sds-tag__label">{children}</span>
      {onRemove ? (
        <button type="button" className="sds-tag__remove" aria-label={removeLabel} onClick={onRemove}>
          <IconX size={16} />
        </button>
      ) : null}
    </span>
  )
}
