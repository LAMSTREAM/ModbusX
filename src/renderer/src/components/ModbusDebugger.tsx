import React, { useState, useEffect, useRef, useCallback, useMemo } from 'react'
import { ConnectionSettings, ModbusConnectionState, ModbusRawLog } from '../../../modbus/modbus'
import TitleBar from './TitleBar'
import AppSettings from './AppSettings'
import RegisterBlock from './RegisterBlock'
import SettingsBar from './SettingsBar'
import CommandBar from './CommandBar'
import DataMonitor from './DataMonitor'
import LogPane from './LogPane'
import { useTheme } from '../hooks/useTheme'
import {
  COIL_CODES,
  MAX_LOG_ENTRIES,
  STORAGE_KEY,
  WRITE_CODES,
  loadConfig,
  type AddressFormat,
  type DataFormat,
  type LogItem,
  type SavedConfig
} from '../lib/modbus-config'
import {
  buf2hex,
  errMsg,
  formatAddress,
  formatValue,
  getReadRangeError,
  getWriteRangeError,
  minDelay,
  parseCount,
  parseFC,
  parseValue,
  toWireAddress
} from '../lib/modbus-format'

// Two complete literal class strings, never assembled from a variable:
// Tailwind scans source text and will not emit a class it cannot see spelled
// out, so `minmax(${colWidth},1fr)` would silently produce no rule at all. The
// wide track exists for the formats whose text does not fit 70px: the 32-bit
// pair, and BIN, whose sixteen digits need roughly 125px.
const GRID_NARROW = 'grid gap-2 [grid-template-columns:repeat(auto-fill,minmax(70px,1fr))]'
const GRID_WIDE = 'grid gap-2 [grid-template-columns:repeat(auto-fill,minmax(140px,1fr))]'

/** Formats that need the wide track, and those that pair two registers. */
const WIDE_FORMATS: DataFormat[] = ['BIN', 'UINT32', 'FLOAT']
const PAIRED_FORMATS: DataFormat[] = ['UINT32', 'FLOAT']

interface MonitorData {
  startAddr: number
  /** `null` means never read (or invalidated): shown as `--`. */
  values: (number | null)[]
  editedAddresses: number[]
  /** The read that produced the values, or null when nothing on screen was read. */
  source: { fc: number; at: number } | null
}

/**
 * Which address table a code reads or writes. Values read from one table mean
 * nothing in another, so switching tables clears the grid; switching 0x03 to
 * 0x10 keeps it. Every custom code is its own table.
 */
const addressTable = (fc: number): string => {
  if (fc === 1 || fc === 5 || fc === 15) return 'coils'
  if (fc === 2) return 'discrete-inputs'
  if (fc === 3 || fc === 6 || fc === 16) return 'holding-registers'
  if (fc === 4) return 'input-registers'
  return `fc-${fc}`
}

// `window.modbusAPI` and `window.windowAPI` are declared in src/preload/index.d.ts.

/** Log ids must be unique even for rows added in the same millisecond. */
let nextLogId = 1

