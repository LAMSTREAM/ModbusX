import type { ConnectionSettings } from '../../../modbus/modbus'
import type { AddressFormat, DataFormat } from './modbus-config'

export const minDelay = async <T>(promise: Promise<T>, ms = 200): Promise<T> => {
  const [res] = await Promise.all([promise, new Promise((r) => setTimeout(r, ms))])
  return res
}

/**
 * Render a WIRE address for display, shifted by the user's base offset.
 *
 * `base` is added, not subtracted: callers hold protocol addresses and the user
 * reads offset ones. The inverse (display -> wire) lives in `toWireAddress`.
 */
export const formatAddress = (addr: number, fmt: AddressFormat, base = 0): string => {
  const shown = addr + base
  return fmt === 'HEX' ? `${shown.toString(16).toUpperCase().padStart(4, '0')}` : shown.toString()
}

/**
 * Parse what the user typed into a wire address, undoing the base offset.
 * The WHOLE text must be a number in the current radix (DEC digits, or HEX
 * digits with an optional 0x); anything else, such as "1e3" or "12G4", is NaN,
 * which the caller checks before sending anything.
 */
export const toWireAddress = (text: string, fmt: AddressFormat, base = 0): number => {
  const s = String(text).trim()
  if (fmt === 'HEX') {
    if (!/^(0x)?[0-9a-f]+$/i.test(s)) return NaN
    return parseInt(s.replace(/^0x/i, ''), 16) - base
  }
  if (!/^\d+$/.test(s)) return NaN
  return parseInt(s, 10) - base
}

/** Count text: decimal digits only, otherwise NaN ("1e1" is not a count). */
export const parseCount = (text: string): number => {
  const s = String(text).trim()
  return /^\d+$/.test(s) ? parseInt(s, 10) : NaN
}

export interface ConnectionFieldErrors {
  slaveId?: string
  timeout?: string
  port?: string
}

/** Field-level checks the Connect button waits on; main repeats them. */
export const getConnectionFieldErrors = (settings: ConnectionSettings): ConnectionFieldErrors => {
  const isInt = (v: unknown, min: number, max: number): boolean =>
    typeof v === 'number' && Number.isInteger(v) && v >= min && v <= max
  const errors: ConnectionFieldErrors = {}
  if (!isInt(settings.slaveId, 0, 255)) errors.slaveId = 'Slave ID must be an integer 0-255'
  if (!isInt(settings.timeout, 1, 2147483647))
    errors.timeout = 'Timeout must be a whole number of at least 1 ms'
  if (settings.mode === 'TCP' && !isInt(settings.port, 1, 65535))
    errors.port = 'Port must be an integer 1-65535'
  return errors
}

/**
 * The message as main wrote it. Electron prefixes a rejected invoke with
 * "Error invoking remote method '<channel>': <Name>Error: "; strip that once.
 */
export const errMsg = (e: unknown): string =>
  (e instanceof Error ? e.message : String(e)).replace(
    /^Error invoking remote method '[^']+': (?:[A-Za-z]*Error: )?/,
    ''
  )

// Robust Buffer Handling: Handles Uint8Array, Array, and Electron IPC Buffer objects
export const buf2hex = (input: unknown) => {
  if (!input) return ''

  let arr: Iterable<number> | ArrayLike<number> = []

  if (input instanceof Uint8Array || Array.isArray(input)) {
    arr = input as ArrayLike<number>
  } else if (typeof input === 'object') {
    const { data } = input as { data?: unknown }
    if (Array.isArray(data)) {
      // Electron IPC serialized Buffer: { type: 'Buffer', data: [...] }
      arr = data as number[]
    } else {
      // Array-like objects
      arr = Array.from(input as ArrayLike<number>)
    }
  }

  return Array.from(arr)
    .map((b) => (b as number).toString(16).padStart(2, '0').toUpperCase())
    .join(' ')
}

/**
 * Function code text: `0x` plus one or two hex digits, or up to three decimal
 * digits. Anything else is NaN, so "6A" is refused instead of being read as 6
 * (a write code) by a lenient parseInt.
 */
export const parseFC = (input: string): number => {
  const s = String(input).trim()
  if (/^0x[0-9a-f]{1,2}$/i.test(s)) return parseInt(s.slice(2), 16)
  if (/^\d{1,3}$/.test(s)) return parseInt(s, 10)
  return NaN
}

export const fcHex = (fc: number): string => `0x${fc.toString(16).toUpperCase().padStart(2, '0')}`

/** Codes that change device state; a read must never send them. */
const READ_REFUSED_CODES = [5, 6, 15, 16, 22, 23]

