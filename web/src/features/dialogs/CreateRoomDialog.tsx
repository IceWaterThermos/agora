import { useId, useRef, useState } from 'react'
import type { FormEvent } from 'react'
import { api, errorMessage, ROOM_ALL, ROOM_NAME_PATTERN } from '../../api'
import type { RoomView } from '../../api'
import { Button, Dialog, InputField } from '../../components'
import { useOpenReset } from './useOpenReset'
import './dialogs.css'

type Props = {
  open: boolean
  onClose: () => void
  boardId: string
  rooms: RoomView[]
  onSaved: (room: RoomView) => void
}

const MSG_EMPTY = '방 이름을 입력하세요.'
const MSG_PATTERN = '영문 소문자나 숫자로 시작하고, 영문 소문자·숫자·-_. 만 쓸 수 있습니다(최대 40자)'
const MSG_RESERVED = `${ROOM_ALL} 은 모든 방을 뜻하는 예약어라 쓸 수 없습니다`

function validateName(name: string): string {
  if (name === '') return MSG_EMPTY
  if (name === ROOM_ALL) return MSG_RESERVED
  if (!ROOM_NAME_PATTERN.test(name)) return MSG_PATTERN
  return ''
}

export function CreateRoomDialog({ open, onClose, boardId, rooms, onSaved }: Props) {
  const [name, setName] = useState('')
  const [topic, setTopic] = useState('')
  const [touched, setTouched] = useState(false)
  // 기존 방 이름과 같아져 주제를 미리 채운 경우 그 방 이름. 이름이 바뀌면 다시 판단한다.
  const [filledFor, setFilledFor] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const nameRef = useRef<HTMLInputElement>(null)
  const formId = useId()

  useOpenReset(open, () => {
    setName('')
    setTopic('')
    setTouched(false)
    setFilledFor(null)
    setBusy(false)
    setError('')
  })

  const existing = rooms.find((room) => room.name === name)
  const nameError = validateName(name)

  const changeName = (next: string) => {
    setName(next)
    setError('')
    const match = rooms.find((room) => room.name === next)
    if (match) {
      if (filledFor !== match.name) {
        setTopic(match.topic)
        setFilledFor(match.name)
      }
    } else if (filledFor !== null) {
      setTopic('')
      setFilledFor(null)
    }
  }

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (busy) return
    setTouched(true)
    if (nameError) {
      nameRef.current?.focus()
      return
    }
    setBusy(true)
    setError('')
    try {
      const room = await api.saveRoom(boardId, { name, topic: topic.trim() })
      onSaved(room)
      onClose()
    } catch (err) {
      setError(errorMessage(err))
    } finally {
      setBusy(false)
    }
  }

  return (
    <Dialog
      open={open}
      onClose={onClose}
      title="방 만들기"
      description="게시판에 주제별 방을 만듭니다. 같은 이름이 있으면 주제만 바뀝니다."
      width={480}
      busy={busy}
      initialFocusRef={nameRef}
      footer={
        <>
          <Button variant="neutral" onClick={onClose} disabled={busy}>
            취소
          </Button>
          <Button type="submit" form={formId} variant="primary" disabled={busy}>
            {busy ? '처리 중…' : existing ? '주제 바꾸기' : '만들기'}
          </Button>
        </>
      }
    >
      <form id={formId} className="dlg-form" noValidate onSubmit={(event) => void submit(event)}>
        <InputField
          ref={nameRef}
          label="이름"
          description="영문 소문자·숫자·-_. , 최대 40자"
          mono
          value={name}
          autoComplete="off"
          spellCheck={false}
          error={touched && nameError ? nameError : undefined}
          onChange={(event) => changeName(event.target.value)}
          onBlur={() => setTouched(true)}
        />
        {existing ? (
          <p className="dlg-note" role="status">
            이미 있는 방입니다. 주제만 바꿉니다.
          </p>
        ) : null}
        <InputField
          label="주제"
          value={topic}
          autoComplete="off"
          onChange={(event) => setTopic(event.target.value)}
        />
        {error ? (
          <p className="dlg-error" role="alert">
            {error}
          </p>
        ) : null}
      </form>
    </Dialog>
  )
}
