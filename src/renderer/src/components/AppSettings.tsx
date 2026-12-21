import React, { useId, useState } from 'react'
import { Settings2, X } from 'lucide-react'
import type { ThemePreference } from '../hooks/useTheme'
import { MIN_AUTO_READ_INTERVAL } from '../lib/modbus-config'
import { CONTROL, LABEL } from '../lib/ui-density'
import { cn } from '../lib/utils'
import { Button } from './ui/button'
import { Input } from './ui/input'
import { Label } from './ui/label'
import { Popover, PopoverContent, PopoverTrigger } from './ui/popover'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from './ui/select'

interface AppSettingsProps {
  addrBase: number
  setAddrBase: (v: number) => void
  themePreference: ThemePreference
  setThemePreference: (v: ThemePreference) => void
  autoReadInterval: number
  setAutoReadInterval: (v: number) => void
}

const AppSettings: React.FC<AppSettingsProps> = ({
  addrBase,
  setAddrBase,
  themePreference,
  setThemePreference,
  autoReadInterval,
  setAutoReadInterval
}) => {
  const [open, setOpen] = useState(false)
  const [intervalValue, setIntervalValue] = useState(String(autoReadInterval))
  const [baseValue, setBaseValue] = useState(String(addrBase))
  const id = useId()

  return (
    <Popover
      modal
      open={open}
      onOpenChange={(next) => {
        setIntervalValue(String(autoReadInterval))
        setBaseValue(String(addrBase))
        setOpen(next)
      }}
    >
      <PopoverTrigger asChild>
        <Button
          variant="ghost"
          size="icon"
          aria-label="Settings"
          title="Settings"
          className="size-8 text-muted-foreground"
        >
          <Settings2 size={16} />
        </Button>
      </PopoverTrigger>
      <PopoverContent
        align="end"
        sideOffset={4}
        aria-labelledby={`${id}-title`}
        className="max-h-[var(--radix-popover-content-available-height)] w-96 max-w-[calc(100vw-2rem)] overflow-y-auto rounded-lg p-0"
      >
        <div className="flex items-center justify-between border-b px-3 py-2">
          <h2 id={`${id}-title`} className="text-sm font-semibold">
            Settings
          </h2>
          <Button
            variant="ghost"
            size="icon"
            aria-label="Close settings"
            onClick={() => setOpen(false)}
            className="size-7"
          >
            <X size={14} />
          </Button>
        </div>

        <div className="space-y-3 p-3">
          <div className="flex items-center justify-between gap-3">
            <Label htmlFor={`${id}-theme`} className="text-xs font-semibold">
              Theme
            </Label>
            <Select
              value={themePreference}
              onValueChange={(v) => setThemePreference(v as ThemePreference)}
            >
              <SelectTrigger id={`${id}-theme`} className={cn(CONTROL, 'w-40')}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="system">System</SelectItem>
                <SelectItem value="light">Light</SelectItem>
                <SelectItem value="dark">Dark</SelectItem>
              </SelectContent>
            </Select>
          </div>

          <div className="border-t pt-3">
            <h3 className="mb-2 text-xs font-semibold">Requests</h3>
            <Label htmlFor={`${id}-interval`} className={LABEL}>
              Auto-read interval (ms)
            </Label>
            <Input
              id={`${id}-interval`}
              type="number"
              min={MIN_AUTO_READ_INTERVAL}
              max={2147483647}
              step={1}
              className={cn(CONTROL, 'w-full font-mono')}
              value={intervalValue}
              onChange={(e) => {
                setIntervalValue(e.target.value)
                const interval = Number(e.target.value)
                if (
                  Number.isInteger(interval) &&
                  interval >= MIN_AUTO_READ_INTERVAL &&
                  interval <= 2147483647
                ) {
                  setAutoReadInterval(interval)
                }
              }}
              onBlur={() => setIntervalValue(String(autoReadInterval))}
            />
            <p className="mt-1 text-[11px] text-muted-foreground">
              Minimum {MIN_AUTO_READ_INTERVAL} ms. Applies immediately, including during auto-read.
            </p>
          </div>
          <div className="border-t pt-3">
            <Label htmlFor={`${id}-base`} className={LABEL}>
              Address base (decimal)
            </Label>
            <Input
              id={`${id}-base`}
              type="number"
              min={0}
              step={1}
              className={cn(CONTROL, 'w-full font-mono')}
              value={baseValue}
              aria-describedby={`${id}-base-help`}
              onChange={(e) => {
                setBaseValue(e.target.value)
                // Whole numbers >= 0 only; anything else is left unapplied.
                if (/^\d+$/.test(e.target.value.trim())) setAddrBase(parseInt(e.target.value, 10))
              }}
              onBlur={() => setBaseValue(String(addrBase))}
            />
            <p id={`${id}-base-help`} className="mt-2 text-[11px] text-muted-foreground">
              Display address that maps to wire address 0. Use 0 for protocol addresses, or 1 for
              one-based addressing.
            </p>
          </div>
        </div>
        <div className="border-t bg-muted/40 px-3 py-2 text-[11px] text-muted-foreground">
          Changes are saved automatically.
        </div>
      </PopoverContent>
    </Popover>
  )
}

export default AppSettings
