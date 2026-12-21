import React from 'react'
import { AlertCircle, ArrowRight, LoaderCircle, Play, Square } from 'lucide-react'
import { FUNCTION_CODES, type AddressFormat } from '../lib/modbus-config'
import {
  getDirectionError,
  getReadRangeError,
  getWriteRangeError,
  parseCount,
  parseFC,
  toWireAddress
} from '../lib/modbus-format'
import { Button } from './ui/button'
import { Checkbox } from './ui/checkbox'
import { Input } from './ui/input'
import { ToggleGroup, ToggleGroupItem } from './ui/toggle-group'
import StepperInput from './StepperInput'
import { Label } from './ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from './ui/select'
import { cn } from '../lib/utils'
import { CONTROL, CONTROL_QUIET, LABEL } from '../lib/ui-density'

export interface CommandBarProps {
  customFcMode: boolean
  setCustomFcMode: (v: boolean) => void
  standardFc: string
  setStandardFc: (v: string) => void
  customFcValue: string
  setCustomFcValue: (v: string) => void
  /** Custom-mode direction; session-only, never persisted. */
  customDirection: 'read' | 'write'
  setCustomDirection: (v: 'read' | 'write') => void
  /** Number of grid cells edited and not yet written. */
  editedCount: number
  /**
   * RTU mode with slave ID 0: reads are refused (broadcast gets no reply), and
   * a write is a broadcast that needs `broadcastConfirmed`.
   */
  rtuBroadcast: boolean
  broadcastConfirmed: boolean
  setBroadcastConfirmed: (v: boolean) => void
  address: string
  setAddress: (v: string) => void
  countParam: string
  setCountParam: (v: string) => void
  autoRead: boolean
  autoReadInterval: number
  setAutoRead: (v: boolean) => void
  addrFormat: AddressFormat
  toggleAddrFormat: () => void
  /** Display offset; the wire address is `typed - addrBase`. */
  addrBase: number
  effectiveFc: string
  writeMode: boolean
  connected: boolean
  sending: boolean
  /** Exec was pressed during a silent poll and will run when it finishes. */
  execQueued: boolean
  operationError: string | null
  onMainAction: () => void
}

// A field joined to the button on its right. It drops its right border, so the
// button's left border is the seam: JOIN_INVALID colours that seam when the field
// is in error. focus-visible:z-10 lifts the focus ring above the button.
const JOIN_LEFT = 'rounded-r-none border-r-0 focus-visible:z-10'
const JOIN_RIGHT = 'rounded-l-none'
// The dark: twin is needed: the outline Button ships dark:border-input (Rule 1 in
// lib/ui-density.ts).
const JOIN_INVALID = cn('border-l-destructive dark:border-l-destructive')

// 13px like the Std/Custom and DEC/HEX buttons beside it: CONTROL_QUIET's
// md:text-[13px] outranks their text-[11px], so 13px is what those render.
const DIRECTION_ITEM = cn(
  'h-9 px-2 text-[13px] font-semibold text-muted-foreground',
  'data-[state=on]:bg-action/12 data-[state=on]:text-action',
  'dark:data-[state=on]:bg-action/22'
)

