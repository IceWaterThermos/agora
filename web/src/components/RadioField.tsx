import { useId } from 'react'
import type { ReactNode } from 'react'
import './Choice.css'
import './RadioField.css'

export type RadioFieldProps = {
  label: ReactNode
  description?: ReactNode
  checked: boolean
  onChange: () => void
  name: string
  value: string
  disabled?: boolean
  id?: string
  className?: string
}

export function RadioField({
  label,
  description,
  checked,
  onChange,
  name,
  value,
  disabled = false,
  id: idProp,
  className,
}: RadioFieldProps) {
  const autoId = useId()
  const id = idProp ?? autoId
  const descriptionId = `${id}-description`
  const classes = ['sds-choice', 'sds-radio', disabled ? 'sds-choice--disabled' : '', className ?? '']
    .filter(Boolean)
    .join(' ')
  return (
    <div className={classes}>
      <span className="sds-choice__control">
        <input
          type="radio"
          id={id}
          name={name}
          value={value}
          className="sds-choice__input"
          checked={checked}
          disabled={disabled}
          aria-describedby={description ? descriptionId : undefined}
          onChange={() => onChange()}
        />
        <span className="sds-choice__box" aria-hidden="true" />
      </span>
      <span className="sds-choice__text">
        <label htmlFor={id} className="sds-choice__label">
          {label}
        </label>
        {description ? (
          <span id={descriptionId} className="sds-choice__description">
            {description}
          </span>
        ) : null}
      </span>
    </div>
  )
}

export type RadioGroupOption = {
  value: string
  label: ReactNode
  description?: ReactNode
  disabled?: boolean
}

export type RadioGroupProps = {
  legend: string
  hideLegend?: boolean
  name: string
  value: string
  onChange: (value: string) => void
  options: RadioGroupOption[]
  className?: string
}

export function RadioGroup({ legend, hideLegend = false, name, value, onChange, options, className }: RadioGroupProps) {
  const classes = ['sds-radio-group', className ?? ''].filter(Boolean).join(' ')
  return (
    <fieldset className={classes}>
      <legend className={hideLegend ? 'sr-only' : 'sds-radio-group__legend'}>{legend}</legend>
      {options.map((option) => (
        <RadioField
          key={option.value}
          name={name}
          value={option.value}
          label={option.label}
          description={option.description}
          disabled={option.disabled}
          checked={value === option.value}
          onChange={() => onChange(option.value)}
        />
      ))}
    </fieldset>
  )
}