const pad = (n: number, width = 2): string => String(n).padStart(width, '0')
/** HH:MM:SS.mmm: raw frames at fast polling are milliseconds apart. */
const clockTime = (at: number): string => {
  const d = new Date(at)
  return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}.${pad(d.getMilliseconds(), 3)}`
}

interface LogExtra {
  detail?: string
  level?: LogItem['level']
  /** Event time in ms; defaults to now. */
  at?: number
}

const RTU_BROADCAST_READ = 'Slave ID 0 is the RTU broadcast address; devices do not reply to reads'

/**
 * What an Exec press means, captured when the press is queued behind a poll.
 * The queued press runs only if this is unchanged when the poll ends, so a
 * press made in Read can never turn into a write (or into a different write).
 */
interface ExecIntent {
  write: boolean
  fc: number
  address: number
  count: number
  /** Writes only: `address=value` for every pending edit, sorted. */
  edits: string
}

/** Why a queued Exec no longer means what it meant when queued, or null. */
const intentChange = (was: ExecIntent, now: ExecIntent): string | null => {
  const dir = (w: boolean): string => (w ? 'Write' : 'Read')
  if (was.write !== now.write)
    return `direction changed from ${dir(was.write)} to ${dir(now.write)}`
  if (!Object.is(was.fc, now.fc)) return 'function code changed'
  if (!Object.is(was.address, now.address)) return 'address changed'
  if (!Object.is(was.count, now.count)) return 'count changed'
  if (was.edits !== now.edits) return 'edited cells changed'
  return null
}

// --- Main Component ---
const ModbusDebugger: React.FC = () => {
  // Read once on mount; loadConfig parses and validates the whole saved config.
  const [initialConfig] = useState(loadConfig)
  const { themePreference, setThemePreference } = useTheme()

  // State
  const [settings, setSettings] = useState<ConnectionSettings>(initialConfig.settings)
  const [ports, setPorts] = useState<{ path: string }[]>([])
  // Distinguishes "not scanned yet" from "scanned and found nothing", so the
  // dropdown can say which.
  const [portsScanned, setPortsScanned] = useState(false)
  // Link state is owned by main and pushed here; `connected` is derived from it
  // only, so a link that drops on its own is never shown as Online.
  const [link, setLink] = useState<ModbusConnectionState>({ state: 'disconnected' })
  const connected = link.state === 'connected'
  const [disconnecting, setDisconnecting] = useState(false)
  // Exec pressed during a silent poll runs as soon as the poll finishes.
  const [execQueued, setExecQueued] = useState(false)
  // Distinguishes "never connected" from "dropped with an error" for the
  // status indicator; the button label alone cannot tell them apart.
  const [connError, setConnError] = useState<string | null>(null)
  const [operationError, setOperationError] = useState<string | null>(null)
  const [sending, setSending] = useState(false)
  const [standardFc, setStandardFc] = useState<string>(initialConfig.standardFc || '3')
  const [customFcValue, setCustomFcValue] = useState<string>(initialConfig.customFcValue || '')
  const [customFcMode, setCustomFcMode] = useState(initialConfig.customFcMode)
  // Explicit direction for custom codes. Session-only and never saved, so a
  // launch can never come back up in Write.
  const [customDirection, setCustomDirection] = useState<'read' | 'write'>('read')
  const [address, setAddress] = useState<string>(initialConfig.address)
  const [addrFormat, setAddrFormat] = useState<AddressFormat>(initialConfig.addrFormat)
  const [addrBase, setAddrBase] = useState<number>(initialConfig.addrBase ?? 0)
  const [countParam, setCountParam] = useState<string>(initialConfig.countParam)
  const [autoRead, setAutoRead] = useState(false)
  const [autoReadInterval, setAutoReadInterval] = useState(initialConfig.autoReadInterval)
  const [monitorData, setMonitorData] = useState<MonitorData | null>(null)
  const [dataFormat, setDataFormat] = useState<DataFormat>(initialConfig.dataFormat)

  // Selection State
  const [selection, setSelection] = useState<{ start: number; end: number } | null>(null)
  const [isSelecting, setIsSelecting] = useState(false)
  const isSelectingRef = useRef(false)

  // Logs
  const [logs, setLogs] = useState<LogItem[]>([])
  // Log visibility is session-only: each launch starts with the workspace open.
  const [showLogs, setShowLogs] = useState(false)
  const [showRawLog, setShowRawLog] = useState(initialConfig.showRawLog)
  const showRawLogRef = useRef(initialConfig.showRawLog)
  const logListRef = useRef<HTMLDivElement>(null)
  // `sending` is read from inside interval/async closures, where the state
  // value is stale. The ref is the authoritative busy flag.
  const busyRef = useRef(false)
  // Blocks new requests from the moment Disconnect is pressed until it resolves.
  const disconnectingRef = useRef(false)
  // Bumped on every disconnect; a read that started before it is discarded.
  const linkEpochRef = useRef(0)
  const pollInFlightRef = useRef(false)
  // The intent of the queued Exec press, or null when nothing is queued.
  const execQueuedRef = useRef<ExecIntent | null>(null)
  const mainActionRef = useRef<() => void>(() => {})
  const execIntentRef = useRef<() => ExecIntent>(() => ({
    write: false,
    fc: NaN,
    address: NaN,
    count: NaN,
    edits: ''
  }))

  const effectiveFc = customFcMode ? customFcValue : standardFc
  const fcNum = parseFC(effectiveFc)
  const isWrite = customFcMode ? customDirection === 'write' : WRITE_CODES.includes(fcNum)
  const writeAddress = toWireAddress(address, addrFormat, addrBase)
  const writeCount = parseCount(countParam)
  // RTU slave 0 is a broadcast: devices never answer it, so a read can only time out.
  const rtuBroadcast = settings.mode === 'RTU' && settings.slaveId === 0
  // A write to RTU slave 0 reaches every device on the bus, so each one needs
  // the operator's explicit confirmation; it is cleared after every attempt.
  const broadcastWrite = isWrite && rtuBroadcast
  const [broadcastConfirmed, setBroadcastConfirmed] = useState(false)
  // `address=value` for every pending edit, sorted: what a write would send.
  const editsKey = useMemo(
    () =>
      monitorData
        ? [...monitorData.editedAddresses]
            .sort((a, b) => a - b)
            .map((a) => `${a}=${monitorData.values[a - monitorData.startAddr]}`)
            .join(',')
        : '',
    [monitorData]
  )
  // A confirmation covers exactly the broadcast it was given for: any change to
  // what would be sent (direction, slave, function code, address, count or the
  // edits) clears it.
  const broadcastKey = broadcastWrite ? `${fcNum}|${writeAddress}|${writeCount}|${editsKey}` : ''
  useEffect(() => {
    setBroadcastConfirmed(false)
  }, [broadcastKey])
  const writeRangeError = getWriteRangeError(fcNum, writeAddress, writeCount)
  // Polls replace the grid every tick, so cells are locked while they run.
  const cellsReadOnly = autoRead && !isWrite

  // Latest committed grid, for code that runs after an await.
  const monitorDataRef = useRef(monitorData)
  useEffect(() => {
    monitorDataRef.current = monitorData
  })

  // Both reads and writes start with local blocks, without a device request.
  // Keep values already in the overlapping address range; new cells are unread.
  useEffect(() => {
    // 2000 is the largest supported request (a coil read). Bound allocation
    // independently of the selected FC, even while an invalid count is typed.
    if (
      !Number.isInteger(writeAddress) ||
      writeAddress < 0 ||
      !Number.isInteger(writeCount) ||
      writeCount < 1 ||
      writeCount > 2000 ||
      writeAddress + writeCount > 0x10000
    )
      return
    setMonitorData((prev) => {
      if (prev?.startAddr === writeAddress && prev.values.length === writeCount) return prev
      return {
        startAddr: writeAddress,
        values: Array.from({ length: writeCount }, (_, i) => {
          const index = writeAddress + i - (prev?.startAddr ?? 0)
          return prev?.values[index] ?? null
        }),
        editedAddresses:
          prev?.editedAddresses.filter(
            (addr) => addr >= writeAddress && addr < writeAddress + writeCount
          ) ?? [],
        source: prev?.source ?? null
      }
    })
    setSelection(null)
  }, [writeAddress, writeCount])

  useEffect(() => {
    isSelectingRef.current = isSelecting
  }, [isSelecting])
  useEffect(() => {
    showRawLogRef.current = showRawLog
  }, [showRawLog])

  // --- Auto Save ---
  useEffect(() => {
    const config: SavedConfig = {
      settings,
      standardFc,
      customFcValue,
      address,
      addrFormat,
      addrBase,
      countParam,
      dataFormat,
      customFcMode,
      autoReadInterval,
      showRawLog
    }
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(config))
    } catch (e) {
      console.warn('Failed to save config:', e)
    }
  }, [
    settings,
    standardFc,
    customFcValue,
    address,
    addrFormat,
    addrBase,
    countParam,
    dataFormat,
    customFcMode,
    autoReadInterval,
    showRawLog
  ])

  // --- Optimized Logging ---
  const addLog = useCallback((dir: LogItem['dir'], msg: string, extra: LogExtra = {}) => {
    setLogs((prev) => {
      const newLog: LogItem = {
        id: nextLogId++,
        time: clockTime(extra.at ?? Date.now()),
        dir,
        level: extra.level ?? 'info',
        msg,
        detail: extra.detail
      }
      if (prev.length >= MAX_LOG_ENTRIES) {
        return [...prev.slice(1), newLog]
      }
      return [...prev, newLog]
    })
  }, [])

  // A different device, slave or address table makes every value on screen
  // stale: clear them to unread, and drop pending edits so none reaches
  // handleWrite.
  const invalidateGrid = useCallback(() => {
    const dropped = monitorDataRef.current?.editedAddresses.length ?? 0
    setMonitorData((prev) =>
      prev
        ? { ...prev, values: prev.values.map(() => null), editedAddresses: [], source: null }
        : prev
    )
    if (dropped > 0) addLog('SYS', `Discarded ${dropped} pending edits`)
  }, [addLog])
  const tableKey = `${settings.slaveId}|${addressTable(fcNum)}`
  const tableKeyRef = useRef(tableKey)
  useEffect(() => {
    if (tableKeyRef.current === tableKey) return
    tableKeyRef.current = tableKey
    invalidateGrid()
  }, [tableKey, invalidateGrid])
  // The device is the link the settings named when a connection was last made
  // (host and port, or serial port), not the live text of the fields: typing a
  // new address while offline discards nothing. Connecting to a different
  // device than the one the grid belongs to discards it, so edits made for one
  // device are never written to another. Edits made before any connection
  // belong to no device and are kept.
  const deviceKey =
    settings.mode === 'TCP'
      ? `TCP|${settings.ipAddress}:${settings.port}`
      : `RTU|${settings.serialPort}`
  const deviceKeyRef = useRef(deviceKey)
  useEffect(() => {
    deviceKeyRef.current = deviceKey
  })
  const [linkDevice, setLinkDevice] = useState<string | null>(null)
  const linkDeviceRef = useRef<string | null>(null)
  useEffect(() => {
    const prev = linkDeviceRef.current
    linkDeviceRef.current = linkDevice
    if (prev !== null && prev !== linkDevice) invalidateGrid()
  }, [linkDevice, invalidateGrid])

  // Subscribe to raw logs - Robust Logic
  useEffect(() => {
    if (!window.modbusAPI) return addLog('SYS', 'Fatal: modbusAPI missing', { level: 'error' })

    // Subscribe using the new API that returns an unsubscribe function
    const unsubscribe = window.modbusAPI.subscribeRawLog((log: ModbusRawLog) => {
      // Direct ref check to skip filtering overhead if disabled
      if (!showRawLogRef.current) return

      // The row time is when main saw the frame, not when it reached the UI.
      if (log.tx) addLog('TX', buf2hex(log.tx), { at: log.timestamp })
      if (log.rx) addLog('RX', buf2hex(log.rx), { at: log.timestamp })
    })

    return unsubscribe
  }, [addLog])

  // Follow new rows only while the list is scrolled to the bottom, so reading
  // older rows is not interrupted by every poll.
  const logAtBottomRef = useRef(true)
  // Where the follow effect last put the list. Its own scroll event can arrive
  // after more rows were added, when the list no longer looks "at the bottom";
  // that event must not be read as the user scrolling away.
  const logFollowTopRef = useRef(-1)
  const handleLogScroll = useCallback((e: React.UIEvent<HTMLDivElement>) => {
    const el = e.currentTarget
    if (el.scrollTop === logFollowTopRef.current) return
    logAtBottomRef.current = el.scrollHeight - el.scrollTop - el.clientHeight < 4
  }, [])
  useEffect(() => {
    const el = logListRef.current
    if (showLogs && el && logAtBottomRef.current) {
      el.scrollTop = el.scrollHeight
      logFollowTopRef.current = el.scrollTop
    }
  }, [logs, showLogs])

  // What one auto-read tick does. Kept in a ref and refreshed every render so
  // the interval always runs current logic without listing every field it
  // touches as a dependency — listing them tore the interval down and restarted
  // the timer on each keystroke in the address or count field.
  const autoReadTickRef = useRef<() => void>(() => {})
  useEffect(() => {
    autoReadTickRef.current = () => {
      // Skip this tick rather than stacking a request on top of an in-flight
      // one — overlapping requests on one client time each other out.
      if (
        busyRef.current ||
        disconnectingRef.current ||
        isWrite ||
        rtuBroadcast ||
        getReadRangeError(parseFC(effectiveFc), writeAddress, writeCount)
      )
        return
      handleRead(true)
    }
  })

  // Auto Read Interval
  useEffect(() => {
    if (!autoRead || !connected) return undefined
    const interval = setInterval(() => autoReadTickRef.current(), autoReadInterval)
    return () => clearInterval(interval)
  }, [autoRead, connected, autoReadInterval])

  // --- GRID CALLBACKS ---
  const handleSelectionStart = useCallback((idx: number) => {
    setIsSelecting(true)
    setSelection({ start: idx, end: idx })
  }, [])

  const handleSelectionEnter = useCallback((idx: number) => {
    if (isSelectingRef.current) {
      setSelection((prev) => (prev ? { ...prev, end: idx } : null))
    }
  }, [])

  const handleCellEdit = useCallback(
    (addr: number, newVal: string) => {
      setMonitorData((prevData) => {
        if (!prevData) return null
        // Reverse translation is delegated to parseValue, the exact inverse of
        // formatValue: one word for the 16-bit formats, two for UINT32/FLOAT,
        // or null when the text cannot be represented. Rejecting is
        // deliberate — the previous branch fell through to parseInt(s, 10) and
        // would happily write a garbage register for, say, "1.5" under FLOAT.
        const index = addr - prevData.startAddr
        const words = parseValue(newVal, dataFormat, prevData.values[index] ?? 0)
        if (!words) return prevData

        if (index < 0 || index + words.length > prevData.values.length) return prevData

        const newValues = [...prevData.values]
        words.forEach((w, i) => {
          newValues[index + i] = w
        })
        return {
          ...prevData,
          values: newValues,
          editedAddresses: Array.from(
            new Set([...prevData.editedAddresses, ...words.map((_, i) => addr + i)])
          )
        }
      })
    },
    [dataFormat]
  )

  // Global Mouse Up
  useEffect(() => {
    const handleGlobalMouseUp = () => setIsSelecting(false)
    window.addEventListener('mouseup', handleGlobalMouseUp)
    return () => window.removeEventListener('mouseup', handleGlobalMouseUp)
  }, [])

  // Keyboard Copy
  useEffect(() => {
    const handleKeyDown = async (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key === 'c') {
        if (!selection || !monitorData) return
        if (['INPUT', 'TEXTAREA'].includes(document.activeElement?.tagName || '')) return

        e.preventDefault()
        const start = Math.min(selection.start, selection.end)
        const end = Math.max(selection.start, selection.end)
        const is32Bit = dataFormat === 'FLOAT' || dataFormat === 'UINT32'

        const rows: string[] = []
        let skipped = 0
        for (let i = start; i <= end; i++) {
          if (is32Bit && i % 2 !== 0) continue
          const val = monitorData.values[i]
          const nextVal = monitorData.values[i + 1]
          // Unread cells, and pairs missing their second register, are not copied.
          if (val == null || (is32Bit && nextVal == null)) {
            skipped++
            continue
          }
          rows.push(formatValue(val, nextVal, dataFormat))
        }

        if (rows.length > 0) {
          try {
            await navigator.clipboard.writeText(rows.join('\t'))
            addLog(
              'SYS',
              skipped
                ? `Copied ${rows.length} items (${skipped} unread skipped)`
                : `Copied ${rows.length} items`
            )
          } catch (err) {
            console.error(err)
          }
        }
      }
    }
    window.addEventListener('keydown', handleKeyDown)
    return () => window.removeEventListener('keydown', handleKeyDown)
  }, [selection, monitorData, dataFormat, addLog])

  // --- Actions ---

  const scanPorts = useCallback(async () => {
    try {
      const list = await window.modbusAPI.scanSerialPorts()
      setPorts(list)
      setPortsScanned(true)
      setOperationError(null)
      if (list.length > 0 && !settings.serialPort) updateInfo('serialPort', list[0].path)
    } catch (e: unknown) {
      setPortsScanned(true)
      setOperationError(`Serial port scan: ${errMsg(e)}`)
      addLog('SYS', 'Scan Error', { detail: errMsg(e), level: 'error' })
    }
    // Depends on `settings.serialPort` alone, not the whole settings object:
    // the port is read only to decide whether to seed a default, and widening
    // the dependency would re-create this on every keystroke in the form.
  }, [settings.serialPort, addLog])

  // Populate the serial port menu when RTU is selected, including on launch.
  useEffect(() => {
    if (settings.mode === 'RTU') void scanPorts()
  }, [settings.mode, scanPorts])

  // Main pushes every link state change; read the current one on mount too, so
  // a renderer reload while connected shows the truth.
  const linkRef = useRef(link)
  useEffect(() => {
    const apply = (next: ModbusConnectionState): void => {
      const prev = linkRef.current
      linkRef.current = next
      if (next.state === 'lost' && prev.state !== 'lost') {
        setAutoRead(false)
        addLog('SYS', `Connection lost: ${next.reason ?? 'unknown reason'}`, { level: 'error' })
      }
      if (next.state === 'connected' && prev.state !== 'connected') {
        next.warnings?.forEach((w) => addLog('SYS', w, { level: 'error' }))
        // The connection fields are locked while connecting, so they name the
        // device just connected (also after a renderer reload while connected).
        setLinkDevice(deviceKeyRef.current)
      }
      setLink(next)
    }
    const unsubscribe = window.modbusAPI.onConnectionState(apply)
    window.modbusAPI.getConnectionState().then(apply, () => undefined)
    return unsubscribe
  }, [addLog])

  const handleConnect = async () => {
    if (connected) {
      // Disconnect is never ignored, even while a request is in flight: main's
      // mutex queues it behind that request, and the epoch bump discards the
      // request's late result.
      if (disconnectingRef.current) return
      disconnectingRef.current = true
      linkEpochRef.current++
      execQueuedRef.current = null
      setExecQueued(false)
      setAutoRead(false)
      setDisconnecting(true)
      setConnError(null)
      setOperationError(null)
      try {
        await minDelay(window.modbusAPI.disconnect())
        addLog('SYS', 'Disconnected')
      } catch (e: unknown) {
        addLog('SYS', 'Disconnect Error', { detail: errMsg(e), level: 'error' })
      } finally {
        disconnectingRef.current = false
        setDisconnecting(false)
      }
      return
    }

    if (busyRef.current || disconnectingRef.current) return
    busyRef.current = true
    setSending(true)
    setConnError(null)
    setOperationError(null)
    try {
      if (settings.mode === 'RTU' && !settings.serialPort) {
        setConnError('Select a serial port before connecting.')
        return
      }
      await minDelay(window.modbusAPI.connect(settings))
      setConnError(null)
      addLog('SYS', `Connected (Timeout: ${settings.timeout}ms)`)
    } catch (e: unknown) {
      setConnError(errMsg(e))
      addLog('SYS', 'Connection Error', { detail: errMsg(e), level: 'error' })
    } finally {
      busyRef.current = false
      setSending(false)
    }
  }

  const handleRead = async (silent = false) => {
    if (busyRef.current || disconnectingRef.current) return
    busyRef.current = true
    pollInFlightRef.current = silent
    const epoch = linkEpochRef.current
    try {
      // The field holds a DISPLAY address; the wire wants it without the base.
      const addrNum = toWireAddress(address, addrFormat, addrBase)
      let fcNum = parseFC(effectiveFc)
      if (!customFcMode && ![1, 2, 3, 4].includes(fcNum)) fcNum = 3
      const count = parseCount(countParam)
      const rangeError = getReadRangeError(fcNum, addrNum, count)
      if (rangeError) throw new Error(rangeError)
      if (rtuBroadcast) throw new Error(RTU_BROADCAST_READ)

      if (!silent) setSending(true)
      const execute = async () => {
        const res = await window.modbusAPI.read({
          functionCode: fcNum,
          address: addrNum,
          count
        })
        // The link was disconnected while this read was queued or in flight.
        if (epoch !== linkEpochRef.current) return
        // A reply with the wrong number of values is not a successful read.
        if (res.length !== count) {
          throw new Error(`Device returned ${res.length} values for a request of ${count}`)
        }
        const numValues = res.map((v) => (typeof v === 'boolean' ? (v ? 1 : 0) : v))
        setSelection(null)
        // Don't replace newer local edits or a newly selected range with a late response.
        const discarded =
          monitorDataRef.current === monitorData ? (monitorData?.editedAddresses.length ?? 0) : 0
        setMonitorData((prev) =>
          prev === monitorData
            ? {
                startAddr: addrNum,
                values: numValues,
                editedAddresses: [],
                source: { fc: fcNum, at: Date.now() }
              }
            : prev
        )
        if (discarded > 0) addLog('SYS', `Discarded ${discarded} pending edits`)
        if (!silent)
          addLog(
            'SYS',
            `Read ${res.length} items from ${formatAddress(addrNum, addrFormat, addrBase)}`
          )
      }
      await (silent ? execute() : minDelay(execute()))
      if (epoch === linkEpochRef.current) setOperationError(null)
    } catch (e: unknown) {
      if (epoch === linkEpochRef.current) {
        setOperationError(`Read failed: ${errMsg(e)}`)
        addLog('SYS', 'Read Error', { detail: errMsg(e), level: 'error' })
      }
    } finally {
      busyRef.current = false
      pollInFlightRef.current = false
      if (!silent) setSending(false)
      const queued = execQueuedRef.current
      if (queued) {
        execQueuedRef.current = null
        setExecQueued(false)
        // Run the press only if Exec still means what it meant when pressed.
        const changed = intentChange(queued, execIntentRef.current())
        if (changed) addLog('SYS', `Queued Exec dropped: ${changed} while it waited; nothing sent`)
        else mainActionRef.current()
      }
    }
  }

  const handleWrite = async () => {
    if (busyRef.current || disconnectingRef.current || !monitorData) return
    busyRef.current = true
    const snapshot = monitorData
    const epoch = linkEpochRef.current
    try {
      const startAddr = toWireAddress(address, addrFormat, addrBase)
      const count = parseCount(countParam)
      const fcNum = parseFC(effectiveFc)
      const rangeError = getWriteRangeError(fcNum, startAddr, count)
      if (rangeError) throw new Error(rangeError)

      // Only cells the user edited go on the wire. Writing the whole range
      // would also send unread zeros and stale values to the device.
      const edited = snapshot.editedAddresses
        .filter((a) => a >= startAddr && a < startAddr + count)
        .sort((a, b) => a - b)
      if (edited.length === 0) throw new Error('No edited cells to write')

      // One request per contiguous run of edited addresses.
      const runs: number[][] = []
      for (const a of edited) {
        const run = runs[runs.length - 1]
        if (run && a === run[run.length - 1] + 1) run.push(a)
        else runs.push([a])
      }
      const runLabel = (run: number[]): string =>
        run.length === 1
          ? formatAddress(run[0], addrFormat, addrBase)
          : `${formatAddress(run[0], addrFormat, addrBase)}–${formatAddress(run[run.length - 1], addrFormat, addrBase)}`

      setSending(true)
      const execute = async () => {
        const writeFC = fcNum

        // Coil codes exchange booleans; register codes exchange 16-bit words.
        const isCoil = COIL_CODES.includes(writeFC)
        // 0x05 and 0x06 carry a single value; 0x0F and 0x10 carry arrays.
        const single = writeFC === 5 || writeFC === 6

        const written = new Map<number, number>()
        const doneRuns: string[] = []
        // Main reports an RTU slave-0 write as a broadcast: sent, no reply awaited.
        let broadcastSent = false
        // A broadcast run whose send was not confirmed: it may have reached the
        // devices. Its edits stay pending, and no further run is sent.
        let uncertainRun: { label: string; reason: string } | null = null
        // Clear the edit flag only where the cell still holds what was sent, so
        // an edit made while the request was in flight stays pending.
        const clearWritten = (): void =>
          setMonitorData((prev) =>
            prev
              ? {
                  ...prev,
                  editedAddresses: prev.editedAddresses.filter(
                    (a) => written.get(a) !== prev.values[a - prev.startAddr]
                  )
                }
              : prev
          )

        for (const run of runs) {
          const words = run.map((a) => snapshot.values[a - snapshot.startAddr] ?? 0)
          const payload: number[] | boolean[] = isCoil ? words.map((v) => v !== 0) : words
          try {
            const result = await window.modbusAPI.write({
              functionCode: writeFC,
              address: run[0],
              values: single ? payload[0] : payload
            })
            if (result?.uncertain) {
              uncertainRun = { label: runLabel(run), reason: result.uncertain }
              break
            }
            if (result?.broadcast) broadcastSent = true
          } catch (e: unknown) {
            clearWritten()
            const pending = edited.length - written.size
            throw new Error(
              doneRuns.length
                ? `${errMsg(e)} (wrote ${doneRuns.join(', ')}; ${pending} edited cells still pending)`
                : errMsg(e)
            )
          }
          run.forEach((a, i) => written.set(a, words[i]))
          doneRuns.push(runLabel(run))
        }
        clearWritten()
        if (uncertainRun) {
          // Not a plain failure: the devices may have applied it. The edits
          // stay pending so the operator decides whether to broadcast again.
          // The guidance comes first and the technical reason last: the status
          // strip is one line and truncates, so its visible part must carry it.
          const msg =
            `Broadcast to ${uncertainRun.label} may have reached the devices. ` +
            'Its edits stay pending; Exec again only to broadcast them a second time' +
            (doneRuns.length ? ` (sent ${doneRuns.join(', ')} first)` : '') +
            `. Reason: ${uncertainRun.reason}`
          setOperationError(msg)
          addLog('SYS', 'Broadcast may have been sent', { detail: msg, level: 'error' })
          return
        }
        addLog(
          'SYS',
          broadcastSent
            ? `Broadcast sent to ${doneRuns.join(', ')} (no reply expected)`
            : `Write OK to ${doneRuns.join(', ')}`
        )
        setOperationError(null)

        // Auto Refresh. A broadcast has no device to read back from.
        if (connected && !broadcastSent && WRITE_CODES.includes(writeFC)) {
          // Read back with the matching read code so the refresh looks at the
          // same address space that was just written.
          const readFc = COIL_CODES.includes(writeFC) ? 1 : 3
          try {
            const refreshRes = await window.modbusAPI.read({
              functionCode: readFc,
              address: startAddr,
              count
            })
            // The link was disconnected while the read-back was in flight.
            if (epoch !== linkEpochRef.current) return
            // Same rule as a normal read: a short reply is not merged.
            if (refreshRes.length !== count) {
              throw new Error(
                `Device returned ${refreshRes.length} values for a request of ${count}`
              )
            }
            const refreshValues = refreshRes.map((v) => (typeof v === 'boolean' ? (v ? 1 : 0) : v))
            setMonitorData((prev) => {
              if (!prev) return null
              const nextVals = [...prev.values]
              refreshValues.forEach((val, i) => {
                const idx = startAddr - prev.startAddr + i
                if (
                  idx >= 0 &&
                  idx < nextVals.length &&
                  !prev.editedAddresses.includes(startAddr + i)
                )
                  nextVals[idx] = val
              })
              return { ...prev, values: nextVals }
            })
          } catch (e: unknown) {
            setOperationError(`Write succeeded; read-back failed: ${errMsg(e)}`)
            addLog('SYS', 'Write succeeded; read-back failed', {
              detail: errMsg(e),
              level: 'error'
            })
          }
        }
      }
      await minDelay(execute())
    } catch (e: unknown) {
      setOperationError(`Write failed: ${errMsg(e)}`)
      addLog('SYS', 'Write Error', { detail: errMsg(e), level: 'error' })
    } finally {
      busyRef.current = false
      setSending(false)
      // One confirmation covers one broadcast attempt.
      setBroadcastConfirmed(false)
    }
  }

  const handleMainAction = () => {
    if (!connected || disconnectingRef.current) return
    if (busyRef.current) {
      // A silent poll is in flight: run this press as soon as it finishes
      // (latest press wins) instead of dropping it.
      if (pollInFlightRef.current) {
        execQueuedRef.current = execIntentRef.current()
        setExecQueued(true)
      }
      return
    }
    if (isWrite && writeRangeError) {
      setOperationError(`Write failed: ${writeRangeError}`)
      addLog('SYS', 'Write Error', { detail: writeRangeError, level: 'error' })
      return
    }
    if (broadcastWrite && !broadcastConfirmed) {
      const msg = 'Confirm the broadcast first: slave ID 0 reaches every device on the bus'
      setOperationError(`Write not sent: ${msg}`)
      addLog('SYS', 'Write not sent', { detail: msg, level: 'error' })
      return
    }
    if (isWrite) handleWrite()
    else handleRead(false)
  }

  useEffect(() => {
    mainActionRef.current = handleMainAction
    execIntentRef.current = () => ({
      write: isWrite,
      fc: fcNum,
      address: writeAddress,
      count: writeCount,
      edits: isWrite ? editsKey : ''
    })
  })

  const toggleAddrFormat = () => {
    // Converts the radix of the DISPLAY value only. The base offset is a plain
    // decimal number and does not move with it.
    const currentBase = addrFormat === 'HEX' ? 16 : 10
    const val = parseInt(address, currentBase)
    const nextFmt = addrFormat === 'HEX' ? 'DEC' : 'HEX'
    setAddrFormat(nextFmt)
    setAddress(!isNaN(val) ? val.toString(nextFmt === 'HEX' ? 16 : 10).toUpperCase() : '0')
  }

  const changeAddrBase = (base: number): void => {
    if (base === addrBase) return
    setAddrBase(base)
    const wire = toWireAddress(address, addrFormat, base)
    addLog(
      'SYS',
      `Address base changed: Address ${address} now means wire ${Number.isNaN(wire) ? '—' : wire}`
    )
  }

  const updateInfo = <K extends keyof ConnectionSettings>(k: K, v: ConnectionSettings[K]): void =>
    setSettings((p) => ({ ...p, [k]: v }))
  const preventEnter = (e: React.KeyboardEvent) => {
    if (e.key === 'Enter') e.preventDefault()
  }

  // --- MEMOIZED GRID RENDER ---
  const gridContent = useMemo(() => {
    if (!monitorData) {
      return (
        <div className="flex h-full flex-col items-center justify-center text-faint">
          <div className="mb-3 text-[32px] opacity-30">⊞</div>
          <div className="text-[13px]">No Data Available</div>
        </div>
      )
    }

    const isPaired = PAIRED_FORMATS.includes(dataFormat)

    return (
      <div className={WIDE_FORMATS.includes(dataFormat) ? GRID_WIDE : GRID_NARROW}>
        {monitorData.values.map((val, idx) => {
          if (isPaired && idx % 2 !== 0) return null
          const currentAddr = monitorData.startAddr + idx

          let isSelected = false
          if (selection) {
            const low = Math.min(selection.start, selection.end)
            const high = Math.max(selection.start, selection.end)
            isSelected = idx >= low && idx <= high
          }

          return (
            <RegisterBlock
              key={currentAddr}
              index={idx}
              address={currentAddr}
              value={val}
              nextValue={monitorData.values[idx + 1]}
              format={dataFormat}
              addrFormat={addrFormat}
              addrBase={addrBase}
              isSelected={isSelected}
              onSelectionStart={handleSelectionStart}
              onSelectionEnter={handleSelectionEnter}
              onEdit={handleCellEdit}
              readOnly={cellsReadOnly}
            />
          )
        })}
      </div>
    )
  }, [
    monitorData,
    dataFormat,
    addrFormat,
    addrBase,
    selection,
    handleSelectionStart,
    handleSelectionEnter,
    handleCellEdit,
    cellsReadOnly
  ])
  return (
    <div className="flex h-full w-full flex-col bg-background">
      <TitleBar>
        <AppSettings
          addrBase={addrBase}
          setAddrBase={changeAddrBase}
          themePreference={themePreference}
          setThemePreference={setThemePreference}
          autoReadInterval={autoReadInterval}
          setAutoReadInterval={setAutoReadInterval}
        />
      </TitleBar>

      {/* Everything below the title bar keeps the page padding. */}
      <div className="flex min-h-0 flex-1 flex-col gap-2 p-2">
        <div className="shrink-0 overflow-hidden rounded-lg border bg-card">
          {/* 1. Settings */}
          <SettingsBar
            settings={settings}
            updateInfo={updateInfo}
            ports={ports}
            portsScanned={portsScanned}
            scanPorts={scanPorts}
            connected={connected}
            sending={sending}
            disconnecting={disconnecting}
            linkLost={link.state === 'lost'}
            connError={connError}
            onConnect={handleConnect}
            preventEnter={preventEnter}
          />

          {/* 2. Commands */}
          <CommandBar
            customFcMode={customFcMode}
            setCustomFcMode={setCustomFcMode}
            standardFc={standardFc}
            setStandardFc={setStandardFc}
            customFcValue={customFcValue}
            setCustomFcValue={setCustomFcValue}
            customDirection={customDirection}
            rtuBroadcast={rtuBroadcast}
            broadcastConfirmed={broadcastConfirmed}
            setBroadcastConfirmed={setBroadcastConfirmed}
            setCustomDirection={setCustomDirection}
            editedCount={monitorData?.editedAddresses.length ?? 0}
            address={address}
            setAddress={setAddress}
            countParam={countParam}
            setCountParam={setCountParam}
            autoRead={autoRead}
            autoReadInterval={autoReadInterval}
            setAutoRead={setAutoRead}
            addrFormat={addrFormat}
            toggleAddrFormat={toggleAddrFormat}
            addrBase={addrBase}
            effectiveFc={effectiveFc}
            writeMode={isWrite}
            connected={connected}
            sending={sending || disconnecting}
            execQueued={execQueued}
            operationError={connError ?? operationError}
            onMainAction={handleMainAction}
          />
        </div>

        {/* 3. Data Monitor — `gridContent` is passed as a child rather than built
            inside DataMonitor, for two reasons. Building it there would re-derive
            the whole grid whenever the format-toggle row re-renders; and a
            memoized ELEMENT passed as a child keeps its referential identity, so
            React bails out of reconciling the entire grid subtree when this
            parent re-renders for an unrelated reason. Do not "tidy" this inward. */}
        <DataMonitor
          dataFormat={dataFormat}
          setDataFormat={setDataFormat}
          expanded={showLogs}
          writeMode={isWrite}
          source={monitorData?.source ?? null}
        >
          {gridContent}
        </DataMonitor>

        {/* 4. Logs */}
        <LogPane
          logs={logs}
          showLogs={showLogs}
          setShowLogs={setShowLogs}
          showRawLog={showRawLog}
          setShowRawLog={setShowRawLog}
          onClear={() => setLogs([])}
          listRef={logListRef}
          onListScroll={handleLogScroll}
        />
      </div>
    </div>
  )
}

export default ModbusDebugger
