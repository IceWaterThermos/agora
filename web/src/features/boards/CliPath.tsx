import { useEffect, useRef, useState } from 'react'
import { Button } from '../../components'
import './boards.css'

type CopyState = 'idle' | 'done' | 'failed'

const FEEDBACK_MS = 2000

/** 사이드바의 "AI 세션용 CLI" 영역. AI 세션이 터미널에서 부를 agora.exe 의 전체 경로를 보여 주고 복사할 수 있게 한다. */
export function CliPath({ path }: { path: string | null }) {
  const [state, setState] = useState<CopyState>('idle')
  const timer = useRef<number | undefined>(undefined)

  useEffect(() => () => window.clearTimeout(timer.current), [])

  const copy = async (text: string) => {
    let next: CopyState = 'done'
    try {
      await navigator.clipboard.writeText(text)
    } catch {
      next = 'failed'
    }
    setState(next)
    window.clearTimeout(timer.current)
    timer.current = window.setTimeout(() => setState('idle'), FEEDBACK_MS)
  }

  return (
    <section className="cli-path" aria-label="AI 세션용 CLI">
      <p className="cli-path__title">AI 세션용 CLI</p>
      {path ? (
        <div className="cli-path__row">
          <span className="cli-path__value mono" title={path}>
            {path}
          </span>
          <Button variant="neutral" size="small" onClick={() => void copy(path)}>
            복사
          </Button>
        </div>
      ) : (
        <p className="cli-path__missing">CLI를 찾지 못했습니다(agora.exe를 앱과 같은 폴더에 두세요)</p>
      )}
      <p
        className={`cli-path__status${state === 'failed' ? ' cli-path__status--failed' : ''}`}
        role="status"
      >
        {state === 'done' ? '복사했습니다' : state === 'failed' ? '복사하지 못했습니다' : ''}
      </p>
    </section>
  )
}
