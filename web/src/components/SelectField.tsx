import { forwardRef } from 'react'
import type { SelectHTMLAttributes } from 'react'
import { useFieldIds } from './fieldUtils'
import { IconChevronDown } from './icons'
import './InputField.css'
import './SelectField.css'

export type SelectOption = { value: string; label: string; disabled?: boolean }

export type SelectFieldProps = SelectHTMLAttributes<HTMLSelectElement> & {
  label: string
  hideLabel?: boolean
  description?: string
  error?: string
  options: SelectOption[]
}

export const SelectField = forwardRef<HTMLSelectElement, SelectFieldProps>(function SelectField(
  {
    label,
    hideLabel = false,
    description,
    error,
    options,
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
      <div className="sds-select">
        <select
          ref={ref}
          id={id}
          className="sds-field__control sds-select__control"
          aria-invalid={error ? true : undefined}
          aria-describedby={describedBy}
          {...rest}
        >
          {options.map((option) => (
            <option key={option.value} value={option.value} disabled={option.disabled}>
              {option.label}
            </option>
          ))}
        </select>
        <IconChevronDown className="sds-select__chevron" />
      </div>
      {error ? (
        <p id={errorId} className="sds-field__error">
          {error}
        </p>
      ) : null}
    </div>
  )
})
