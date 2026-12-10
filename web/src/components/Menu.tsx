import { useEffect, useId, useRef, useState } from 'react'
import type { KeyboardEvent, ReactNode } from 'react'
import { Button } from './Button'
import { IconButton } from './IconButton'
import { IconCheck, IconChevronDown } from './icons'
import './Menu.css'

export type MenuItem = {
  key: string
  label: ReactNode
  description?: ReactNode
  onSelect?: () => void
  /** 지정하면 role=menuitemcheckbox 로 두고 체크 표시를 그린다 */
  checked?: boolean
  danger?: boolean
  disabled?: boolean
  /** 선택한 뒤에도 메뉴를 열어 둔다(여러 개 선택용) */
  keepOpen?: boolean
  separatorBefore?: boolean
}

export type MenuProps = {
  items: MenuItem[]
  /** 트리거 버튼의 aria-label */
  triggerLabel: string
  /** 트리거 안에 보이는 내용 */
  trigger: ReactNode
  /** select 모양 트리거의 툴팁. 칸이 좁아 값이 잘릴 때 전체 값을 보여 준다. */
  triggerTitle?: string
  /** icon: 정사각 subtle 아이콘 버튼, select: 선택 필드 모양(폭 100%), button: 작은 Neutral 버튼 */
  appearance?: 'icon' | 'select' | 'button'
  align?: 'start' | 'end'
  placement?: 'bottom' | 'top'
  disabled?: boolean
  className?: string
  menuClassName?: string
  /** 목록 위 안내 줄 */
  header?: ReactNode
}

type Where = 'first' | 'last'

