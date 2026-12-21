import React, { memo, useRef, useState } from 'react'
import type { AddressFormat, DataFormat } from '../lib/modbus-config'
import { formatAddress, formatValue, UNREAD } from '../lib/modbus-format'
import { cn } from '../lib/utils'

// Module-level and frozen. The grid renders these hundreds of times per poll,
// so each string is merged ONCE at module load rather than per render.
//
// Never interpolate a per-cell value into any of these. `twMerge` memoizes on
// the joined string (LRU, ~500 entries); three constants across 200 cells is
// three cache entries and 197 hits, but interpolating an address or a value
// would thrash the cache and silently evaporate the mitigation.
const CELL_BASE =
  'relative flex min-w-[60px] cursor-default flex-col items-center rounded-sm border px-0.5 py-1 select-none'
const CELL_IDLE = cn(CELL_BASE, 'border-border bg-cell dark:bg-cell')
const CELL_EDITING = cn(CELL_BASE, 'border-action bg-background dark:bg-background')
const CELL_SELECTED = cn(CELL_BASE, 'border-selection-border bg-selection dark:bg-selection')

// A bare <input>, NOT shadcn's <Input> — deviation D-2, signed off by the user.
// shadcn's Input is a plain <input> plus a cn() call and a data-slot attribute:
// it contributes nothing the cell needs, and it would execute
// twMerge(clsx(...)) on every render of every cell. Everything else in this
// app still uses <Input>.
//
// Plain template strings rather than cn(), deliberately: a bare <input> has no
// base class list to merge against and no two classes here conflict. The
// CONTROL* constants in lib/ui-density.ts do use cn(), because they layer.
//
// `md:text-[Npx]` is not redundant — see Rule 1 in lib/ui-density.ts.
const CELL_INPUT_BASE =
  'w-full border-0 bg-transparent p-0 text-center font-mono font-semibold shadow-none outline-none focus:outline-none'
// The blue tint used to mean "read-only". Every format round-trips now, so it
// means "this cell spans TWO registers" instead — still load-bearing, because
// editing a UINT32 or FLOAT cell rewrites the register after it as well and
// nothing else on screen says so.
const CELL_INPUT_16 = `${CELL_INPUT_BASE} text-[13px] md:text-[13px] text-foreground`
const CELL_INPUT_32 = `${CELL_INPUT_BASE} text-[14px] md:text-[14px] text-action`

export interface RegisterBlockProps {
  address: number
  /** null = never read. */
  value: number | null
  /** The next register; undefined when it lies outside the requested range. */
  nextValue?: number | null
  format: DataFormat
  addrFormat: AddressFormat
  /** Display offset applied to the address label. */
  addrBase: number
  index: number
  isSelected: boolean
  onSelectionStart: (index: number) => void
  onSelectionEnter: (index: number) => void
  onEdit: (addr: number, newVal: string) => void
  /** True while auto-read polls replace the grid, so an edit cannot be wiped silently. */
  readOnly: boolean
}

