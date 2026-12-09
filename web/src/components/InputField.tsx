import { forwardRef } from 'react'
import type { InputHTMLAttributes, ReactNode } from 'react'
import { useFieldIds } from './fieldUtils'
import './InputField.css'

export type InputFieldProps = Omit<InputHTMLAttributes<HTMLInputElement>, 'size'> & {
  label: string
  hideLabel?: boolean
  description?: string
  error?: string
  /** 고정폭 글꼴 */
  mono?: boolean
  /** 입력 오른쪽에 붙는 버튼 등 */
  endSlot?: ReactNode
}

export const InputField = forwardRef<HTMLInputElement, InputFieldProps>(function InputField(
  {
    label,
    hideLabel = false,
    description,
    error,
    mono = false,
    endSlot,
    id: idProp,
    className,
    'aria-describedby': ariaDescribedBy,
    ...rest
  },
  ref,
) {
  const { id, descriptionId, errorId, describedBy } = useFieldIds(idProp, !!description, !!error, ariaDescribedBy)
  const rootClasses = ['sds-field', error ? 'sds-field--invalid' : '', className ?? ''].filter(Boolean).join(' ')
  const controlClasses = ['sds-field__control', mono ? 'sds-field__control--mono' : ''].filter(Boolean).join(' ')
  return (
    <div className={rootClasses}>
      <label htmlFor={id} className={hideLabel ? 'sr-only' : 'sds-field__label'}>
        {label}
      </label>
      {description ? (
        <p id={descriptionId} className="sds-field__description">
          {description}
        </p>
      ) : null}
      <div className="sds-field__row">
        <input
          ref={ref}
          id={id}
          className={controlClasses}
          aria-invalid={error ? true : undefined}
          aria-describedby={describedBy}
          {...rest}
        />
        {endSlot}
      </div>
      {error ? (
        <p id={errorId} className="sds-field__error">
          {error}
        </p>
      ) : null}
    </div>
  )
})
