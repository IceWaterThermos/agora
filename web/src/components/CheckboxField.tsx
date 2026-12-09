import { useId } from 'react'
import type { ReactNode } from 'react'
import { IconCheck } from './icons'
import './Choice.css'
import './CheckboxField.css'

export type CheckboxFieldProps = {
  label: ReactNode
  description?: ReactNode
  checked: boolean
  onChange: (checked: boolean) => void
  disabled?: boolean
  id?: string
  name?: string
  className?: string
}

export function CheckboxField({
  label,
  description,
  checked,
  onChange,
  disabled = false,
  id: idProp,
  name,
  className,
}: CheckboxFieldProps) {
  const autoId = useId()
  const id = idProp ?? autoId
  const descriptionId = `${id}-description`
  const classes = ['sds-choice', 'sds-checkbox', disabled ? 'sds-choice--disabled' : '', className ?? '']
    .filter(Boolean)
    .join(' ')
  return (
    <div className={classes}>
      <span className="sds-choice__control">
        <input
          type="checkbox"
          id={id}
          name={name}
          className="sds-choice__input"
          checked={checked}
          disabled={disabled}
          aria-describedby={description ? descriptionId : undefined}
          onChange={(event) => onChange(event.target.checked)}
        />
        <span className="sds-choice__box" aria-hidden="true">
          <IconCheck size={16} />
        </span>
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
