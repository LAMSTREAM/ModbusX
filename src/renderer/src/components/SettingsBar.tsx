import React from 'react'
import { Cable, LoaderCircle, RefreshCw } from 'lucide-react'
import { ConnectionSettings, ModbusMode } from '../../../modbus/modbus'
import { Button } from './ui/button'
import { Input } from './ui/input'
import StepperInput from './StepperInput'
import { Label } from './ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from './ui/select'
import SerialFraming from './SerialFraming'
import BaudRateSelect from './BaudRateSelect'
import { cn } from '../lib/utils'
import { CONTROL, CONTROL_QUIET, LABEL } from '../lib/ui-density'
import { getConnectionFieldErrors } from '../lib/modbus-format'

/** Typed text as a number with no coercion: '' and partial input stay NaN. */
const fieldNumber = (text: string): number => (text.trim() === '' ? NaN : Number(text))
/** NaN shows as an empty field rather than the text "NaN". */
const fieldText = (n: number | undefined): string | number =>
  n === undefined || Number.isNaN(n) ? '' : n
const INVALID = 'border-destructive focus-visible:border-destructive'

export interface SettingsBarProps {
  settings: ConnectionSettings
  updateInfo: <K extends keyof ConnectionSettings>(k: K, v: ConnectionSettings[K]) => void
  ports: { path: string }[]
  portsScanned: boolean
  scanPorts: () => void
  connected: boolean
  sending: boolean
  /** Disconnect pressed and not yet finished. */
  disconnecting: boolean
  /** The link dropped without the user disconnecting. */
  linkLost: boolean
  connError: string | null
  onConnect: () => void
  preventEnter: (e: React.KeyboardEvent) => void
}

