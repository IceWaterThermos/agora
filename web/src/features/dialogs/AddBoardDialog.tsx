import { useId, useRef, useState } from 'react'
import type { FormEvent } from 'react'
import { api, errorMessage } from '../../api'
import type { AddBoardResponse, BoardSummary, FileResult } from '../../api'
import { Button, CheckboxField, Dialog, IconFolder, InputField, RadioGroup } from '../../components'
import { FileResultList } from './ResultList'
import { FolderBrowser } from './FolderBrowser'
import { useOpenReset } from './useOpenReset'
import './dialogs.css'

type Props = {
  open: boolean
  onClose: () => void
  onAdded: (board: BoardSummary) => void
}

type Mode = 'init' | 'register'

export function AddBoardDialog({ open, onClose, onAdded }: Props) {
  const [mode, setMode] = useState<Mode>('init')
  const [path, setPath] = useState('')
  const [agentFiles, setAgentFiles] = useState(false)
  const [force, setForce] = useState(false)
  const [browsing, setBrowsing] = useState(false)
  const [pickedHasAgora, setPickedHasAgora] = useState<boolean | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [result, setResult] = useState<AddBoardResponse | null>(null)
  const pathRef = useRef<HTMLInputElement>(null)
  const formId = useId()
  const browserId = useId()

  useOpenReset(open, () => {
    setMode('init')
    setPath('')
    setAgentFiles(false)
    setForce(false)
    setBrowsing(false)
    setPickedHasAgora(null)
    setBusy(false)
    setError('')
    setResult(null)
  })

  const trimmed = path.trim()
  const isInit = mode === 'init'

  const submit = async (event?: FormEvent) => {
    event?.preventDefault()
    if (busy || trimmed === '') return
    setBusy(true)
    setError('')
    try {
      const res = await api.addBoard({
        path: trimmed,
        mode,
        agentFiles: isInit && agentFiles,
        force: isInit && force,
      })
      onAdded(res.board)
      setResult(res)
    } catch (err) {
      setError(errorMessage(err))
    } finally {
      setBusy(false)
    }
  }

  if (result) {
    const { report } = result
    const items: FileResult[] = [{ name: 'PROTOCOL.md', state: report.protocol }, ...report.agentFiles]
    const headline =
      mode === 'register'
        ? '게시판을 등록했습니다.'
        : report.created
          ? '게시판을 만들었습니다.'
          : '이미 있던 게시판을 목록에 등록했습니다.'
    return (
      <Dialog
        open={open}
        onClose={onClose}
        title="게시판 추가"
        description={headline}
        width={600}
        footer={
          <Button variant="primary" onClick={onClose}>
            닫기
          </Button>
        }
      >
        <p className="dlg-path mono" title={result.board.path}>
          {result.board.path}
        </p>
        <section className="dlg-section">
          <h3 className="dlg-section__label">처리 결과</h3>
          <FileResultList items={items} label="처리 결과" />
        </section>
      </Dialog>
    )
  }

  return (
    <Dialog
      open={open}
      onClose={onClose}
      title="게시판 추가"
      description="프로젝트 폴더에 agora 게시판을 만들거나, 이미 있는 게시판을 목록에 등록합니다."
      width={600}
      busy={busy}
      initialFocusRef={pathRef}
      footer={
        <>
          <Button variant="neutral" onClick={onClose} disabled={busy}>
            취소
          </Button>
          <Button type="submit" form={formId} variant="primary" disabled={busy || trimmed === ''}>
            {busy ? '처리 중…' : isInit ? '만들기' : '등록'}
          </Button>
        </>
      }
    >
      <form id={formId} className="dlg-form" onSubmit={(event) => void submit(event)}>
        <RadioGroup
          legend="추가 방식"
          hideLegend
          name={`${formId}-mode`}
          value={mode}
          onChange={(value) => setMode(value as Mode)}
          className="dlg-mode"
          options={[
            { value: 'init', label: '새로 만들기 (init)' },
            { value: 'register', label: '기존 게시판 등록' },
          ]}
        />

        <InputField
          ref={pathRef}
          label="경로"
          mono
          value={path}
          placeholder="예: C:\project\my-app"
          autoComplete="off"
          spellCheck={false}
          onChange={(event) => {
            setPath(event.target.value)
            setPickedHasAgora(null)
          }}
          endSlot={
            <Button
              variant="neutral"
              iconStart={<IconFolder size={16} />}
              aria-expanded={browsing}
              aria-controls={browserId}
              onClick={() => setBrowsing((v) => !v)}
            >
              찾아보기
            </Button>
          }
        />

        {browsing ? (
          <div id={browserId}>
            <FolderBrowser
              initialPath={trimmed}
              value={path}
              onPick={(picked, hasAgora) => {
                setPath(picked)
                setPickedHasAgora(hasAgora)
              }}
            />
          </div>
        ) : null}

        {mode === 'register' && pickedHasAgora === false ? (
          <p className="dlg-warning" role="status">
            선택한 폴더에 .agora 가 보이지 않습니다. 새 게시판은 &quot;새로 만들기 (init)&quot;로 만드세요.
          </p>
        ) : null}

        <div className="dlg-options">
          <CheckboxField
            label="지침 파일에 안내 블록 넣기 (--agent-files)"
            description="CLAUDE.md · AGENTS.md · GEMINI.md"
            checked={isInit && agentFiles}
            disabled={!isInit}
            onChange={setAgentFiles}
          />
          <CheckboxField
            label="PROTOCOL.md를 최신으로 덮어쓰기 (--force)"
            checked={isInit && force}
            disabled={!isInit}
            onChange={setForce}
          />
        </div>

        {error ? (
          <p className="dlg-error" role="alert">
            {error}
          </p>
        ) : null}
      </form>
    </Dialog>
  )
}
