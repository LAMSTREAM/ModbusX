// modbus-raw.ts
//
// Raw Modbus transaction layer for custom function codes.
//
// `modbus-serial` cannot receive a custom-FC reply over a buffered RTU port:
// ports/rtubufferedport.js `write()` falls through to its `default:` branch for
// any unrecognised code and sets `_length = 0`, after which `onData` discards
// every byte because `0 < MIN_DATA_LENGTH`. Positive replies *and* exception
// replies are dropped, so the request can only ever time out.
//
// We therefore build and parse custom-FC frames ourselves, writing straight to
// the stream `modbus-serial` already owns. Standard function codes still go
// through the library.

import crc16 from 'modbus-serial/utils/crc16'
import { ModbusMode } from './modbus'

/** Minimum RTU reply: slave + fc + exception code + CRC16. */
const RTU_EXCEPTION_LENGTH = 5
const MBAP_LENGTH = 6

export interface RawTransactionOptions {
  slaveId: number
  functionCode: number
  /** PDU body — everything after the function code. */
  body: Uint8Array
  timeout: number
  /**
   * Silence that marks the end of a reply, in ms. Modbus specifies a 3.5-char
   * gap, which is ~2ms at 19200 baud — far below USB-serial scheduling jitter
   * (an FTDI latency timer defaults to 16ms). We take the larger of the
   * computed gap and a floor, and short-circuit as soon as the buffer forms a
   * CRC-valid frame, so a well-formed reply still returns promptly.
   */
  idleGapMs?: number
  /**
   * `'registers'`: the reply is `[slave][fc][byteCount][data][crc]` and, over
   * RTU, must be exactly that long. Without it (custom writes) the reply shape
   * is device-defined and the shortest CRC-valid frame is accepted.
   */
  expect?: 'registers'
}

export interface RawTransactionResult {
  /** The complete reply, CRC/MBAP stripped: [fc, ...body]. */
  pdu: Uint8Array
  /** The reply exactly as it arrived on the wire. */
  raw: Uint8Array
}

export class ModbusExceptionError extends Error {
  readonly modbusCode: number
  constructor(functionCode: number, code: number) {
    super(
      `Modbus exception ${code} (${exceptionText(code)}) for function code 0x${functionCode
        .toString(16)
        .toUpperCase()}`
    )
    this.name = 'ModbusExceptionError'
    this.modbusCode = code
  }
}

function exceptionText(code: number): string {
  switch (code) {
    case 0x01:
      return 'Illegal function'
    case 0x02:
      return 'Illegal data address'
    case 0x03:
      return 'Illegal data value'
    case 0x04:
      return 'Slave device failure'
    case 0x05:
      return 'Acknowledge'
    case 0x06:
      return 'Slave device busy'
    case 0x08:
      return 'Memory parity error'
    case 0x0a:
      return 'Gateway path unavailable'
    case 0x0b:
      return 'Gateway target failed to respond'
    default:
      return 'Unknown exception'
  }
}

/** Default end-of-frame silence for a given baud rate. */
export function defaultIdleGap(baudRate?: number): number {
  // A nominal Modbus character is 11 bits (start, 8 data, parity or a second
  // stop, stop). Parity plus two stop bits makes 12, which changes the result
  // only at 1200 baud; above that the 30 ms floor dominates.
  const charBits = 11
  const computed = baudRate ? Math.ceil((3.5 * charBits * 1000) / baudRate) : 0
  return Math.max(computed, 30)
}

const crcOf = (buf: Buffer): number => crc16(buf)

function rtuFrame(slaveId: number, functionCode: number, body: Uint8Array): Buffer {
  const frame = Buffer.alloc(2 + body.length + 2)
  frame.writeUInt8(slaveId & 0xff, 0)
  frame.writeUInt8(functionCode & 0xff, 1)
  Buffer.from(body).copy(frame, 2)
  frame.writeUInt16LE(crcOf(frame.subarray(0, frame.length - 2)), frame.length - 2)
  return frame
}