export function Menu({
  items,
  triggerLabel,
  trigger,
  triggerTitle,
  appearance = 'icon',
  align = 'end',
  placement = 'bottom',
  disabled = false,
  className,
  menuClassName,
  header,
}: MenuProps) {
  const [open, setOpen] = useState(false)
  const rootRef = useRef<HTMLDivElement>(null)
  const triggerRef = useRef<HTMLButtonElement>(null)
  const itemRefs = useRef<(HTMLButtonElement | null)[]>([])
  const pendingFocus = useRef<Where>('first')
  const [activeIndex, setActiveIndex] = useState(-1)
  const triggerId = useId()
  const menuId = useId()

  const enabledIndexes = items.flatMap((item, index) => (item.disabled ? [] : [index]))
  const hasCheckItems = items.some((item) => item.checked !== undefined)

  function openMenu(where: Where) {
    if (disabled) return
    pendingFocus.current = where
    setOpen(true)
  }

  function closeMenu(returnFocus: boolean) {
    setOpen(false)
    setActiveIndex(-1)
    if (returnFocus) triggerRef.current?.focus()
  }

  function focusItem(index: number | undefined) {
    if (index === undefined) return
    setActiveIndex(index)
    itemRefs.current[index]?.focus()
  }

  // 열릴 때 첫(또는 마지막) 항목으로 포커스를 옮긴다.
  useEffect(() => {
    if (!open) return
    const first = enabledIndexes[0]
    const last = enabledIndexes[enabledIndexes.length - 1]
    focusItem(pendingFocus.current === 'last' ? last : first)
    // 열리는 순간에만 실행한다.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open])

  // 바깥을 누르면 닫는다(포커스는 누른 곳에 둔다).
  useEffect(() => {
    if (!open) return
    function onPointerDown(event: PointerEvent) {
      if (rootRef.current && event.target instanceof Node && !rootRef.current.contains(event.target)) {
        closeMenu(false)
      }
    }
    document.addEventListener('pointerdown', onPointerDown)
    return () => document.removeEventListener('pointerdown', onPointerDown)
    // closeMenu 는 setState 와 ref 만 쓰므로 다시 등록하지 않는다.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open])

  function onTriggerClick() {
    if (open) closeMenu(false)
    else openMenu('first')
  }

  function onTriggerKeyDown(event: KeyboardEvent<HTMLButtonElement>) {
    if (event.key === 'ArrowDown') {
      event.preventDefault()
      if (open) focusItem(enabledIndexes[0])
      else openMenu('first')
    } else if (event.key === 'ArrowUp') {
      event.preventDefault()
      if (open) focusItem(enabledIndexes[enabledIndexes.length - 1])
      else openMenu('last')
    } else if (event.key === 'Escape' && open) {
      event.preventDefault()
      event.stopPropagation()
      closeMenu(true)
    }
  }

  function onListKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    const current = enabledIndexes.indexOf(activeIndex)
    switch (event.key) {
      case 'ArrowDown':
        event.preventDefault()
        focusItem(enabledIndexes[(current + 1) % enabledIndexes.length])
        break
      case 'ArrowUp':
        event.preventDefault()
        focusItem(enabledIndexes[(current <= 0 ? enabledIndexes.length : current) - 1])
        break
      case 'Home':
        event.preventDefault()
        focusItem(enabledIndexes[0])
        break
      case 'End':
        event.preventDefault()
        focusItem(enabledIndexes[enabledIndexes.length - 1])
        break
      case 'Escape':
        // 대화상자 안에서 열었을 때 대화상자까지 닫히지 않도록 막는다.
        event.preventDefault()
        event.stopPropagation()
        closeMenu(true)
        break
      case 'Tab':
        closeMenu(false)
        break
    }
  }

  function selectItem(item: MenuItem) {
    if (item.disabled) return
    item.onSelect?.()
    if (!item.keepOpen) closeMenu(true)
  }

  const triggerAria = {
    id: triggerId,
    'aria-haspopup': 'menu' as const,
    'aria-expanded': open,
    'aria-controls': open ? menuId : undefined,
    disabled,
    onClick: onTriggerClick,
    onKeyDown: onTriggerKeyDown,
  }

  let triggerNode: ReactNode
  if (appearance === 'icon') {
    triggerNode = <IconButton ref={triggerRef} label={triggerLabel} icon={trigger} {...triggerAria} />
  } else if (appearance === 'button') {
    triggerNode = (
      <Button ref={triggerRef} variant="neutral" size="small" aria-label={triggerLabel} {...triggerAria}>
        {trigger}
      </Button>
    )
  } else {
    triggerNode = (
      <button
        ref={triggerRef}
        type="button"
        className="sds-menu__select"
        aria-label={triggerLabel}
        title={triggerTitle}
        {...triggerAria}
      >
        <span className="sds-menu__select-text">{trigger}</span>
        <IconChevronDown />
      </button>
    )
  }

  const rootClasses = ['sds-menu', `sds-menu--${appearance}`, className ?? ''].filter(Boolean).join(' ')
  const popupClasses = [
    'sds-menu__popup',
    `sds-menu__popup--${align}`,
    `sds-menu__popup--${placement}`,
    menuClassName ?? '',
  ]
    .filter(Boolean)
    .join(' ')

  return (
    <div ref={rootRef} className={rootClasses}>
      {triggerNode}
      {open ? (
        <div className={popupClasses}>
          {header ? <div className="sds-menu__header">{header}</div> : null}
          <div id={menuId} role="menu" aria-labelledby={triggerId} className="sds-menu__list" onKeyDown={onListKeyDown}>
            {items.map((item, index) => {
              const isCheck = item.checked !== undefined
              const itemClasses = ['sds-menu__item', item.danger ? 'sds-menu__item--danger' : ''].filter(Boolean).join(' ')
              return (
                <div key={item.key} role="none" className="sds-menu__row">
                  {item.separatorBefore ? <div role="separator" className="sds-menu__separator" /> : null}
                  <button
                    ref={(node) => {
                      itemRefs.current[index] = node
                    }}
                    type="button"
                    role={isCheck ? 'menuitemcheckbox' : 'menuitem'}
                    aria-checked={isCheck ? item.checked : undefined}
                    tabIndex={index === activeIndex ? 0 : -1}
                    disabled={item.disabled}
                    className={itemClasses}
                    onClick={() => selectItem(item)}
                    onFocus={() => setActiveIndex(index)}
                  >
                    {hasCheckItems ? (
                      <span className="sds-menu__check" aria-hidden="true">
                        {item.checked ? <IconCheck /> : null}
                      </span>
                    ) : null}
                    <span className="sds-menu__text">
                      <span className="sds-menu__label">{item.label}</span>
                      {item.description ? <span className="sds-menu__description">{item.description}</span> : null}
                    </span>
                  </button>
                </div>
              )
            })}
          </div>
        </div>
      ) : null}
    </div>
  )
}