const SettingsBar: React.FC<SettingsBarProps> = ({
  settings,
  updateInfo,
  ports,
  portsScanned,
  scanPorts,
  connected,
  sending,
  disconnecting,
  linkLost,
  connError,
  onConnect,
  preventEnter
}) => {
  const locked = connected || sending
  const fieldErrors = getConnectionFieldErrors(settings)
  const fieldErrorText = Object.values(fieldErrors).join('; ')
  const connectBlocked = !connected && fieldErrorText !== ''

  return (
    <section aria-label="Connection" className="p-2">
      <div className="mb-1.5 flex h-4 min-w-0 items-center justify-between gap-2 text-[11px]">
        <h2 className="flex shrink-0 items-center gap-1.5 font-semibold">
          <Cable size={14} className="text-muted-foreground" />
          Connection
        </h2>
        <span className="flex shrink-0 items-center gap-1.5 font-medium">
          <span
            aria-hidden="true"
            className={cn(
              'size-1.5 rounded-full',
              connected ? 'bg-success' : linkLost || connError ? 'bg-destructive' : 'bg-faint'
            )}
          />
          {connected
            ? 'Online'
            : linkLost
              ? 'Connection lost'
              : connError
                ? 'Connection failed'
                : 'Offline'}
        </span>
      </div>

      {/* The Connect track is 160px: "Disconnecting…" with its spinner needs 150px, and
          the same width as Exec below lines the two primary actions up. */}
      <div className="grid grid-cols-[72px_68px_96px_minmax(0,1fr)_160px] items-start gap-2">
        <div>
          <Label htmlFor="connection-mode" className={LABEL}>
            Mode
          </Label>
          <Select
            value={settings.mode}
            onValueChange={(v) => updateInfo('mode', v as ModbusMode)}
            disabled={locked}
          >
            <SelectTrigger id="connection-mode" className={cn(CONTROL, 'w-full px-2')}>
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="RTU">RTU</SelectItem>
              <SelectItem value="TCP">TCP</SelectItem>
            </SelectContent>
          </Select>
        </div>
        <div>
          <Label htmlFor="connection-slave" className={LABEL}>
            Slave ID
          </Label>
          <StepperInput
            id="connection-slave"
            stepperLabel="slave ID"
            disabled={locked}
            min={0}
            max={255}
            aria-invalid={Boolean(fieldErrors.slaveId)}
            title={fieldErrors.slaveId}
            className={cn(fieldErrors.slaveId && INVALID)}
            value={fieldText(settings.slaveId)}
            onValueChange={(value) => updateInfo('slaveId', fieldNumber(value))}
            onKeyDown={preventEnter}
          />
        </div>
        <div>
          <Label htmlFor="connection-timeout" className={LABEL}>
            Timeout (ms)
          </Label>
          <StepperInput
            id="connection-timeout"
            stepperLabel="timeout"
            min={1}
            step={1}
            disabled={locked}
            aria-invalid={Boolean(fieldErrors.timeout)}
            title={fieldErrors.timeout}
            className={cn(fieldErrors.timeout && INVALID)}
            value={fieldText(settings.timeout)}
            onValueChange={(value) => updateInfo('timeout', fieldNumber(value))}
            onKeyDown={preventEnter}
          />
        </div>

        {settings.mode === 'RTU' ? (
          <div className="min-w-0">
            <div className="mb-1.5 grid grid-cols-[minmax(0,1fr)_96px_74px] gap-2">
              <Label htmlFor="connection-serial" className={cn(LABEL, 'mb-0')}>
                Serial port
              </Label>
              <Label htmlFor="connection-baud" className={cn(LABEL, 'mb-0')}>
                Baud rate
              </Label>
              <Label htmlFor="connection-framing" className={cn(LABEL, 'mb-0')}>
                Framing
              </Label>
            </div>
            <div className="flex min-w-0 gap-2">
              <Select
                value={settings.serialPort || undefined}
                onValueChange={(v) => updateInfo('serialPort', v)}
                disabled={locked || ports.length === 0}
              >
                <SelectTrigger id="connection-serial" className={cn(CONTROL, 'min-w-0 flex-1')}>
                  <SelectValue placeholder={portsScanned ? 'No ports found' : 'Scanning…'} />
                </SelectTrigger>
                <SelectContent>
                  {settings.serialPort && !ports.some((p) => p.path === settings.serialPort) && (
                    <SelectItem value={settings.serialPort}>{settings.serialPort}</SelectItem>
                  )}
                  {ports.map((p) => (
                    <SelectItem key={p.path} value={p.path}>
                      {p.path}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
              <Button
                variant="outline"
                size="icon"
                onClick={scanPorts}
                disabled={locked}
                aria-label="Scan serial ports"
                title="Scan serial ports"
                className={cn(CONTROL_QUIET, 'size-9 shrink-0')}
              >
                <RefreshCw size={14} />
              </Button>
              <BaudRateSelect
                id="connection-baud"
                value={settings.baudRate ?? 115200}
                onChange={(value) => updateInfo('baudRate', value)}
                disabled={locked}
              />
              <SerialFraming
                id="connection-framing"
                dataBits={settings.dataBits ?? 8}
                parity={settings.parity ?? 'none'}
                stopBits={settings.stopBits ?? 1}
                onChange={updateInfo}
                disabled={locked}
              />
            </div>
          </div>
        ) : (
          <div className="grid min-w-0 grid-cols-[minmax(0,1fr)_80px] gap-2">
            <div className="min-w-0">
              <Label htmlFor="connection-host" className={LABEL}>
                IP address / Host
              </Label>
              <Input
                id="connection-host"
                className={cn(CONTROL, 'w-full font-mono')}
                disabled={locked}
                value={settings.ipAddress}
                onChange={(e) => updateInfo('ipAddress', e.target.value)}
                onKeyDown={preventEnter}
              />
            </div>
            <div>
              <Label htmlFor="connection-port" className={LABEL}>
                Port
              </Label>
              <Input
                id="connection-port"
                className={cn(CONTROL, 'w-full font-mono', fieldErrors.port && INVALID)}
                disabled={locked}
                type="number"
                min={1}
                max={65535}
                aria-invalid={Boolean(fieldErrors.port)}
                title={fieldErrors.port}
                value={fieldText(settings.port)}
                onChange={(e) => updateInfo('port', fieldNumber(e.target.value))}
                onKeyDown={preventEnter}
              />
            </div>
          </div>
        )}

        <Button
          onClick={onConnect}
          // Disconnect stays available while a request is in flight.
          disabled={disconnecting || (!connected && (sending || connectBlocked))}
          title={connectBlocked ? fieldErrorText : undefined}
          className={cn(
            'h-9 w-full self-end font-semibold',
            connected && 'bg-destructive text-destructive-foreground hover:bg-destructive/90'
          )}
        >
          {(disconnecting || (sending && !connected)) && (
            <LoaderCircle size={14} className="animate-spin motion-reduce:animate-none" />
          )}
          {disconnecting
            ? 'Disconnecting…'
            : connected
              ? 'Disconnect'
              : sending
                ? 'Wait…'
                : 'Connect'}
        </Button>
      </div>
    </section>
  )
}

export default SettingsBar
