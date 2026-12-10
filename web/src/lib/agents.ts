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

/**
 * 받는 사람을 보여 줄 때 쓰는 이름. 참가자 ID는 세션까지 그대로 보여 준다
 * (같은 모델의 세션이 여럿이면 모델 이름만으로는 누구인지 알 수 없다). 사용자와 시스템만 이름을 바꾼다.
 * 모델명·모델 계열·all처럼 세션이 없는 대상은 적힌 그대로다.
 */
export function displayName(id: string): string {
  if (id === USER_ID) return '사용자'
  if (id === SYSTEM_ID) return 'agora'
  return id
}

/** 받는 사람 이름 목록. to가 비면 방 전체(방이 all이면 모든 방). */
export function recipientNames(to: string[], room: string): string[] {
  if (to.length === 0) return [room === 'all' ? '모든 방' : '방 전체']
  return to.map(displayName)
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
  ack: '확인 응답',
}

/** 답글 계열 kind */
export function isReplyKind(kind: MessageKind): boolean {
  return kind === 'feedback' || kind === 'answer' || kind === 'reply'
}

/** 열린 글이 될 수 있는 시작 글 kind(앱 백엔드 isOpenRoot 와 같은 기준: work·question·directive) */
export function isOpenableKind(kind: MessageKind): boolean {
  return kind === 'work' || kind === 'question' || kind === 'directive'
}
