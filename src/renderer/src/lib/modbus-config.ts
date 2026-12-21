import { ConnectionSettings } from '../../../modbus/modbus'

// --- Constants ---
export const STORAGE_KEY = 'modbus_debugger_config'
export const MAX_LOG_ENTRIES = 1000
export const DEFAULT_AUTO_READ_INTERVAL = 1000

export const BAUD_RATES = [1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200]

export const DEFAULT_SETTINGS: ConnectionSettings = {
  mode: 'RTU',
  slaveId: 1,
  timeout: 1000,
  ipAddress: '127.0.0.1',
  port: 502,
  serialPort: '',
  baudRate: 115200,
  dataBits: 8,
  parity: 'none',
  stopBits: 1
}

// --- Types ---
export interface LogItem {
  id: number
  /** HH:MM:SS.mmm */
  time: string
  dir: 'TX' | 'RX' | 'SYS'
  /** `error` marks a failure; it is shown in the destructive tone. */
  level: 'info' | 'error'
  msg: string
  detail?: string
}

export type DataFormat = 'BIN' | 'HEX' | 'UINT16' | 'SINT16' | 'UINT32' | 'FLOAT' | 'ASCII'
export type AddressFormat = 'HEX' | 'DEC'

export interface SavedConfig {
  settings: ConnectionSettings
  standardFc: string
  customFcValue: string
  address: string
  addrFormat: AddressFormat
  /**
   * Display offset. The Address field and every grid label show
   * `wireAddress + addrBase`; what goes on the wire is `typed - addrBase`.
   * 0 means the field IS the protocol address. Always decimal, whatever radix
   * the address field is in, because it is an offset rather than an address.
   */
  addrBase: number
  countParam: string
  dataFormat: DataFormat
  customFcMode: boolean
  autoReadInterval: number
  showRawLog: boolean
}

// --- Helpers ---

/** Formats renamed after the first release, mapped to their current names. */
const LEGACY_FORMATS: Record<string, DataFormat> = {
  DEC_U: 'UINT16',
  DEC_S: 'SINT16'
}

/** Shortest auto-read interval accepted, in ms. */
export const MIN_AUTO_READ_INTERVAL = 50
const MAX_TIMER_MS = 2147483647

const DATA_FORMATS: DataFormat[] = ['BIN', 'HEX', 'UINT16', 'SINT16', 'UINT32', 'FLOAT', 'ASCII']

const defaultConfig = (): SavedConfig => ({
  settings: { ...DEFAULT_SETTINGS },
  standardFc: '3',
  customFcValue: '',
  address: '0',
  addrFormat: 'DEC',
  addrBase: 0,
  countParam: '10',
  dataFormat: 'UINT16',
  customFcMode: false,
  autoReadInterval: DEFAULT_AUTO_READ_INTERVAL,
  showRawLog: false
})

const isInt = (v: unknown, min: number, max: number): v is number =>
  typeof v === 'number' && Number.isInteger(v) && v >= min && v <= max

const isRecord = (v: unknown): v is Record<string, unknown> =>
  typeof v === 'object' && v !== null && !Array.isArray(v)

/** Each connection field is checked on its own; a bad one falls back alone. */
const loadSettings = (raw: unknown): ConnectionSettings => {
  const d = DEFAULT_SETTINGS
  const r = isRecord(raw) ? raw : {}
  return {
    mode: r.mode === 'RTU' || r.mode === 'TCP' ? r.mode : d.mode,
    slaveId: isInt(r.slaveId, 0, 255) ? r.slaveId : d.slaveId,
    timeout: isInt(r.timeout, 1, MAX_TIMER_MS) ? r.timeout : d.timeout,
    ipAddress: typeof r.ipAddress === 'string' ? r.ipAddress : d.ipAddress,
    port: isInt(r.port, 1, 65535) ? r.port : d.port,
    serialPort: typeof r.serialPort === 'string' ? r.serialPort : d.serialPort,
    baudRate: isInt(r.baudRate, 1, Number.MAX_SAFE_INTEGER) ? r.baudRate : d.baudRate,
    dataBits: r.dataBits === 7 || r.dataBits === 8 ? r.dataBits : d.dataBits,
    parity: r.parity === 'none' || r.parity === 'even' || r.parity === 'odd' ? r.parity : d.parity,
    stopBits: r.stopBits === 1 || r.stopBits === 2 ? r.stopBits : d.stopBits
  }
}

