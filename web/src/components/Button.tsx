import { forwardRef } from 'react'
import type { ButtonHTMLAttributes, ReactNode } from 'react'
import './Button.css'

export type ButtonProps = ButtonHTMLAttributes<HTMLButtonElement> & {
  variant?: 'primary' | 'neutral' | 'subtle'
  size?: 'small' | 'medium'
  iconStart?: ReactNode
  iconEnd?: ReactNode
  fullWidth?: boolean
}

export const Button = forwardRef<HTMLButtonElement, ButtonProps>(function Button(
  {
    variant = 'primary',
    size = 'medium',
    iconStart,
    iconEnd,
    fullWidth = false,
    type = 'button',
    className,
    children,
    ...rest
  },
  ref,
) {
  const classes = [
    'sds-button',
    `sds-button--${variant}`,
    `sds-button--${size}`,
    fullWidth ? 'sds-button--full' : '',
    className ?? '',
  ]
    .filter(Boolean)
    .join(' ')
  return (
    <button ref={ref} type={type} className={classes} {...rest}>
      {iconStart}
      {children}
      {iconEnd}
    </button>
  )
})