function rtuCrcValid(buf: Buffer): boolean {
  if (buf.length < 4) return false
  return buf.readUInt16LE(buf.length - 2) === crcOf(buf.subarray(0, buf.length - 2))
}

function tcpFrame(
  transactionId: number,
  slaveId: number,
  functionCode: number,
  body: Uint8Array
): Buffer {
  const frame = Buffer.alloc(MBAP_LENGTH + 2 + body.length)
  frame.writeUInt16BE(transactionId & 0xffff, 0)
  frame.writeUInt16BE(0, 2) // protocol id
  frame.writeUInt16BE(2 + body.length, 4) // unit id + fc + body
  frame.writeUInt8(slaveId & 0xff, 6)
  frame.writeUInt8(functionCode & 0xff, 7)
  Buffer.from(body).copy(frame, MBAP_LENGTH + 2)
  return frame
}

/** A duplex stream: a `SerialPort` or a `net.Socket`. */
export interface ByteStream {
  write(chunk: Buffer, callback?: (err?: Error | null) => void): boolean
  on(event: 'data', listener: (chunk: Buffer) => void): unknown
  on(event: 'close', listener: () => void): unknown
  removeListener(event: 'data', listener: (chunk: Buffer) => void): unknown
  removeListener(event: 'close', listener: () => void): unknown
}

let nextTransactionId = 1

/**
 * Send one custom-FC request and wait for its reply.
 *
 * Callers MUST serialise access to the stream — a raw transaction and a
 * library transaction cannot be in flight at the same time.
 */
