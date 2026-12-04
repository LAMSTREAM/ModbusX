import React from 'react'
import { Cable, LoaderCircle, RefreshCw } from 'lucide-react'
import { ConnectionSettings, ModbusMode } from '../../../modbus/modbus'
import { BAUD_RATES } from '../lib/modbus-config'
import { Button } from './ui/button'
import { Input } from './ui/input'
import { Label } from './ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from './ui/select'
import SerialFraming from './SerialFraming'
import { cn } from '../lib/utils'
import { CONTROL, CONTROL_QUIET, LABEL } from '../lib/ui-density'

export interface SettingsBarProps {
  settings: ConnectionSettings
  updateInfo: <K extends keyof ConnectionSettings>(k: K, v: ConnectionSettings[K]) => void
  ports: { path: string }[]
  portsScanned: boolean
  scanPorts: () => void
  connected: boolean
  sending: boolean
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
  connError,
  onConnect,
  preventEnter
}) => {
  const locked = connected || sending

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
              connected ? 'bg-success' : connError ? 'bg-destructive' : 'bg-faint'
            )}
          />
          {connected ? 'Online' : connError ? 'Connection failed' : 'Offline'}
        </span>
      </div>

      <div className="grid grid-cols-[72px_68px_96px_minmax(0,1fr)_112px] items-start gap-2">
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
          <Input
            id="connection-slave"
            className={cn(CONTROL, 'w-full font-mono')}
            disabled={locked}
            type="number"
            min={0}
            max={255}
            value={settings.slaveId}
            onChange={(e) => updateInfo('slaveId', parseInt(e.target.value))}
            onKeyDown={preventEnter}
          />
        </div>
        <div>
          <Label htmlFor="connection-timeout" className={LABEL}>
            Timeout (ms)
          </Label>
          <Input
            id="connection-timeout"
            type="number"
            min={0}
            step={1}
            disabled={locked}
            className={cn(CONTROL, 'w-full font-mono')}
            value={settings.timeout}
            onChange={(e) => updateInfo('timeout', parseInt(e.target.value, 10) || 0)}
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
              <Select
                value={String(settings.baudRate)}
                onValueChange={(v) => updateInfo('baudRate', parseInt(v))}
                disabled={locked}
              >
                <SelectTrigger id="connection-baud" className={cn(CONTROL, 'w-24 shrink-0')}>
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {BAUD_RATES.map((b) => (
                    <SelectItem key={b} value={String(b)}>
                      {b}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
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
                className={cn(CONTROL, 'w-full font-mono')}
                disabled={locked}
                type="number"
                min={1}
                max={65535}
                value={settings.port}
                onChange={(e) => updateInfo('port', parseInt(e.target.value))}
                onKeyDown={preventEnter}
              />
            </div>
          </div>
        )}

        <Button
          onClick={onConnect}
          disabled={sending}
          className={cn(
            'h-9 w-full self-end font-semibold',
            connected && 'bg-destructive text-destructive-foreground hover:bg-destructive/90'
          )}
        >
          {sending && (
            <LoaderCircle size={14} className="animate-spin motion-reduce:animate-none" />
          )}
          {sending ? 'Wait…' : connected ? 'Disconnect' : 'Connect'}
        </Button>
      </div>
    </section>
  )
}

export default SettingsBar
