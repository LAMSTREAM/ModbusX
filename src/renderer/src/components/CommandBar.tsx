import React from 'react'
import { AlertCircle, ArrowRight, LoaderCircle, Play, Square } from 'lucide-react'
import { FUNCTION_CODES, type AddressFormat } from '../lib/modbus-config'
import { getReadRangeError, getWriteRangeError, parseFC, toWireAddress } from '../lib/modbus-format'
import { Button } from './ui/button'
import { Input } from './ui/input'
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
  operationError: string | null
  onMainAction: () => void
}

const JOIN_LEFT = 'rounded-r-none border-r-0'
const JOIN_RIGHT = 'rounded-l-none'

const CommandBar: React.FC<CommandBarProps> = ({
  customFcMode,
  setCustomFcMode,
  standardFc,
  setStandardFc,
  customFcValue,
  setCustomFcValue,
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
  operationError,
  onMainAction
}) => {
  const wireAddr = toWireAddress(address, addrFormat, addrBase)
  const count = Number(countParam)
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
  const fcError =
    !emptyCustomFc && (!Number.isInteger(fc) || fc < 1 || fc > 0x7f)
      ? 'Use a function code from 1 to 127'
      : null
  const rangeError = (isRead ? getReadRangeError : getWriteRangeError)(fc, wireAddr, count)
  const countError = emptyCustomFc || fcError || addrError ? null : rangeError
  const invalid = Boolean(emptyCustomFc || fcError || addrError || countError)
  const errors = [
    fcError && `Function: ${fcError}`,
    addrError && `Address: ${addrError}`,
    countError && `Count / range: ${countError}`,
    operationError
  ].filter(Boolean)
  const submitOnEnter = (e: React.KeyboardEvent): void => {
    if (e.key === 'Enter' && !invalid) onMainAction()
  }

  return (
    <section aria-label="Request" className="border-t">
      <div className="grid grid-cols-[minmax(260px,1.4fr)_minmax(140px,1fr)_80px_196px] items-start gap-2 p-2">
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
                placeholder="FC (e.g. 0x06)"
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
                JOIN_RIGHT
              )}
            >
              {customFcMode ? 'Custom' : 'Std'}
            </Button>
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
              containerClassName="flex-1"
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
                JOIN_RIGHT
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
          <div className="w-20 shrink-0">
            {(isRead || customFcMode) && (
              <Button
                onClick={() => setAutoRead(!autoRead)}
                disabled={!connected || ((writeMode || invalid) && !autoRead)}
                title={writeMode ? 'Auto-read pauses while edits are pending' : undefined}
                className={cn(
                  'h-9 w-full border-0 font-semibold',
                  autoRead
                    ? 'bg-success text-success-foreground hover:bg-success/90'
                    : CONTROL_QUIET
                )}
              >
                {autoRead ? <Square size={12} /> : <Play size={12} />}
                {autoRead ? 'Stop' : 'Auto'}
              </Button>
            )}
          </div>
          <Button
            onClick={onMainAction}
            disabled={!connected || sending || invalid}
            title={invalid ? (fcError ?? addrError ?? countError ?? undefined) : undefined}
            className="h-9 flex-1 border-0 bg-action font-semibold text-action-foreground hover:bg-action/90"
          >
            {sending ? (
              <LoaderCircle size={14} className="animate-spin motion-reduce:animate-none" />
            ) : (
              <ArrowRight size={14} />
            )}
            {sending ? 'Wait…' : 'Exec'}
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
        <div
          id="request-status"
          role="status"
          aria-live="polite"
          aria-atomic="true"
          tabIndex={0}
          className="h-full min-w-0 flex-1 overflow-y-auto py-1 text-[11px] leading-[18px] break-words focus-visible:outline-2 focus-visible:outline-ring"
        >
          {errors.length > 0 ? (
            errors.join(' · ')
          ) : (
            <>
              {connected
                ? autoRead
                  ? `Auto-read every ${autoReadInterval} ms`
                  : 'Ready to execute'
                : 'Connect to execute · Edit values offline'}
              <span className="ml-3">
                Base {addrBase} · Wire address {Number.isNaN(wireAddr) ? '—' : wireAddr}
              </span>
            </>
          )}
        </div>
      </div>
    </section>
  )
}

export default CommandBar