export function rawTransaction(
  stream: ByteStream,
  mode: ModbusMode,
  options: RawTransactionOptions
): Promise<RawTransactionResult> {
  const { slaveId, functionCode, body, timeout, expect } = options
  const idleGap = options.idleGapMs ?? 30

  const transactionId = nextTransactionId++ & 0xffff
  const request =
    mode === 'TCP'
      ? tcpFrame(transactionId, slaveId, functionCode, body)
      : rtuFrame(slaveId, functionCode, body)

  return new Promise<RawTransactionResult>((resolve, reject) => {
    let buffer = Buffer.alloc(0)
    let settled = false
    let idleTimer: NodeJS.Timeout | null = null

    // RTU only: whether a leading adapter echo of the request was looked for,
    // and whether one was found and dropped.
    let echoChecked = mode === 'TCP'
    let echoStripped = false

    const cleanup = (): void => {
      if (idleTimer) clearTimeout(idleTimer)
      clearTimeout(timeoutTimer)
      stream.removeListener('data', onData)
      stream.removeListener('close', onClose)
    }

    const fail = (err: Error): void => {
      if (settled) return
      settled = true
      cleanup()
      reject(err)
    }

    const succeed = (raw: Buffer, pdu: Buffer): void => {
      if (settled) return
      settled = true
      cleanup()
      resolve({ raw: new Uint8Array(raw), pdu: new Uint8Array(pdu) })
    }

    // Interpret whatever we have. Returns true when the reply is complete.
    const tryParse = (final: boolean): boolean => {
      if (mode === 'TCP') {
        for (;;) {
          if (buffer.length < MBAP_LENGTH) return false
          if (buffer.readUInt16BE(2) !== 0) {
            fail(malformed(`protocol id ${buffer.readUInt16BE(2)}`))
            return true
          }
          // Length covers unit id + PDU: at least unit + fc.
          const declared = buffer.readUInt16BE(4)
          if (declared < 2) {
            fail(malformed(`MBAP length ${declared}`))
            return true
          }
          const total = MBAP_LENGTH + declared
          if (buffer.length < total) return false
          const raw = buffer.subarray(0, total)
          if (raw.readUInt16BE(0) !== transactionId) {
            // A late reply to an earlier request: drop it and keep waiting.
            buffer = buffer.subarray(total)
            continue
          }
          const pdu = raw.subarray(MBAP_LENGTH + 1) // strip MBAP + unit id
          const fc = pdu.readUInt8(0)
          if ((fc & 0x7f) !== (functionCode & 0x7f)) {
            fail(malformed(`function code 0x${fc.toString(16).toUpperCase()} in reply`))
            return true
          }
          if (fc & 0x80) {
            if (pdu.length < 2) fail(malformed('exception reply without an exception code'))
            else fail(new ModbusExceptionError(functionCode, pdu.readUInt8(1)))
            return true
          }
          succeed(raw, pdu)
          return true
        }
      }

      // --- RTU ---
      // An RS-485 adapter with local echo returns the request itself first.
      // It is CRC-valid with the right slave and FC, so drop an exact copy.
      if (!echoChecked) {
        if (buffer.length < request.length && request.subarray(0, buffer.length).equals(buffer)) {
          if (!final) return false
        } else {
          if (buffer.subarray(0, request.length).equals(request)) {
            buffer = buffer.subarray(request.length)
            echoStripped = true
          }
          echoChecked = true
        }
      }

      const fcByte = functionCode & 0xff
      if (buffer.length >= RTU_EXCEPTION_LENGTH) {
        // Exception replies are a fixed 5 bytes; check that shape first so a
        // rejection does not have to wait out the idle gap.
        const excCandidate = buffer.subarray(0, RTU_EXCEPTION_LENGTH)
        if (
          excCandidate.readUInt8(0) === (slaveId & 0xff) &&
          excCandidate.readUInt8(1) === (fcByte | 0x80) &&
          rtuCrcValid(excCandidate)
        ) {
          fail(new ModbusExceptionError(functionCode, excCandidate.readUInt8(2)))
          return true
        }
      }

      const fromSlave =
        buffer.length >= 2 &&
        buffer.readUInt8(0) === (slaveId & 0xff) &&
        buffer.readUInt8(1) === fcByte

      if (expect === 'registers') {
        // Register replies state their own length: slave + fc + count + data + CRC.
        if (fromSlave && buffer.length >= 3) {
          const expected = 3 + buffer.readUInt8(2) + 2
          if (buffer.length >= expected) {
            const candidate = buffer.subarray(0, expected)
            if (rtuCrcValid(candidate)) {
              succeed(candidate, candidate.subarray(1, candidate.length - 2))
            } else {
              fail(malformed(`bad CRC on a ${expected}-byte frame (${bufToHex(candidate)})`))
            }
            return true
          }
        }
      } else if (fromSlave) {
        // Custom writes: the reply shape is device-defined, so a complete
        // reply is the shortest CRC-valid prefix. Checking prefixes (rather
        // than only the whole buffer) tolerates trailing noise.
        for (let len = RTU_EXCEPTION_LENGTH; len <= buffer.length; len++) {
          const candidate = buffer.subarray(0, len)
          if (rtuCrcValid(candidate)) {
            succeed(candidate, candidate.subarray(1, candidate.length - 2))
            return true
          }
        }
      }

      // Only the copy of the request has arrived. The device's reply may still
      // follow it (an echoing adapter in front of a device slower than the idle
      // gap), so leave the verdict to the response timeout.
      if (echoStripped && buffer.length === 0) return false

      if (final) {
        fail(
          new Error(
            `Malformed reply for function code 0x${functionCode.toString(16).toUpperCase()}: ` +
              `${buffer.length} bytes, no valid CRC (${bufToHex(buffer)})`
          )
        )
        return true
      }
      return false
    }

    const malformed = (what: string): Error =>
      new Error(
        `Malformed reply for function code 0x${functionCode.toString(16).toUpperCase()}: ${what}`
      )

    // Nothing may throw out of a stream listener or timer: an exception there
    // is uncaught in the main process. Route any parse error to `fail`.
    const safeParse = (final: boolean): boolean => {
      try {
        return tryParse(final)
      } catch (err) {
        fail(malformed((err as Error)?.message ?? String(err)))
        return true
      }
    }

    const onData = (chunk: Buffer): void => {
      if (settled) return
      buffer = Buffer.concat([buffer, Buffer.from(chunk)])
      if (safeParse(false)) return
      if (idleTimer) clearTimeout(idleTimer)
      idleTimer = setTimeout(() => safeParse(true), idleGap)
    }

    const onClose = (): void => fail(new Error('Connection closed during request'))

    const timeoutTimer = setTimeout(() => {
      if (echoStripped && buffer.length === 0) {
        // An adapter echo and a device that answers with an exact copy look the
        // same on one line, so do not call it a malformed or missing reply.
        fail(
          new Error(
            `Only a copy of the function code 0x${functionCode.toString(16).toUpperCase()} request ` +
              'came back (adapter echo, or a device that replies with an exact copy). ' +
              (expect === 'registers'
                ? 'No register data was returned.'
                : 'The write may have been applied.')
          )
        )
        return
      }
      if (buffer.length > 0) {
        // Something came back but never formed a frame — say so, it is far more
        // actionable than a bare timeout.
        safeParse(true)
      }
      fail(
        new Error(
          `Timed out after ${timeout}ms waiting for function code 0x${functionCode
            .toString(16)
            .toUpperCase()} reply` + (buffer.length ? ` (partial: ${bufToHex(buffer)})` : '')
        )
      )
    }, timeout)

    stream.on('data', onData)
    stream.on('close', onClose)

    const writeFailed = (err: unknown): void =>
      fail(new Error(`Failed to write request: ${(err as Error)?.message ?? String(err)}`))
    try {
      // Serial and socket writes report failure asynchronously, through the callback.
      stream.write(request, (err) => {
        if (err) writeFailed(err)
      })
    } catch (err) {
      writeFailed(err)
    }
  })
}