const CommandBar: React.FC<CommandBarProps> = ({
  customFcMode,
  setCustomFcMode,
  standardFc,
  setStandardFc,
  customFcValue,
  setCustomFcValue,
  customDirection,
  setCustomDirection,
  editedCount,
  rtuBroadcast,
  broadcastConfirmed,
  setBroadcastConfirmed,
  address,
  setAddress,
  countParam,
  setCountParam,
  autoRead,
  autoReadInterval,
  setAutoRead,
  addrFormat,
  toggleAddrFormat,
  addrBase,
  effectiveFc,
  writeMode,
  connected,
  sending,
  execQueued,
  operationError,
  onMainAction
}) => {
  const wireAddr = toWireAddress(address, addrFormat, addrBase)
  const count = parseCount(countParam)
  const isRead = !writeMode

  const addrError = Number.isNaN(wireAddr)
    ? `Not a valid ${addrFormat} number`
    : wireAddr < 0
      ? `Below the base offset (${addrBase})`
      : wireAddr > 0xffff
        ? 'Above 0xFFFF'
        : null

  const fc = parseFC(effectiveFc)
  const emptyCustomFc = customFcMode && customFcValue.trim() === ''
  // Text, range and direction problems with the code all show under Function.
  const fcError = emptyCustomFc
    ? null
    : Number.isNaN(fc)
      ? `"${customFcValue.trim()}" is not a number; use 0x6A for hex`
      : !Number.isInteger(fc) || fc < 1 || fc > 0x7f
        ? 'Use a function code from 1 to 127'
        : getDirectionError(fc, writeMode)
  const rangeError = (isRead ? getReadRangeError : getWriteRangeError)(fc, wireAddr, count)
  const countError = emptyCustomFc || fcError || addrError ? null : rangeError
  const slaveError =
    isRead && rtuBroadcast
      ? 'Slave ID 0 is the RTU broadcast address; devices do not reply to reads'
      : null
  const invalid = Boolean(emptyCustomFc || fcError || addrError || countError || slaveError)
  const broadcastWrite = writeMode && rtuBroadcast
  const needsConfirm = broadcastWrite && !broadcastConfirmed
  const errors = [
    fcError && `Function: ${fcError}`,
    addrError && `Address: ${addrError}`,
    countError && `Count / range: ${countError}`,
    slaveError,
    operationError
  ].filter(Boolean)
  // Auto-read stays on but its ticks are skipped in these cases; say so.
  const autoPause =
    connected && autoRead
      ? writeMode
        ? 'Auto-read paused: write direction selected'
        : invalid
          ? 'Auto-read paused: invalid range'
          : null
      : null
  if (autoPause && invalid) errors.unshift(autoPause)
  // What the status strip shows when nothing is wrong, most important first.
  const statusParts = [
    broadcastWrite
      ? 'Broadcast write: slave ID 0 reaches every device on the RTU bus and none replies'
      : connected
        ? autoRead
          ? (autoPause ?? `Auto-read every ${autoReadInterval} ms`)
          : 'Ready to execute'
        : 'Connect to execute · Edit values offline',
    `Base ${addrBase} · Wire address ${Number.isNaN(wireAddr) ? '—' : wireAddr}`,
    editedCount > 0 && `${editedCount} edited ${editedCount === 1 ? 'cell' : 'cells'} pending`
  ].filter((part): part is string => Boolean(part))
  const submitOnEnter = (e: React.KeyboardEvent): void => {
    if (e.key === 'Enter' && !invalid && !needsConfirm) onMainAction()
  }

  return (
    <section aria-label="Request" className="border-t">
      {/* The last track holds Auto (80px), an 8px gap and Exec. Exec gets 160px:
          its longest label, "Exec · Broadcast" with the arrow, needs 150px; the rest
          is slack for other fonts and display scaling. */}
      <div className="grid grid-cols-[minmax(260px,1.4fr)_minmax(140px,1fr)_80px_248px] items-start gap-2 p-2">
        <div className="min-w-0">
          <Label htmlFor="request-function" className={LABEL}>
            Function
          </Label>
          <div className="flex min-w-0">
            {customFcMode ? (
              <Input
                id="request-function"
                aria-invalid={Boolean(fcError)}
                aria-describedby={fcError ? 'request-status' : undefined}
                className={cn(CONTROL, 'min-w-0 flex-1 font-mono', JOIN_LEFT)}
                value={customFcValue}
                onChange={(e) => setCustomFcValue(e.target.value)}
                onKeyDown={submitOnEnter}
                placeholder="FC (e.g. 0x6A)"
              />
            ) : (
              <Select value={standardFc} onValueChange={setStandardFc}>
                <SelectTrigger
                  id="request-function"
                  className={cn(CONTROL, 'min-w-0 flex-1', JOIN_LEFT)}
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {FUNCTION_CODES.map((fc) => (
                    <SelectItem key={fc.value} value={fc.value}>
                      <span className="font-mono">{fc.label}</span>
                      <span className="ml-2 text-muted-foreground">{fc.name}</span>
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            )}
            <Button
              variant="outline"
              onClick={() => {
                if (!customFcMode) setCustomFcValue('')
                setCustomFcMode(!customFcMode)
              }}
              aria-label={customFcMode ? 'Use standard function code' : 'Use custom function code'}
              aria-pressed={customFcMode}
              className={cn(
                CONTROL_QUIET,
                'w-16 shrink-0 px-0 text-[11px] font-semibold',
                JOIN_RIGHT,
                fcError && JOIN_INVALID
              )}
            >
              {customFcMode ? 'Custom' : 'Std'}
            </Button>
            {customFcMode && (
              <ToggleGroup
                type="single"
                variant="outline"
                aria-label="Custom function direction"
                value={customDirection}
                // Radix emits '' when the active item is re-clicked; keep the
                // current direction instead of unsetting it.
                onValueChange={(v) => v && setCustomDirection(v as 'read' | 'write')}
                className="ml-2 shrink-0"
              >
                <ToggleGroupItem value="read" className={DIRECTION_ITEM}>
                  Read
                </ToggleGroupItem>
                <ToggleGroupItem value="write" className={DIRECTION_ITEM}>
                  Write
                </ToggleGroupItem>
              </ToggleGroup>
            )}
          </div>
        </div>
        <div className="min-w-0">
          <Label htmlFor="request-address" className={cn(LABEL, 'truncate')}>
            Address ({addrFormat})
          </Label>
          <div className="flex">
            <StepperInput
              id="request-address"
              stepperLabel="address"
              radix={addrFormat === 'HEX' ? 16 : 10}
              containerClassName="flex-1 has-focus-visible:z-10"
              min={addrBase}
              max={addrBase + 0xffff}
              aria-invalid={Boolean(addrError)}
              aria-describedby={addrError ? 'request-status' : undefined}
              title={addrError ?? undefined}
              className={cn(
                JOIN_LEFT,
                addrError && 'border-destructive focus-visible:border-destructive'
              )}
              value={address}
              onValueChange={setAddress}
              onKeyDown={submitOnEnter}
            />
            {/* Stays a Button, not a ToggleGroup: toggleAddrFormat converts the
              address VALUE as a side effect, which a value-driven ToggleGroup
              would obscure. */}
            <Button
              variant="outline"
              onClick={toggleAddrFormat}
              aria-label={`Address format ${addrFormat}; switch to ${addrFormat === 'HEX' ? 'DEC' : 'HEX'}`}
              className={cn(
                CONTROL_QUIET,
                'w-12 shrink-0 px-0 text-[11px] font-semibold',
                JOIN_RIGHT,
                addrError && JOIN_INVALID
              )}
            >
              {addrFormat}
            </Button>
          </div>
        </div>
        <div>
          <Label htmlFor="request-count" className={LABEL}>
            Count
          </Label>
          <StepperInput
            id="request-count"
            stepperLabel="count"
            min={1}
            aria-invalid={Boolean(countError)}
            aria-describedby={countError ? 'request-status' : undefined}
            title={countError ?? undefined}
            className={cn(countError && 'border-destructive focus-visible:border-destructive')}
            value={countParam}
            onValueChange={setCountParam}
            onKeyDown={submitOnEnter}
          />
        </div>
        <div className="flex items-center gap-2 self-end">
          {/* Always rendered so the row keeps its shape: in the write direction Auto
              is disabled rather than removed, except while auto-read is already on,
              when it stays enabled as Stop. */}
          <div className="w-20 shrink-0">
            <Button
              onClick={() => setAutoRead(!autoRead)}
              disabled={!connected || ((writeMode || invalid) && !autoRead)}
              title={writeMode ? 'Auto-read only runs in the read direction' : undefined}
              className={cn(
                'h-9 w-full border-0 font-semibold',
                autoRead ? 'bg-success text-success-foreground hover:bg-success/90' : CONTROL_QUIET
              )}
            >
              {autoRead ? <Square size={12} /> : <Play size={12} />}
              {autoRead ? 'Stop' : 'Auto'}
            </Button>
          </div>
          <Button
            onClick={onMainAction}
            disabled={!connected || sending || invalid || needsConfirm}
            title={
              invalid
                ? (fcError ?? addrError ?? countError ?? slaveError ?? undefined)
                : needsConfirm
                  ? 'Tick "Confirm broadcast" first: slave ID 0 reaches every device on the bus'
                  : undefined
            }
            className="h-9 flex-1 border-0 bg-action font-semibold text-action-foreground hover:bg-action/90"
          >
            {sending ? (
              <LoaderCircle size={14} className="animate-spin motion-reduce:animate-none" />
            ) : (
              <ArrowRight size={14} />
            )}
            {execQueued
              ? 'Queued…'
              : sending
                ? 'Wait…'
                : broadcastWrite
                  ? 'Exec · Broadcast'
                  : writeMode
                    ? 'Exec · Write'
                    : 'Exec · Read'}
          </Button>
        </div>
      </div>
      {/* This strip always occupies the same space, regardless of message length.
          Keeping validation outside the field columns preserves every baseline. */}
      <div
        className={cn(
          'flex h-7 min-w-0 items-start gap-1.5 border-t px-2',
          errors.length ? 'bg-destructive/5 text-destructive' : 'bg-muted/40 text-muted-foreground'
        )}
      >
        {errors.length > 0 && (
          <AlertCircle size={13} className="mt-1.5 shrink-0" aria-hidden="true" />
        )}
        {/* One line, never a scroller: a second line in a 27px box was only
            reachable by scrolling it. A message that does not fit is cut with an
            ellipsis and the title holds all of it, one part per line; the full
            text also stays in the DOM, so the live region announces all of it. */}
        <div
          id="request-status"
          role="status"
          aria-live="polite"
          aria-atomic="true"
          tabIndex={0}
          title={(errors.length > 0 ? errors : statusParts).join('\n')}
          className="min-w-0 flex-1 truncate py-1 text-[11px] leading-[18px] focus-visible:outline-2 focus-visible:outline-ring"
        >
          {errors.length > 0
            ? errors.join(' · ')
            : statusParts.map((part, i) => (
                <span key={i} className={cn(i > 0 && 'ml-3')}>
                  {part}
                </span>
              ))}
        </div>
        {broadcastWrite && (
          <Label className="flex h-full shrink-0 cursor-pointer items-center gap-1.5 text-[11px] leading-normal font-semibold">
            {/* onCheckedChange yields boolean | 'indeterminate'; coerce. */}
            <Checkbox
              checked={broadcastConfirmed}
              onCheckedChange={(v) => setBroadcastConfirmed(Boolean(v))}
              className="size-3.5"
            />
            Confirm broadcast
          </Label>
        )}
      </div>
    </section>
  )
}

export default CommandBar
