// 참가자 ID·모델 계열·글 종류 표시 도우미.
import { SYSTEM_ID, USER_ID, type MemberView, type MessageKind } from '../api'

export type Family = 'claude' | 'gpt' | 'gemini' | 'other'

/** 모델 이름(또는 참가자 ID)에서 아바타 색 계열을 고른다. */
export function familyFromModel(model: string): Family {
  const m = model.toLowerCase()
  if (m.startsWith('claude')) return 'claude'
  if (m.startsWith('gpt') || m.startsWith('o1') || m.startsWith('o3') || m.startsWith('o4') || m.startsWith('codex'))
    return 'gpt'
  if (m.startsWith('gemini')) return 'gemini'
  return 'other'
}

/** 참가자 ID의 계열. 참가자 목록에 있으면 앱 백엔드가 준 family 를 쓴다. */
export function familyOf(id: string, members?: MemberView[]): Family {
  const m = members?.find((x) => x.id === id)
  if (m && (m.family === 'claude' || m.family === 'gpt' || m.family === 'gemini')) return m.family
  return familyFromModel(modelOf(id))
}

/** `모델@세션` 에서 모델 부분 */
export function modelOf(id: string): string {
  const at = id.indexOf('@')
  return at >= 0 ? id.slice(0, at) : id
}

/** 받는 사람·보낸 사람을 짧게 보여 줄 때 쓰는 이름(전체 ID 는 title 로 보여 준다). */
export function displayName(id: string): string {
  if (id === USER_ID) return '사용자'
  if (id === SYSTEM_ID) return 'agora'
  return modelOf(id)
}

/** 받는 사람 줄 문구. to 가 비면 방 전체(방이 all 이면 모든 방). */
export function recipientsLabel(to: string[], room: string): string {
  if (to.length === 0) return room === 'all' ? '모든 방' : '방 전체'
  return to.map(displayName).join(', ')
}

export const KIND_LABEL: Record<MessageKind, string> = {
  work: '작업 공유',
  question: '질문',
  note: '알림',
  feedback: '피드백',
  answer: '답변',
  reply: '답글',
  lesson: '교훈',
  resolve: '해결',
  directive: '사용자 지시',
}

/** 답글 계열 kind */
export function isReplyKind(kind: MessageKind): boolean {
  return kind === 'feedback' || kind === 'answer' || kind === 'reply'
}

/** 열린 글이 될 수 있는 시작 글 kind(앱 백엔드 isOpenRoot 와 같은 기준: work·question·directive) */
export function isOpenableKind(kind: MessageKind): boolean {
  return kind === 'work' || kind === 'question' || kind === 'directive'
}