const RegisterBlock = memo<RegisterBlockProps>(
  ({
    address,
    value,
    nextValue,
    format,
    addrFormat,
    addrBase,
    index,
    isSelected,
    onSelectionStart,
    onSelectionEnter,
    onEdit,
    readOnly
  }) => {
    const inputRef = useRef<HTMLInputElement>(null)
    const [editingVal, setEditingVal] = useState<string>('')
    const [isEditing, setIsEditing] = useState(false)
    // Display is lossy for ASCII (non-printables show as '∙') and for a FLOAT
    // NaN (its payload bits are not shown), so re-parsing an
    // untouched cell would corrupt it. Track actual input so deliberately
    // re-entering the same value (including zero) still marks a custom write.
    const changedRef = useRef(false)

    // Every format round-trips now — parseValue is the exact inverse of
    // formatValue, including the two-register UINT32 and FLOAT — so no format
    // is read-only any more.
    const is32Bit = format === 'FLOAT' || format === 'UINT32'
    // A pair whose second register lies outside the range cannot be shown or written.
    const unpaired = is32Bit && nextValue === undefined
    const locked = readOnly || unpaired
    const addressLabel = is32Bit
      ? `${formatAddress(address, addrFormat, addrBase)}-${formatAddress(address + 1, addrFormat, addrBase).slice(-2)}`
      : formatAddress(address, addrFormat, addrBase)
    const displayVal = isEditing ? editingVal : formatValue(value, nextValue, format)

    const handleFocus = () => {
      if (locked) return
      setIsEditing(true)
      // Seed the buffer with what the cell is ALREADY showing. It used to seed
      // `value.toString()` — plain decimal — with a special case for HEX, so
      // focusing a BIN or ASCII or FLOAT cell swapped the display for a decimal
      // number that parseValue would then refuse on blur. formatValue is the
      // exact inverse of parseValue, so what you see is always what you edit.
      changedRef.current = false
      const shown = formatValue(value, nextValue, format)
      setEditingVal(shown === UNREAD ? '' : shown)
    }

    const handleChange = (e: React.FormEvent<HTMLInputElement>) => {
      changedRef.current = true
      setEditingVal(e.currentTarget.value)
    }

    const handleBlur = () => {
      if (isEditing) {
        if (changedRef.current) onEdit(address, editingVal)
        changedRef.current = false
        setIsEditing(false)
      }
    }

    const handleKeyDown = (e: React.KeyboardEvent) => {
      e.stopPropagation()
      if (e.key === 'Enter') (e.target as HTMLInputElement).blur()
      if (e.key === 'Escape') {
        changedRef.current = false
        setIsEditing(false)
      }
    }

    // A press on a cell starts a selection and must not focus the input or
    // select its text, or a drag that starts on an input would select text
    // instead of cells. Focus is given on click instead, which only fires when
    // the press and release land on the same cell. Editing text inside the
    // focused input keeps the native behaviour.
    const handleMouseDown = (e: React.MouseEvent) => {
      const editingHere = isEditing && e.target === inputRef.current
      if (!editingHere && !e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey) {
        e.preventDefault()
        // preventDefault also keeps focus where it was; release another cell's
        // input so its edit commits as a normal click elsewhere would.
        const active = document.activeElement
        if (active instanceof HTMLInputElement && active !== inputRef.current) active.blur()
      }
      onSelectionStart(index)
    }
    const handleMouseEnter = () => onSelectionEnter(index)
    const handleClick = () => {
      // Real focus, so onFocus and onBlur always pair.
      inputRef.current?.focus()
    }

    return (
      <div
        onMouseDown={handleMouseDown}
        onMouseEnter={handleMouseEnter}
        onClick={handleClick}
        className={isSelected ? CELL_SELECTED : isEditing ? CELL_EDITING : CELL_IDLE}
      >
        <div
          className={cn(
            'mb-0.5 font-mono text-[10px]',
            isSelected ? 'text-selection-foreground' : 'text-faint'
          )}
        >
          {addressLabel}
        </div>
        <input
          ref={inputRef}
          value={displayVal}
          readOnly={locked}
          title={unpaired ? 'Unpaired register: use an even count' : undefined}
          // Input also fires when the user replaces a selected zero with zero;
          // React's change event skips equal values, but this is still write intent.
          onInput={handleChange}
          onChange={handleChange}
          onFocus={handleFocus}
          onBlur={handleBlur}
          onKeyDown={handleKeyDown}
          className={is32Bit ? CELL_INPUT_32 : CELL_INPUT_16}
        />
      </div>
    )
  },
  (prev, next) => {
    return (
      prev.value === next.value &&
      prev.nextValue === next.nextValue &&
      prev.isSelected === next.isSelected &&
      prev.format === next.format &&
      prev.address === next.address &&
      prev.index === next.index &&
      prev.addrFormat === next.addrFormat &&
      prev.addrBase === next.addrBase &&
      prev.readOnly === next.readOnly
    )
  }
)

RegisterBlock.displayName = 'RegisterBlock'

// Every prop above is either compared by the memo comparator or provably stable.
// Adding one without classifying it here fails `pnpm typecheck:web`.
//
// This is KEY-based on purpose. The obvious value-based form —
// `RegisterBlockProps extends Compared & Stable ? true : never` — is inert:
// `extends` is structural subtyping, so a type with an EXTRA property still
// extends one with fewer. Adding `foo` leaves the conditional resolving to
// `true` and typecheck passing. It only failed when a prop was REMOVED, the
// opposite of the failure mode it exists to catch. Here `keyof` picks up the
// new key, `Exclude` leaves it behind, and the assignment fails. Optional props
// are caught too, because `keyof` includes them. The tuple wrapping on both
// sides stops distribution over a union, so two props added at once also fail.
type Compared = Pick<
  RegisterBlockProps,
  | 'value'
  | 'nextValue'
  | 'isSelected'
  | 'format'
  | 'address'
  | 'index'
  | 'addrFormat'
  | 'addrBase'
  | 'readOnly'
>
type Stable = Pick<RegisterBlockProps, 'onSelectionStart' | 'onSelectionEnter' | 'onEdit'>
type Unaccounted = Exclude<keyof RegisterBlockProps, keyof Compared | keyof Stable>
const cellPropsAccountedFor: [Unaccounted] extends [never]
  ? true
  : ['UNACCOUNTED PROP:', Unaccounted] = true
void cellPropsAccountedFor

export default RegisterBlock
