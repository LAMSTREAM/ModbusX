import type { ComponentProps } from 'react'
import { ChevronDown, ChevronUp } from 'lucide-react'
import { CONTROL } from '../lib/ui-density'
import { cn } from '../lib/utils'
import { Input } from './ui/input'

interface StepperInputProps extends Omit<
  ComponentProps<typeof Input>,
  'type' | 'value' | 'onChange' | 'min' | 'max'
> {
  value: string | number
  onValueChange: (value: string) => void
  stepperLabel: string
  min: number
  max?: number
  radix?: 10 | 16
  containerClassName?: string
}

export default function StepperInput({
  value,
  onValueChange,
  stepperLabel,
  min,
  max = Number.MAX_SAFE_INTEGER,
  radix = 10,
  containerClassName,
  className,
  disabled,
  readOnly,
  onKeyDown,
  ...props
}: StepperInputProps) {
  const parsed =
    String(value).trim() === '' ? NaN : radix === 16 ? parseInt(String(value), 16) : Number(value)
  const stepValue = (direction: number): void => {
    if (disabled || readOnly) return
    const next = Number.isFinite(parsed) ? Math.trunc(parsed) + direction : min
    onValueChange(Math.min(max, Math.max(min, next)).toString(radix).toUpperCase())
  }

  return (
    <div className={cn('group relative min-w-0', containerClassName)}>
      <Input
        {...props}
        type={radix === 16 ? 'text' : 'number'}
        inputMode={radix === 16 ? 'text' : 'numeric'}
        role="spinbutton"
        min={min}
        max={max}
        step={1}
        aria-valuemin={min}
        aria-valuemax={max}
        aria-valuenow={Number.isFinite(parsed) ? parsed : undefined}
        aria-valuetext={radix === 16 ? String(value) : undefined}
        value={value}
        disabled={disabled}
        readOnly={readOnly}
        onChange={(event) => onValueChange(event.target.value)}
        onKeyDown={(event) => {
          onKeyDown?.(event)
          if (!event.defaultPrevented && (event.key === 'ArrowUp' || event.key === 'ArrowDown')) {
            event.preventDefault()
            stepValue(event.key === 'ArrowUp' ? 1 : -1)
          }
        }}
        className={cn(
          CONTROL,
          'w-full pr-6 font-mono [appearance:textfield] [&::-webkit-inner-spin-button]:appearance-none [&::-webkit-outer-spin-button]:appearance-none',
          className
        )}
      />
      <div className="absolute inset-y-1 right-1 flex w-4 flex-col opacity-0 group-hover:opacity-100">
        {[1, -1].map((direction) => (
          <button
            key={direction}
            type="button"
            tabIndex={-1}
            aria-label={`${direction === 1 ? 'Increase' : 'Decrease'} ${stepperLabel}`}
            disabled={disabled || readOnly || (direction === 1 ? parsed >= max : parsed <= min)}
            onMouseDown={(event) => event.preventDefault()}
            onClick={() => stepValue(direction)}
            className="flex flex-1 items-center justify-center rounded-sm text-muted-foreground hover:bg-accent hover:text-accent-foreground disabled:opacity-40"
          >
            {direction === 1 ? <ChevronUp size={10} /> : <ChevronDown size={10} />}
          </button>
        ))}
      </div>
    </div>
  )
}