/**
 * Load the saved config, validating every field with its own fallback, so one
 * corrupt or hand-edited value cannot reach the UI or the wire. Always returns
 * fresh objects; the defaults are never shared.
 */
export const loadConfig = (): SavedConfig => {
  const config = defaultConfig()
  try {
    const saved = localStorage.getItem(STORAGE_KEY)
    if (!saved) return config
    const parsed: unknown = JSON.parse(saved)
    if (!isRecord(parsed)) return config
    const str = (v: unknown, fallback: string): string => (typeof v === 'string' ? v : fallback)
    const bool = (v: unknown, fallback: boolean): boolean => (typeof v === 'boolean' ? v : fallback)
    // DEC_U/DEC_S were renamed to UINT16/SINT16. A config saved under the
    // old names would otherwise select nothing and render every cell blank.
    const format =
      typeof parsed.dataFormat === 'string'
        ? (LEGACY_FORMATS[parsed.dataFormat] ?? parsed.dataFormat)
        : undefined
    return {
      settings: loadSettings(parsed.settings),
      standardFc: FUNCTION_CODES.some((fc) => fc.value === parsed.standardFc)
        ? (parsed.standardFc as string)
        : config.standardFc,
      customFcValue: str(parsed.customFcValue, config.customFcValue),
      address: str(parsed.address, config.address),
      addrFormat:
        parsed.addrFormat === 'HEX' || parsed.addrFormat === 'DEC'
          ? parsed.addrFormat
          : config.addrFormat,
      // `addrBase` post-dates the first schema, so an old config has no key.
      addrBase: isInt(parsed.addrBase, 0, Number.MAX_SAFE_INTEGER)
        ? parsed.addrBase
        : config.addrBase,
      countParam: str(parsed.countParam, config.countParam),
      dataFormat: DATA_FORMATS.includes(format as DataFormat)
        ? (format as DataFormat)
        : config.dataFormat,
      customFcMode: bool(parsed.customFcMode, config.customFcMode),
      autoReadInterval: isInt(parsed.autoReadInterval, MIN_AUTO_READ_INTERVAL, MAX_TIMER_MS)
        ? parsed.autoReadInterval
        : config.autoReadInterval,
      showRawLog: bool(parsed.showRawLog, config.showRawLog)
    }
  } catch (e) {
    console.error('Failed to load config:', e)
    return config
  }
}

/**
 * The eight standard function codes, ascending.
 *
 * `value` stays DECIMAL because that is what `standardFc` has always held and
 * what existing saved configs contain; only the label is hex. All eight are
 * already implemented in `src/modbus/modbus-client.ts` — this list is what
 * exposes them.
 */
export interface FunctionCode {
  /** Decimal, as stored. */
  value: string
  /** `0x01`-style label. */
  label: string
  name: string
  kind: 'read' | 'write'
  /** Coil-oriented codes exchange booleans rather than 16-bit words. */
  coil: boolean
}

export const FUNCTION_CODES: FunctionCode[] = [
  { value: '1', label: '0x01', name: 'Read Coils', kind: 'read', coil: true },
  { value: '2', label: '0x02', name: 'Read Discrete Inputs', kind: 'read', coil: true },
  { value: '3', label: '0x03', name: 'Read Holding Registers', kind: 'read', coil: false },
  { value: '4', label: '0x04', name: 'Read Input Registers', kind: 'read', coil: false },
  { value: '5', label: '0x05', name: 'Write Single Coil', kind: 'write', coil: true },
  { value: '6', label: '0x06', name: 'Write Single Register', kind: 'write', coil: false },
  { value: '15', label: '0x0F', name: 'Write Multiple Coils', kind: 'write', coil: true },
  { value: '16', label: '0x10', name: 'Write Multiple Registers', kind: 'write', coil: false }
]

export const WRITE_CODES = [5, 6, 15, 16]
export const COIL_CODES = [1, 2, 5, 15]
