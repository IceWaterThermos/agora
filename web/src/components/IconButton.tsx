import { forwardRef } from 'react'
import type { ButtonHTMLAttributes, ReactNode } from 'react'
import './IconButton.css'

export type IconButtonProps = Omit<ButtonHTMLAttributes<HTMLButtonElement>, 'children'> & {
  /** aria-label 과 title 로 쓰는 동작 이름 */
  label: string
  icon: ReactNode
  variant?: 'subtle' | 'neutral' | 'primary'
  /** small=36(Figma 더보기·닫기 버튼), medium=40 */
  size?: 'small' | 'medium'
}

export const IconButton = forwardRef<HTMLButtonElement, IconButtonProps>(function IconButton(
  { label, icon, variant = 'subtle', size = 'small', type = 'button', className, ...rest },
  ref,
) {
  const classes = ['sds-icon-button', `sds-icon-button--${variant}`, `sds-icon-button--${size}`, className ?? '']
    .filter(Boolean)
    .join(' ')
  return (
    <button ref={ref} type={type} className={classes} aria-label={label} title={label} {...rest}>
      {icon}
    </button>
  )
})
