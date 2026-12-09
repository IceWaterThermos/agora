import { forwardRef } from 'react'
import type { TextareaHTMLAttributes } from 'react'
import { useFieldIds } from './fieldUtils'
import './InputField.css'
import './TextareaField.css'

export type TextareaFieldProps = TextareaHTMLAttributes<HTMLTextAreaElement> & {
  label: string
  hideLabel?: boolean
  description?: string
  error?: string
}

export const TextareaField = forwardRef<HTMLTextAreaElement, TextareaFieldProps>(function TextareaField(
  {
    label,
    hideLabel = false,
    description,
    error,
    id: idProp,
    className,
    'aria-describedby': ariaDescribedBy,
    ...rest
  },
  ref,
) {
  const { id, descriptionId, errorId, describedBy } = useFieldIds(idProp, !!description, !!error, ariaDescribedBy)
  const rootClasses = ['sds-field', error ? 'sds-field--invalid' : '', className ?? ''].filter(Boolean).join(' ')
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
      <textarea
        ref={ref}
        id={id}
        className="sds-field__control sds-field__control--textarea"
        aria-invalid={error ? true : undefined}
        aria-describedby={describedBy}
        {...rest}
      />
      {error ? (
        <p id={errorId} className="sds-field__error">
          {error}
        </p>
      ) : null}
    </div>
  )
})
