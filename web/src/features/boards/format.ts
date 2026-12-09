import type { Meta } from '../../api'

/** 경로가 길면 앞부분을 "…"로 줄여 끝 두 단계만 남긴다. 전체 경로는 title 로 보여 준다. */
export function shortPath(path: string): string {
  const sep = path.includes('\\') ? '\\' : '/'
  const parts = path.split(/[\\/]+/).filter(Boolean)
  if (parts.length <= 2 || path.length <= 24) return path
  return `…${sep}${parts.slice(-2).join(sep)}`
}

/** 게시판 헤더의 형식 태그 문구. 예: "형식 3 · agora 0.3.0", "형식 2 · agora 0.2.x". */
export function formatLabel(format: number, meta: Meta | null, boardLatestFormat: number): string {
  const latest = meta?.latestFormat ?? boardLatestFormat
  if (meta && format >= latest) return `형식 ${format} · agora ${meta.version}`
  if (format === 1) return '형식 1 · agora 0.1.x'
  if (format === 2) return '형식 2 · agora 0.2.x'
  return `형식 ${format}`
}