/**
 * Public codes whose request PDU is not the generic custom layout (read:
 * `[address][count]`; write: `[address][count][byteCount][words]`). Sent as a
 * custom code they would be misframed: 0x08 would take the address as a
 * diagnostics sub-function (0x0001 restarts the device, 0x0004 silences it),
 * 0x16/0x17 would write the wrong value or register. Refused in both
 * directions; main repeats this list (`modbus-client.ts`).
 */
const OWN_LAYOUT_CODES: Record<number, string> = {
  0x07: 'Read Exception Status',
  0x08: 'Diagnostics',
  0x0b: 'Get Comm Event Counter',
  0x0c: 'Get Comm Event Log',
  0x11: 'Report Server ID',
  0x14: 'Read File Record',
  0x15: 'Write File Record',
  0x16: 'Mask Write Register',
  0x17: 'Read/Write Multiple Registers',
  0x18: 'Read FIFO Queue',
  0x2b: 'Encapsulated Interface Transport'
}

/**
 * A code used against its direction (a write code for a read, or 1-4 for a
 * write), or a public code this app cannot frame.
 */
export const getDirectionError = (fc: number, write: boolean): string | null => {
  if (!Number.isInteger(fc)) return null
  const own = OWN_LAYOUT_CODES[fc]
  if (own) return `${fcHex(fc)} (${own}) has its own request layout and is not supported`
  if (!write && READ_REFUSED_CODES.includes(fc)) return `${fcHex(fc)} is a write function code`
  if (write && fc >= 1 && fc <= 4) return `${fcHex(fc)} is a read function code`
  return null
}

/** Validate a single read, including custom register responses. */
export const getReadRangeError = (fc: number, address: number, count: number): string | null => {
  if (!Number.isInteger(fc) || fc < 1 || fc > 0x7f) return 'Invalid function code (1–127)'
  const directionError = getDirectionError(fc, false)
  if (directionError) return directionError
  if (!Number.isInteger(address) || address < 0 || address > 0xffff)
    return 'Read address must be between 0 and 0xFFFF'
  if (!Number.isInteger(count) || count < 1) return 'Count must be a positive integer'
  // A register reply (standard or custom) must fit the 253-byte PDU: 125 registers.
  const maxCount = fc <= 2 ? 2000 : 125
  if (count > maxCount) return `Max ${maxCount} per read`
  if (address + count > 0x10000) return 'Read range extends beyond 0xFFFF'
  return null
}

/** Validate before sending a write. */
export const getWriteRangeError = (fc: number, address: number, count: number): string | null => {
  if (!Number.isInteger(fc) || fc < 1 || fc > 0x7f) return 'Invalid function code (1–127)'
  const directionError = getDirectionError(fc, true)
  if (directionError) return directionError
  if (!Number.isInteger(address) || address < 0 || address > 0xffff)
    return 'Write address must be between 0 and 0xFFFF'
  if (!Number.isInteger(count) || count < 1) return 'Count must be a positive integer'

  // Custom writes use the 0x10 layout ([address][count][byteCount][words]), so
  // the 253-byte PDU limit allows 123 words, as for 0x10.
  const maxCount = fc === 5 || fc === 6 ? 1 : fc === 15 ? 1968 : 123
  if (count > maxCount) return `Max ${maxCount} per write`
  if (address + count > 0x10000) return 'Write range extends beyond 0xFFFF'
  return null
}

const isPrintable = (b: number): boolean => b > 31 && b < 127

/**
 * Stand-in for a non-printable byte in ASCII cells. It must lie outside
 * 0x00-0xFF so it can never collide with a real byte: the old '.' read back as
 * 0x2E, which turned NUL padding into dots on write.
 */
const NON_PRINTABLE = '∙'

/**
 * Shortest decimal text that reads back as exactly this float32, so the cell
 * shows every digit the register holds and nothing it does not: 50.01 stays
 * "50.01" (not "50.00999832") and 0.12345678 is not cut to "0.1235". Nine
 * significant digits always identify a float32; most values need far fewer.
 */
const formatFloat32 = (x: number): string => {
  if (!Number.isFinite(x)) return String(x)
  let n = x
  for (let p = 1; p <= 9; p++) {
    n = Number(x.toPrecision(p))
    if (Math.fround(n) === x) break
  }
  return String(n)
}

/** Shown for a register that was never read, or a pair missing its second half. */
export const UNREAD = '--'

