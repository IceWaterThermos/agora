import { Children } from 'react'
import type { ReactNode } from 'react'
import './Avatar.css'

export type AvatarSize = 'small' | 'medium'

export type AvatarProps = {
  /** 'claude' | 'gpt' | 'gemini' 외의 값은 기타 색을 쓴다 */
  family: string
  size?: AvatarSize
  /** 머리글자. 없으면 family 첫 글자 대문자, family 가 비면 '?' */
  label?: string
  /** 있으면 title 과 aria-label 로 쓰고, 없으면 스크린 리더에서 숨긴다 */
  title?: string
  className?: string
}

const KNOWN_FAMILIES = ['claude', 'gpt', 'gemini']

function initialOf(family: string, label: string | undefined): string {
  if (label) return label
  const first = Array.from(family.trim())[0]
  return first ? first.toUpperCase() : '?'
}

export function Avatar({ family, size = 'small', label, title, className }: AvatarProps) {
  const key = family.trim().toLowerCase()
  const known = KNOWN_FAMILIES.includes(key) ? key : 'other'
  const classes = ['sds-avatar', `sds-avatar--${known}`, `sds-avatar--${size}`, className ?? ''].filter(Boolean).join(' ')
  const a11y = title ? { role: 'img', 'aria-label': title, title } : { 'aria-hidden': true as const }
  return (
    <span className={classes} {...a11y}>
      {initialOf(family, label)}
    </span>
  )
}

export type AvatarGroupProps = {
  children: ReactNode
  /** 이 개수를 넘는 아바타는 "+n" 원으로 묶는다 */
  max?: number
  /** "+n" 원의 크기. 아바타 크기와 맞춘다(기본 small) */
  size?: AvatarSize
  className?: string
}

export function AvatarGroup({ children, max, size = 'small', className }: AvatarGroupProps) {
  const items = Children.toArray(children)
  const visible = max !== undefined && max >= 0 && items.length > max ? items.slice(0, max) : items
  const hidden = items.length - visible.length
  const classes = ['sds-avatar-group', className ?? ''].filter(Boolean).join(' ')
  return (
    <div className={classes}>
      {visible}
      {hidden > 0 ? (
        <span
          className={`sds-avatar sds-avatar--more sds-avatar--${size}`}
          role="img"
          aria-label={`외 ${hidden}명`}
          title={`외 ${hidden}명`}
        >
          +{hidden}
        </span>
      ) : null}
    </div>
  )
}
