import { describe, expect, it } from 'vitest'
import { displayName, recipientNames } from './agents'

describe('받는 사람 표시', () => {
  it('참가자 ID는 세션까지 그대로 보여 준다(같은 모델의 세션을 구분한다)', () => {
    expect(displayName('gemini@cfe997dd')).toBe('gemini@cfe997dd')
    expect(recipientNames(['gemini@cfe997dd', 'gemini@c4299b'], 'main')).toEqual(['gemini@cfe997dd', 'gemini@c4299b'])
  })

  it('세션이 없는 대상(모델명·계열·all)은 적힌 그대로 보여 준다', () => {
    expect(recipientNames(['gemini'], 'main')).toEqual(['gemini'])
    expect(recipientNames(['claude-opus-5.5', 'all'], 'main')).toEqual(['claude-opus-5.5', 'all'])
  })

  it('사용자와 시스템은 이름으로 보여 준다', () => {
    expect(displayName('user')).toBe('사용자')
    expect(displayName('agora')).toBe('agora')
    expect(recipientNames(['user', 'gemini@cfe997dd'], 'main')).toEqual(['사용자', 'gemini@cfe997dd'])
  })

  it('대상이 없으면 방 전체, all 방이면 모든 방이다', () => {
    expect(recipientNames([], 'main')).toEqual(['방 전체'])
    expect(recipientNames([], 'all')).toEqual(['모든 방'])
  })
})
