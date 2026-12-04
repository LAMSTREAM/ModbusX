import { useRef, useState } from 'react'
import { BAUD_RATES } from '../lib/modbus-config'
import { CONTROL } from '../lib/ui-density'
import { cn } from '../lib/utils'
import { Input } from './ui/input'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from './ui/select'

interface BaudRateSelectProps {
  id: string
  value: number
  onChange: (value: number) => void
  disabled: boolean
}

export default function BaudRateSelect({ id, value, onChange, disabled }: BaudRateSelectProps) {
  const [open, setOpen] = useState(false)
  const [customValue, setCustomValue] = useState('')
  const inputRef = useRef<HTMLInputElement>(null)
  const baudRate = Number(customValue)
  const valid = /^\d+$/.test(customValue) && Number.isSafeInteger(baudRate) && baudRate > 0
  const invalid = customValue !== '' && !valid

  return (
    <Select
      value={String(value)}
      disabled={disabled}
      open={open}
      onOpenChange={(next) => {
        if (next) setCustomValue(BAUD_RATES.includes(value) ? '' : String(value))
        setOpen(next)
      }}
      onValueChange={(next) => onChange(Number(next))}
    >
      <SelectTrigger
        id={id}
        title={`${value} baud${BAUD_RATES.includes(value) ? '' : ' (custom)'}`}
        className={cn(CONTROL, 'w-24 shrink-0')}
      >
        <SelectValue />
      </SelectTrigger>
      <SelectContent
        onKeyDown={(event) => {
          if (event.key === 'Tab') {
            event.preventDefault()
            inputRef.current?.focus()
          }
        }}
      >
        {!BAUD_RATES.includes(value) && <SelectItem value={String(value)}>{value}</SelectItem>}
        {BAUD_RATES.map((rate) => (
          <SelectItem key={rate} value={String(rate)}>
            {rate}
          </SelectItem>
        ))}
        <div className="mt-1 border-t px-1 pt-2 pb-1">
          <Input
            ref={inputRef}
            aria-label="Custom baud rate"
            inputMode="numeric"
            placeholder="Custom baud rate"
            value={customValue}
            onChange={(event) => setCustomValue(event.target.value)}
            aria-invalid={invalid}
            aria-describedby={`${id}-help`}
            className={cn(CONTROL, 'w-40 font-mono')}
            onKeyDown={(event) => {
              if (event.key === 'Escape') return
              event.stopPropagation()
              if (event.key === 'Enter') {
                event.preventDefault()
                if (valid && !disabled) {
                  onChange(baudRate)
                  setOpen(false)
                }
              }
            }}
          />
          <p
            id={`${id}-help`}
            className={cn(
              'mt-1 text-[11px]',
              invalid ? 'text-destructive' : 'text-muted-foreground'
            )}
          >
            {invalid ? 'Use a positive whole number.' : 'Enter to apply'}
          </p>
        </div>
      </SelectContent>
    </Select>
  )
}
