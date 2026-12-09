import { useEffect, useId, useState } from 'react'
import type { FormEvent } from 'react'
import { api, errorMessage } from '../../api'
import type { AgentFilesMode, BoardSummary, UpgradePlan, UpgradeReport } from '../../api'
import { Button, CheckboxField, Dialog, RadioGroup, Tag } from '../../components'
import { CheckList, FileResultList } from './ResultList'
import { useOpenReset } from './useOpenReset'
import './dialogs.css'

type Props = {
  open: boolean
  onClose: () => void
  board: BoardSummary
  onDone: (report: UpgradeReport) => void
}

type PlanState = 'loading' | 'ready' | 'error'

function FormatRow({ from, to, latest }: { from: number; to: number; latest: boolean }) {
  return (
    <div className="dlg-format">
      <span className="dlg-format__label">현재 형식</span>
      <Tag scheme={from === to ? 'neutral' : 'warning'} variant="primary">
        형식 {from}
      </Tag>
      <span className="dlg-format__arrow" aria-label="에서">
        →
      </span>
      <Tag scheme="positive" variant="primary">
        형식 {to}
        {latest ? ' (최신)' : ''}
      </Tag>
    </div>
  )
}

export function UpgradeDialog({ open, onClose, board, onDone }: Props) {
  const [plan, setPlan] = useState<UpgradePlan | null>(null)
  const [planState, setPlanState] = useState<PlanState>('loading')
  const [planError, setPlanError] = useState('')
  const [reloadKey, setReloadKey] = useState(0)
  const [agentFiles, setAgentFiles] = useState<AgentFilesMode>('existing')
  const [notice, setNotice] = useState(true)
  const [rekey, setRekey] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [report, setReport] = useState<UpgradeReport | null>(null)
  const formId = useId()

  useOpenReset(open, () => {
    setPlan(null)
    setPlanState('loading')
    setPlanError('')
    setAgentFiles('existing')
    setNotice(true)
    setRekey(false)
    setBusy(false)
    setError('')
    setReport(null)
  })

  const boardId = board.id
  useEffect(() => {
    if (!open) return
    let cancelled = false
    api
      .upgradePlan(boardId, agentFiles)
      .then((next) => {
        if (cancelled) return
        setPlan(next)
        setPlanState('ready')
      })
      .catch((err: unknown) => {
        if (cancelled) return
        setPlanError(errorMessage(err))
        setPlanState('error')
      })
    return () => {
      cancelled = true
    }
  }, [open, boardId, agentFiles, reloadKey])

  const retryPlan = () => {
    setPlanState('loading')
    setPlanError('')
    setReloadKey((k) => k + 1)
  }

  const submit = async (event?: FormEvent) => {
    event?.preventDefault()
    if (busy || planState !== 'ready') return
    setBusy(true)
    setError('')
    try {
      const res = await api.upgrade(boardId, {
        agentFiles,
        notice,
        rekey: board.keyMismatch ? rekey : false,
      })
      onDone(res)
      setReport(res)
    } catch (err) {
      setError(errorMessage(err))
    } finally {
      setBusy(false)
    }
  }

  if (report) {
    return (
      <Dialog
        open={open}
        onClose={onClose}
        title="게시판 패치"
        description={`${board.name} 게시판을 패치했습니다.`}
        width={560}
        footer={
          <Button variant="primary" onClick={onClose}>
            닫기
          </Button>
        }
      >
        <FormatRow from={report.fromFormat} to={report.toFormat} latest />
        {report.steps.length > 0 ? (
          <section className="dlg-section">
            <h3 className="dlg-section__label">처리 내용</h3>
            <CheckList items={report.steps} label="처리 내용" />
          </section>
        ) : null}
        {report.agentFiles.length > 0 ? (
          <section className="dlg-section">
            <h3 className="dlg-section__label">지침 파일</h3>
            <FileResultList items={report.agentFiles} label="지침 파일 처리 결과" />
          </section>
        ) : null}
        {report.backup ? (
          <section className="dlg-section">
            <h3 className="dlg-section__label">백업 위치</h3>
            <p className="dlg-path mono">{report.backup}</p>
          </section>
        ) : null}
        {report.noticeId !== undefined && report.noticeId > 0 ? (
          <p className="dlg-note" role="status">
            공지 #{report.noticeId}을 올렸습니다.
          </p>
        ) : null}
      </Dialog>
    )
  }

  return (
    <Dialog
      open={open}
      onClose={onClose}
      title="게시판 패치"
      description={`${board.name} 게시판을 최신 형식으로 갱신합니다.`}
      width={560}
      busy={busy}
      footer={
        <>
          <Button variant="neutral" onClick={onClose} disabled={busy}>
            취소
          </Button>
          <Button type="submit" form={formId} variant="primary" disabled={busy || planState !== 'ready'}>
            {busy ? '패치 중…' : '패치 실행'}
          </Button>
        </>
      }
    >
      <form id={formId} className="dlg-form" onSubmit={(event) => void submit(event)}>
        {planState === 'loading' ? (
          <p className="dlg-muted" role="status">
            패치 내용을 불러오는 중…
          </p>
        ) : null}

        {planState === 'error' ? (
          <div className="dlg-retry">
            <p className="dlg-error" role="alert">
              {planError}
            </p>
            <Button variant="neutral" size="small" onClick={retryPlan}>
              다시 시도
            </Button>
          </div>
        ) : null}

        {plan ? (
          <>
            <FormatRow from={plan.fromFormat} to={plan.toFormat} latest={plan.toFormat === board.latestFormat} />
            {/* 키만 다른 게시판은 upToDate 이면서 actions 에 키 교체 안내가 들어 있다 */}
            {plan.upToDate && !board.keyMismatch ? (
              <p className="dlg-note" role="status">
                이미 최신 형식입니다.
              </p>
            ) : null}
            <section className="dlg-section">
              <h3 className="dlg-section__label">할 일 (미리보기)</h3>
              {plan.actions.length > 0 ? (
                <CheckList items={plan.actions} label="패치 할 일" />
              ) : (
                <p className="dlg-muted">바꿀 내용이 없습니다.</p>
              )}
            </section>
          </>
        ) : null}

        <RadioGroup
          legend="지침 파일 처리"
          name={`${formId}-agent-files`}
          value={agentFiles}
          onChange={(value) => {
            // 지침 파일 모드가 바뀌면 미리보기를 다시 읽는다(effect 가 agentFiles 를 보고 재조회한다).
            // 이전 모드의 할 일 목록이 새 모드의 것처럼 보이지 않도록 먼저 비운다.
            if (value === agentFiles) return
            setAgentFiles(value as AgentFilesMode)
            setPlan(null)
            setPlanState('loading')
            setPlanError('')
          }}
          options={[
            { value: 'existing', label: '블록이 있는 파일만 갱신 (기본)' },
            { value: 'all', label: '세 파일 모두 갱신 (--agent-files)' },
            { value: 'none', label: '건드리지 않음' },
          ]}
        />

        <div className="dlg-options">
          <CheckboxField label="모든 방에 갱신 공지 올리기" checked={notice} onChange={setNotice} />
          {board.keyMismatch ? (
            <CheckboxField
              label="서명 키를 이 PC의 키로 바꾸기"
              description="이전에 보낸 사용자 지시는 서명 확인 실패로 표시됩니다"
              checked={rekey}
              onChange={setRekey}
            />
          ) : null}
        </div>

        <p className="dlg-callout">기존 PROTOCOL.md는 .agora/backup/에 보관됩니다</p>

        {error ? (
          <p className="dlg-error" role="alert">
            {error}
          </p>
        ) : null}
      </form>
    </Dialog>
  )
}