export const formatValue = (
  value: number | null,
  nextValue: number | null | undefined,
  format: DataFormat
): string => {
  if (value === null) return UNREAD
  if ((format === 'UINT32' || format === 'FLOAT') && nextValue == null) return UNREAD
  switch (format) {
    case 'HEX':
      return `0x${value.toString(16).toUpperCase().padStart(4, '0')}`
    case 'SINT16':
      return (value > 32767 ? value - 65536 : value).toString()
    case 'BIN':
      return value.toString(2).padStart(16, '0')
    case 'UINT32': {
      const u32 = ((value << 16) | (nextValue ?? 0)) >>> 0
      return u32.toString()
    }
    case 'FLOAT': {
      const buf = new ArrayBuffer(4)
      const view = new DataView(buf)
      view.setUint16(0, value, false)
      view.setUint16(2, nextValue ?? 0, false)
      return formatFloat32(view.getFloat32(0, false))
    }
    case 'ASCII': {
      const hi = (value >> 8) & 0xff
      const lo = value & 0xff
      return (
        (isPrintable(hi) ? String.fromCharCode(hi) : NON_PRINTABLE) +
        (isPrintable(lo) ? String.fromCharCode(lo) : NON_PRINTABLE)
      )
    }
    case 'UINT16':
    default:
      return value.toString()
  }
}

/** Formats that occupy two consecutive registers. */
export const is32BitFormat = (f: DataFormat): boolean => f === 'UINT32' || f === 'FLOAT'

/**
 * The inverse of `formatValue`: turn edited text back into register words.
 *
 * Returns one word for the 16-bit formats and two (big-endian, high word
 * first) for UINT32 and FLOAT, mirroring how `formatValue` reads them. Returns
 * null when the text cannot be represented, which the caller treats as "reject
 * the edit" rather than writing a garbage register.
 *
 * Every branch is deliberately paired with its `formatValue` case — if one
 * side gains a format the other has to, or a value will round-trip wrong.
 *
 * `prev` is the word being replaced. ASCII needs it because formatValue shows
 * every non-printable byte as NON_PRINTABLE, so that marker left in place
 * stands for the original byte (or NUL where the original was printable).
 */
export const parseValue = (text: string, format: DataFormat, prev = 0): number[] | null => {
  const s = text.trim()
  if (s === '') return null

  const u16 = (n: number): number[] | null =>
    Number.isFinite(n) && n >= 0 && n <= 0xffff ? [n] : null

  switch (format) {
    case 'HEX': {
      const body = s.toLowerCase().startsWith('0x') ? s.slice(2) : s
      if (!/^[0-9a-fA-F]+$/.test(body)) return null
      return u16(parseInt(body, 16))
    }
    case 'BIN': {
      const body = s.toLowerCase().startsWith('0b') ? s.slice(2) : s
      // Underscores and spaces are tolerated so a 16-digit string can be
      // typed in nibbles without being rejected.
      const bits = body.replace(/[\s_]/g, '')
      if (!/^[01]{1,16}$/.test(bits)) return null
      return u16(parseInt(bits, 2))
    }
    case 'SINT16': {
      if (!/^-?\d+$/.test(s)) return null
      const n = parseInt(s, 10)
      if (n < -32768 || n > 32767) return null
      return [n < 0 ? n + 0x10000 : n]
    }
    case 'ASCII': {
      // One register is exactly two bytes. A shorter string pads with NUL so
      // clearing a cell is expressible; anything longer would silently lose
      // characters, so it is rejected instead.
      const chars = Array.from(s)
      if (chars.length > 2) return null
      const prevBytes = [(prev >> 8) & 0xff, prev & 0xff]
      const [hi, lo] = prevBytes.map((p, i) => {
        const c = chars[i]
        if (c === undefined) return 0
        if (c === NON_PRINTABLE) return isPrintable(p) ? 0 : p
        return c.charCodeAt(0)
      })
      if (hi > 0xff || lo > 0xff) return null
      return [(hi << 8) | lo]
    }
    case 'UINT32': {
      if (!/^\d+$/.test(s)) return null
      const n = Number(s)
      if (!Number.isFinite(n) || n < 0 || n > 0xffffffff) return null
      return [(n >>> 16) & 0xffff, n & 0xffff]
    }
    case 'FLOAT': {
      // A decimal float literal only: Number() would also take "0x10" and
      // "0b11", and a value beyond float32 range would store Infinity.
      if (!/^[+-]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?$/.test(s)) return null
      const view = new DataView(new ArrayBuffer(4))
      view.setFloat32(0, Number(s), false)
      if (!Number.isFinite(view.getFloat32(0, false))) return null
      return [view.getUint16(0, false), view.getUint16(2, false)]
    }
    case 'UINT16':
    default: {
      if (!/^\d+$/.test(s)) return null
      return u16(parseInt(s, 10))
    }
  }
}
