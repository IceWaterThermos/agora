import { useCallback, useEffect, useId, useRef, useState } from 'react'
import type { KeyboardEvent } from 'react'
import { api, errorMessage } from '../../api'
import type { FsListing } from '../../api'
import { Button, IconArrowUp, IconFolder, Tag } from '../../components'

type Props = {
  /** 처음 열 때 목록을 불러올 경로. 비면 루트 목록 */
  initialPath: string
  /** 지금 경로 입력에 들어 있는 값(선택 표시에 쓴다) */
  value: string
  /** 폴더를 골랐을 때(클릭·들어가기). hasAgora 를 모르면 null */
  onPick: (path: string, hasAgora: boolean | null) => void
}

function sameDir(a: string, b: string): boolean {
  const norm = (s: string) => s.replace(/[\\/]+$/, '').toLowerCase()
  return a !== '' && norm(a) === norm(b)
}

/** `api.fs` 결과로 폴더를 탐색하는 목록. 한 번 클릭하면 경로 입력에 채우고, 더블클릭·Enter 로 들어간다. */
export function FolderBrowser({ initialPath, value, onPick }: Props) {
  const [start] = useState(initialPath)
  const [listing, setListing] = useState<FsListing | null>(null)
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState('')
  const [active, setActive] = useState(0)
  const requestId = useRef(0)
  const listRef = useRef<HTMLDivElement>(null)
  const baseId = useId()

  const load = useCallback(async (path: string) => {
    const id = ++requestId.current
    setLoading(true)
    setError('')
    try {
      const next = await api.fs(path)
      if (id !== requestId.current) return
      setListing(next)
      setActive(0)
    } catch (err) {
      if (id !== requestId.current) return
      setError(errorMessage(err))
    } finally {
      if (id === requestId.current) setLoading(false)
    }
  }, [])

  useEffect(() => {
    void load(start)
    return () => {
      requestId.current += 1
    }
  }, [load, start])

  const entries = listing?.entries ?? []
  const roots = listing?.roots ?? []
  const atRoots = listing !== null && listing.path === ''
  const canUp = listing !== null && !atRoots

  useEffect(() => {
    const el = listRef.current?.querySelector<HTMLElement>(`[id="${baseId}-${active}"]`)
    el?.scrollIntoView?.({ block: 'nearest' })
  }, [active, baseId, listing])

  const enter = (index: number) => {
    const entry = entries[index]
    if (!entry) return
    onPick(entry.path, entry.hasAgora)
    void load(entry.path)
  }
  const pick = (index: number) => {
    const entry = entries[index]
    if (entry) onPick(entry.path, entry.hasAgora)
  }
  const goUp = () => {
    if (listing && canUp) void load(listing.parent)
  }

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const last = entries.length - 1
    switch (event.key) {
      case 'ArrowDown':
        event.preventDefault()
        setActive((i) => Math.min(i + 1, Math.max(last, 0)))
        break
      case 'ArrowUp':
        event.preventDefault()
        setActive((i) => Math.max(i - 1, 0))
        break
      case 'Home':
        event.preventDefault()
        setActive(0)
        break
      case 'End':
        event.preventDefault()
        setActive(Math.max(last, 0))
        break
      case 'Enter':
      case 'ArrowRight':
        event.preventDefault()
        enter(active)
        break
      case ' ':
        event.preventDefault()
        pick(active)
        break
      case 'ArrowLeft':
      case 'Backspace':
        event.preventDefault()
        goUp()
        break
    }
  }

  return (
    <div className="dlg-fb">
      <div className="dlg-fb__bar">
        <Button
          variant="subtle"
          size="small"
          iconStart={<IconArrowUp size={16} />}
          disabled={!canUp || loading}
          onClick={goUp}
        >
          상위 폴더
        </Button>
        <span className="dlg-fb__path mono" title={listing?.path || undefined}>
          {listing ? (atRoots ? '드라이브·홈' : listing.path) : ''}
        </span>
        <Button
          variant="subtle"
          size="small"
          disabled={!canUp || loading}
          onClick={() => listing && onPick(listing.path, null)}
        >
          이 폴더 선택
        </Button>
      </div>

      {roots.length > 0 ? (
        <div className="dlg-fb__roots" role="group" aria-label="드라이브와 홈">
          {roots.map((root) => (
            <Button
              key={root.path}
              variant="subtle"
              size="small"
              iconStart={<IconFolder size={16} />}
              disabled={loading}
              onClick={() => void load(root.path)}
              title={root.path}
            >
              {root.name}
            </Button>
          ))}
        </div>
      ) : null}

      {error ? (
        <div className="dlg-fb__state">
          <p className="dlg-error" role="alert">
            {error}
          </p>
          <div className="dlg-fb__actions">
            <Button variant="neutral" size="small" onClick={() => void load(listing?.path ?? start)}>
              다시 시도
            </Button>
            <Button variant="neutral" size="small" onClick={() => void load('')}>
              루트 목록 보기
            </Button>
          </div>
        </div>
      ) : loading && !listing ? (
        <p className="dlg-fb__state dlg-muted" role="status">
          불러오는 중…
        </p>
      ) : entries.length === 0 ? (
        <p className="dlg-fb__state dlg-muted" role="status">
          {atRoots ? '위의 드라이브나 홈을 고르세요.' : '하위 폴더가 없습니다.'}
        </p>
      ) : (
        <div
          ref={listRef}
          className="dlg-fb__list"
          role="listbox"
          tabIndex={0}
          aria-label="하위 폴더"
          aria-busy={loading}
          aria-activedescendant={`${baseId}-${active}`}
          onKeyDown={onKeyDown}
        >
          {entries.map((entry, index) => {
            const selected = sameDir(value, entry.path)
            const classes = [
              'dlg-fb__row',
              selected ? 'dlg-fb__row--selected' : '',
              index === active ? 'dlg-fb__row--active' : '',
            ]
              .filter(Boolean)
              .join(' ')
            return (
              <div
                key={entry.path}
                id={`${baseId}-${index}`}
                role="option"
                aria-selected={selected}
                className={classes}
                onClick={() => {
                  setActive(index)
                  pick(index)
                }}
                onDoubleClick={() => enter(index)}
              >
                <IconFolder size={16} className="dlg-fb__icon" />
                <span className="dlg-fb__name">{entry.name}</span>
                {entry.hasAgora ? <Tag scheme="neutral">agora</Tag> : null}
              </div>
            )
          })}
        </div>
      )}
    </div>
  )
}
