// 시간 표시 도우미. 앱 백엔드가 주는 시간은 RFC3339 문자열이다.

function pad2(n: number): string {
  return n < 10 ? `0${n}` : String(n)
}

function parse(iso: string | null | undefined): Date | null {
  if (!iso) return null
  const d = new Date(iso)
  return Number.isNaN(d.getTime()) ? null : d
}

/** 오늘 글은 `HH:mm`, 그 밖은 `M/D HH:mm`. 잘못된 값이면 빈 문자열. */
export function formatTime(iso: string | null | undefined, now: Date = new Date()): string {
  const d = parse(iso)
  if (!d) return ''
  const hm = `${pad2(d.getHours())}:${pad2(d.getMinutes())}`
  const sameDay =
    d.getFullYear() === now.getFullYear() && d.getMonth() === now.getMonth() && d.getDate() === now.getDate()
  return sameDay ? hm : `${d.getMonth() + 1}/${d.getDate()} ${hm}`
}

/** 상대 시간: 방금, n분 전, n시간 전, n일 전. 값이 없으면 빈 문자열. */
export function relativeTime(iso: string | null | undefined, now: Date = new Date()): string {
  const d = parse(iso)
  if (!d) return ''
  const sec = Math.floor((now.getTime() - d.getTime()) / 1000)
  if (sec < 60) return '방금'
  const min = Math.floor(sec / 60)
  if (min < 60) return `${min}분 전`
  const hour = Math.floor(min / 60)
  if (hour < 24) return `${hour}시간 전`
  return `${Math.floor(hour / 24)}일 전`
}

/** 마우스를 올렸을 때 보여 줄 전체 시각(예: 2026-12-09 15:04:05). */
export function fullTime(iso: string | null | undefined): string {
  const d = parse(iso)
  if (!d) return ''
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())} ${pad2(d.getHours())}:${pad2(d.getMinutes())}:${pad2(d.getSeconds())}`
}
