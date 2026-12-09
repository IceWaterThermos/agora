// 선택한 게시판·방을 브라우저에 기억한다. localStorage 를 쓸 수 없으면(차단·가득 참) 조용히 무시한다.

export const BOARD_STORAGE_KEY = 'agora.board'

export function roomStorageKey(boardId: string): string {
  return `agora.room.${boardId}`
}

export function readStored(key: string): string | null {
  try {
    return window.localStorage.getItem(key)
  } catch {
    return null
  }
}

export function writeStored(key: string, value: string): void {
  try {
    window.localStorage.setItem(key, value)
  } catch {
    // 기억하지 못해도 화면 동작에는 영향이 없다.
  }
}
