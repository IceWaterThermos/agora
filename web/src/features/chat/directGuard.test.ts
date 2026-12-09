import { describe, expect, it } from 'vitest'
import { directBlockedMessage } from './directGuard'

describe('directBlockedMessage', () => {
  it('canDirect 면 needsUpgrade 여부와 상관없이 경고가 없다', () => {
    expect(directBlockedMessage({ canDirect: true, keyMismatch: false })).toBeNull()
  })

  it('키 불일치로 막히면 서명 키 안내를 한다', () => {
    expect(directBlockedMessage({ canDirect: false, keyMismatch: true })).toContain('서명 키')
  })

  it('키 불일치가 아닌데 막히면 패치 안내를 한다', () => {
    const text = directBlockedMessage({ canDirect: false, keyMismatch: false })
    expect(text).toContain('패치')
    expect(text).not.toContain('서명 키')
  })
})