/**
 * The frame was handed to the port but its transmission was not confirmed (an
 * error or no confirmation in time). It may have reached the bus, so the
 * caller must not report it as not sent.
 */
export class FrameMayHaveBeenSentError extends Error {}

/**
 * Send one RTU frame and expect no reply: a broadcast (slave 0), which no
 * device answers. Resolves once the frame has been handed to the port and,
 * where the stream supports it, transmitted (`drain`). A failure before the
 * frame reached the stream is a plain `Error`; any failure after it, including
 * no confirmation within `sendTimeoutMs`, is a `FrameMayHaveBeenSentError`.
 */
export function rawSendRtu(
  stream: ByteStream,
  options: Pick<RawTransactionOptions, 'slaveId' | 'functionCode' | 'body'>,
  sendTimeoutMs: number
): Promise<void> {
  const frame = rtuFrame(options.slaveId, options.functionCode, options.body)
  const drainable = stream as ByteStream & { drain?: (cb: (err?: Error | null) => void) => void }
  return new Promise<void>((resolve, reject) => {
    let settled = false
    const settle = (err?: Error): void => {
      if (settled) return
      settled = true
      clearTimeout(timer)
      if (err) reject(err)
      else resolve()
    }
    const mayHaveBeenSent = (err: unknown): void =>
      settle(new FrameMayHaveBeenSentError((err as Error)?.message ?? String(err)))
    // Armed before the write, so a callback that fires synchronously clears it.
    const timer = setTimeout(
      () =>
        mayHaveBeenSent(
          new Error(`the port did not confirm transmission within ${sendTimeoutMs} ms`)
        ),
      sendTimeoutMs
    )
    try {
      stream.write(frame, (err) => {
        if (err) return mayHaveBeenSent(err)
        if (typeof drainable.drain !== 'function') return settle()
        drainable.drain((drainErr) => (drainErr ? mayHaveBeenSent(drainErr) : settle()))
      })
    } catch (err) {
      // Thrown before the stream took the frame: nothing was sent.
      settle(new Error(`Failed to write request: ${(err as Error)?.message ?? String(err)}`))
    }
  })
}

function bufToHex(buf: Buffer | Uint8Array): string {
  return Buffer.from(buf).toString('hex').toUpperCase().replace(/(..)/g, '$1 ').trim()
}
