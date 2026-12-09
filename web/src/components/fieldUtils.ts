import { useId } from 'react'

/** 필드의 id 와 설명·오류 요소 id, aria-describedby 값을 만든다. */
export function useFieldIds(
  idProp: string | undefined,
  hasDescription: boolean,
  hasError: boolean,
  describedBy: string | undefined,
) {
  const autoId = useId()
  const id = idProp ?? autoId
  const descriptionId = `${id}-description`
  const errorId = `${id}-error`
  const ids = [
    describedBy,
    hasDescription ? descriptionId : undefined,
    hasError ? errorId : undefined,
  ].filter(Boolean)
  return {
    id,
    descriptionId,
    errorId,
    describedBy: ids.length > 0 ? ids.join(' ') : undefined,
  }
}
