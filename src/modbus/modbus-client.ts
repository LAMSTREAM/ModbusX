import ModbusRTU from 'modbus-serial'
import { ModbusLogger } from './modbus-logger'
import {
  ConnectionSettings,
  ModbusConnectionState,
  ModbusReadParams,
  ModbusWriteParams,
  ModbusWriteResult,
  ModbusReadResult
} from './modbus'
import {
  ByteStream,
  defaultIdleGap,
  FrameMayHaveBeenSentError,
  rawSendRtu,
  rawTransaction,
  RawTransactionResult
} from './modbus-raw'

const STANDARD_READ_CODES = [0x01, 0x02, 0x03, 0x04]
const STANDARD_WRITE_CODES = [0x05, 0x06, 0x0f, 0x10]
/** Codes that change device state; a read must never put them on the wire. */
const WRITE_ONLY_CODES = [0x05, 0x06, 0x0f, 0x10, 0x16, 0x17]
/**
 * Public codes whose request PDU differs from the generic custom layouts, so
 * sending them as custom codes would misframe the request (0x08 would turn the
 * address into a diagnostics sub-function; 0x16/0x17 would write the wrong
 * value or register). Refused in both directions before any frame is built.
 * The renderer repeats this list (`lib/modbus-format.ts`).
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
const CLOSE_GRACE_MS = 2000
/**
 * Quiet time after an RTU broadcast before the next request, so every device
 * has finished applying it. The Modbus serial line guide puts the turnaround
 * delay at 100-200 ms; the upper end is used.
 */
const BROADCAST_TURNAROUND_MS = 200
/**
 * Added to a broadcast frame's wire time to bound its send: covers the OS and
 * USB-serial adapter latency before the port confirms transmission.
 */
const BROADCAST_SEND_MARGIN_MS = 1000
const DEFAULT_TIMEOUT_MS = 1000
/**
 * Floor for opening a link. The response timeout can be far shorter than a
 * TCP handshake or a USB-serial open, so it is not used alone.
 */
const CONNECT_DEADLINE_MIN_MS = 3000
const TRAFFIC_MONITOR_WARNING = 'Raw traffic monitor unavailable: modbus-serial internals changed'

type EventSource = {
  on(event: string, listener: (...args: unknown[]) => void): unknown
  removeListener(event: string, listener: (...args: unknown[]) => void): unknown
  once(event: string, listener: (...args: unknown[]) => void): unknown
}

/**
 * Serialises async work. `modbus-serial` keeps a single in-flight transaction
 * per client, so overlapping requests cross-talk: measured against real
 * hardware, 2 of 3 concurrent reads fail with "Timed out" even though the same
 * read succeeds on its own. Every public method funnels through here.
 */
class Mutex {
  private tail: Promise<unknown> = Promise.resolve()

  run<T>(fn: () => Promise<T>): Promise<T> {
    const result = this.tail.then(fn, fn)
    // Keep the chain alive regardless of individual outcomes.
    this.tail = result.catch(() => undefined)
    return result
  }
}

export class ModbusClient {
  private client: ModbusRTU | null = null
  private logger: ModbusLogger
  private mutex = new Mutex()
  private mode: ConnectionSettings['mode'] = 'RTU'
  private slaveId = 1
  private timeout = DEFAULT_TIMEOUT_MS
  private idleGapMs = defaultIdleGap()
  /** Serial line of the RTU link, for a broadcast's wire time. */
  private baudRate = 9600
  /** Bits per character on the wire: start + data + parity + stop. */
  private charBits = 10
  private state: ModbusConnectionState = { state: 'disconnected' }
  private stateListener: ((state: ModbusConnectionState) => void) | null = null
  /** Removes the loss listeners attached to a connected client. */
  private linkDetach = new WeakMap<ModbusRTU, () => void>()
  /**
   * Closing a serial open that completed after its deadline. It runs outside
   * the mutex, so the next connect waits for it (bounded) instead of racing it
   * for the port and failing with "Access denied".
   */
  private lateClose: Promise<void> | null = null

  constructor(logger: ModbusLogger) {
    this.logger = logger
  }

  /** Receives every link state change (one listener: the IPC broadcaster). */
  setStateListener(listener: (state: ModbusConnectionState) => void): void {
    this.stateListener = listener
  }

  getState(): ModbusConnectionState {
    return this.state
  }

  private report(state: ModbusConnectionState): void {
    this.state = state
    this.stateListener?.(state)
  }

  /**
   * Watch a connected client for the link dropping: a closed socket, a
   * vanished serial port, or a port error. The stream's own `close` is used,
   * not only the client's: modbus-serial's TCP port suppresses its `close`
   * event when a socket error came first (e.g. the server process died). A listener only acts while the
   * client is still the current one, so a deliberate disconnect or reconnect
   * (which removes these listeners first, in closeQuietly) is never reported
   * as lost. The `error` listener also keeps a port error from becoming an
   * unhandled 'error' event in main.
   */
  private watchLink(client: ModbusRTU): void {
    const stream = this.getStream(client) as unknown as EventSource | null
    let lastError: string | undefined
    const onLost = (reason: string): void => {
      if (this.client !== client) return
      this.client = null
      void this.closeQuietly(client)
      this.report({ state: 'lost', reason })
    }
    const onClose = (): void => onLost(lastError ?? 'the connection was closed')
    const onError = (e: unknown): void => onLost(errorMessage(e))
    const onStreamError = (e: unknown): void => {
      lastError = errorMessage(e)
    }
    // ModbusRTU is an EventEmitter; its typings only declare `on`.
    const emitter = client as unknown as EventSource
    emitter.on('close', onClose)
    emitter.on('error', onError)
    stream?.on('error', onStreamError)
    stream?.on('close', onClose)
    this.linkDetach.set(client, () => {
      emitter.removeListener('close', onClose)
      emitter.removeListener('error', onError)
      stream?.removeListener('error', onStreamError)
      stream?.removeListener('close', onClose)
    })
  }

  async connect(options: ConnectionSettings): Promise<void> {
    // Validate before touching the current link, so a bad field neither drops
    // a working connection nor silently becomes a different value.
    const slaveId = validateSlaveId(options?.slaveId)
    const timeout = validateTimeout(options?.timeout)
    const port = options?.mode === 'TCP' ? validatePort(options.port) : 502
    return this.mutex.run(async () => {
      this.report({ state: 'connecting' })
      if (this.lateClose) {
        await Promise.race([
          this.lateClose,
          new Promise((resolve) => setTimeout(resolve, CLOSE_GRACE_MS))
        ])
      }
      // Close any previous client unconditionally and *wait* for it. Gating this
      // on `isOpen` leaks the handle when the port is still opening, and not
      // awaiting it means the OS still holds the port when we reopen — which
      // wedges the port with "Access denied" for the rest of the process.
      const oldClient = this.client
      this.client = null
      if (oldClient) await this.closeQuietly(oldClient)

      const newClient = new ModbusRTU()
      this.timeout = timeout
      newClient.setTimeout(this.timeout)
      const deadline = Math.max(this.timeout, CONNECT_DEADLINE_MIN_MS)
      let timedOut = false
      const onDeadline = (): void => {
        timedOut = true
      }

      try {
        if (options.mode === 'TCP') {
          if (!options.ipAddress) throw new Error('TCP mode requires ipAddress')
          // `setTimeout` only bounds requests, not the TCP handshake, so an
          // unreachable host would otherwise hang for the OS SYN timeout.
          await withTimeout(
            newClient.connectTCP(options.ipAddress, { port }),
            deadline,
            `Timed out connecting to ${options.ipAddress}:${port}`,
            onDeadline
          )
          this.idleGapMs = defaultIdleGap()
        } else {
          if (!options.serialPort) throw new Error('RTU mode requires serialPort')
          const baudRate = options.baudRate || 9600
          const dataBits = options.dataBits || 8
          const parity = options.parity || 'none'
          const stopBits = options.stopBits || 1
          const opening = newClient.connectRTUBuffered(options.serialPort, {
            baudRate,
            dataBits,
            parity,
            stopBits
          })
          // A hung open must not hold the mutex forever. If the open completes
          // after the deadline, close it, or the OS keeps the port and every
          // later open fails with "Access denied".
          await withTimeout(
            opening,
            deadline,
            `Timed out opening ${options.serialPort}; if the port stays unavailable, re-plug the adapter`,
            () => {
              onDeadline()
              const closing = opening.then(
                () => this.closeQuietly(newClient),
                () => undefined
              )
              this.lateClose = closing
              void closing.then(() => {
                if (this.lateClose === closing) this.lateClose = null
              })
            }
          )
          this.idleGapMs = defaultIdleGap(baudRate)
          this.baudRate = baudRate
          this.charBits = 1 + dataBits + (parity === 'none' ? 0 : 1) + stopBits
        }

        this.slaveId = slaveId
        this.mode = options.mode
        newClient.setID(this.slaveId)
        this.client = newClient

        const monitored = this.setupTrafficMonitor(newClient)
        this.watchLink(newClient)
        this.report({
          state: 'connected',
          ...(monitored ? {} : { warnings: [TRAFFIC_MONITOR_WARNING] })
        })
      } catch (err: unknown) {
        if (timedOut && options.mode === 'TCP') {
          // The handshake is still pending; destroy the socket so it stops now.
          const socket = this.getStream(newClient) as { destroy?: () => void } | null
          socket?.destroy?.()
        }
        await this.closeQuietly(newClient)
        this.client = null
        this.report({ state: 'disconnected' })
        throw new Error(`Connection failed: ${errorMessage(err)}`)
      }
    })
  }

  async disconnect(): Promise<void> {
    return this.mutex.run(async () => {
      const c = this.client
      this.client = null
      if (c) await this.closeQuietly(c)
      this.report({ state: 'disconnected' })
    })
  }

  async read(params: ModbusReadParams): Promise<ModbusReadResult> {
    validateRead(params)
    return this.mutex.run(async () => {
      const client = this.requireClient()
      if (this.mode === 'RTU' && this.slaveId === 0) {
        throw new Error('Slave ID 0 is the RTU broadcast address; devices do not reply to reads')
      }

      if (!STANDARD_READ_CODES.includes(params.functionCode)) {
        // Custom-FC read: same framing problem as a custom write, so it goes
        // through the raw layer. Registers are returned as unsigned 16-bit.
        const body = Buffer.alloc(4)
        body.writeUInt16BE(params.address, 0)
        body.writeUInt16BE(params.count, 2)
        const { pdu } = await this.rawRequest(client, params.functionCode, body, 'registers')
        return decodeRegisterPdu(pdu)
      }

      switch (params.functionCode) {
        // modbus-serial unpacks whole bytes, so a 10-coil read yields 16
        // booleans. The padding bits are not coils that were read.
        case 0x01:
          return (await client.readCoils(params.address, params.count)).data.slice(0, params.count)
        case 0x02:
          return (await client.readDiscreteInputs(params.address, params.count)).data.slice(
            0,
            params.count
          )
        case 0x03:
          return (await client.readHoldingRegisters(params.address, params.count)).data
        default:
          return (await client.readInputRegisters(params.address, params.count)).data
      }
    })
  }

  async write(params: ModbusWriteParams): Promise<ModbusWriteResult> {
    validateWrite(params)
    return this.mutex.run(async () => {
      const client = this.requireClient()

      if (this.mode === 'RTU' && this.slaveId === 0) {
        const uncertain = await this.broadcast(client, params)
        return uncertain ? { broadcast: true, uncertain } : { broadcast: true }
      }

      if (!STANDARD_WRITE_CODES.includes(params.functionCode)) {
        const body = this.createCustomWritePayload(params.address, params.values as number[])
        await this.rawRequest(client, params.functionCode, body)
        return { broadcast: false }
      }

      switch (params.functionCode) {
        case 0x05:
          await client.writeCoil(params.address, params.values as boolean)
          break
        case 0x06:
          await client.writeRegister(params.address, params.values as number)
          break
        case 0x0f:
          await client.writeCoils(params.address, params.values as boolean[])
          break
        default:
          await client.writeRegisters(params.address, params.values as number[])
          break
      }
      return { broadcast: false }
    })
  }

  /**
   * RTU slave 0 is a broadcast: every device on the bus applies the write and
   * none replies. modbus-serial has no unit-0 handling and would wait out the
   * timeout and report a failure, so the frame is built and sent here, with no
   * reply awaited. The bus is then left quiet for a turnaround delay so the
   * devices can finish before the next request.
   *
   * The send is bounded by the frame's wire time at the connected baud rate
   * plus a margin, not by the response timeout: at low baud a long frame takes
   * seconds to transmit. A failure after the frame was handed to the port is
   * not thrown, because the frame may have reached the devices; its reason is
   * returned instead. Returns undefined when the send was confirmed.
   */
  private async broadcast(
    client: ModbusRTU,
    params: ModbusWriteParams
  ): Promise<string | undefined> {
    const stream = this.getStream(client)
    if (!stream) {
      throw new Error(
        'Cannot send a broadcast: underlying stream is unavailable (modbus-serial internals may have changed)'
      )
    }
    const { functionCode: fc, address, values } = params
    let body: Buffer
    if (fc === 0x05 || fc === 0x06) {
      body = Buffer.alloc(4)
      body.writeUInt16BE(address, 0)
      body.writeUInt16BE(fc === 0x05 ? (values ? 0xff00 : 0x0000) : (values as number), 2)
    } else if (fc === 0x0f) {
      const bits = values as boolean[]
      const bytes = Math.ceil(bits.length / 8)
      body = Buffer.alloc(5 + bytes)
      body.writeUInt16BE(address, 0)
      body.writeUInt16BE(bits.length, 2)
      body.writeUInt8(bytes, 4)
      bits.forEach((on, i) => {
        if (on) body[5 + (i >> 3)] |= 1 << (i & 7)
      })
    } else if (fc === 0x10) {
      const words = values as number[]
      body = Buffer.alloc(5 + words.length * 2)
      body.writeUInt16BE(address, 0)
      body.writeUInt16BE(words.length, 2)
      body.writeUInt8(words.length * 2, 4)
      words.forEach((w, i) => body.writeUInt16BE(w, 5 + i * 2))
    } else {
      body = Buffer.from(this.createCustomWritePayload(address, values as number[]))
    }
    // The RTU frame adds the slave byte, the function code and a 2-byte CRC.
    const frameBytes = body.length + 4
    const wireMs = Math.ceil((frameBytes * this.charBits * 1000) / this.baudRate)
    const sendTimeoutMs = wireMs + BROADCAST_SEND_MARGIN_MS
    let uncertain: string | undefined
    try {
      try {
        await rawSendRtu(stream, { slaveId: 0, functionCode: fc, body }, sendTimeoutMs)
      } catch (err) {
        if (!(err instanceof FrameMayHaveBeenSentError)) throw err
        uncertain = `${err.message} (${frameBytes} bytes, ${wireMs} ms on the wire at ${this.baudRate} baud)`
      }
      await new Promise((resolve) => setTimeout(resolve, BROADCAST_TURNAROUND_MS))
      return uncertain
    } finally {
      // An adapter echo of the frame must not be parsed by the next request.
      this.resetPortBuffer(client)
    }
  }

  /**
   * Custom function codes bypass `modbus-serial` entirely.
   *
   * `writeCustomFC` cannot work over a buffered RTU port: the port sets its
   * expected reply length to 0 for any unrecognised code and then discards
   * every received byte, so both positive and exception replies are lost and
   * the call can only time out. We frame the request ourselves on the stream
   * the library already owns.
   */
  private async rawRequest(
    client: ModbusRTU,
    functionCode: number,
    body: Uint8Array,
    expect?: 'registers'
  ): Promise<RawTransactionResult> {
    const stream = this.getStream(client)
    if (!stream) {
      throw new Error(
        `Cannot send custom function code 0x${functionCode.toString(16).toUpperCase()}: ` +
          'underlying stream is unavailable (modbus-serial internals may have changed)'
      )
    }

    try {
      return await rawTransaction(stream, this.mode, {
        slaveId: this.slaveId,
        functionCode,
        body,
        timeout: this.timeout,
        idleGapMs: this.idleGapMs,
        expect
      })
    } finally {
      // Our reply also landed in the library's own receive buffer. Clear it so
      // the next standard request is not parsed against our leftovers.
      this.resetPortBuffer(client)
    }
  }

  /**
   * Body layout for a custom register write, verified against hardware:
   * big-endian `[address:u16][registerCount:u16][byteCount:u8][data:u16...]`.
   * Layouts omitting `byteCount` make the device wait for bytes that never
   * arrive, so the field is required.
   */
  private createCustomWritePayload(address: number, data: number[]): Uint8Array {
    assertAddress(address)

    if (!Array.isArray(data) || data.length === 0) {
      throw new Error('Custom write requires at least one register value')
    }

    const registerCount = data.length
    const dataBytesLength = registerCount * 2

    if (dataBytesLength > 255) {
      throw new Error(
        `Data length (${dataBytesLength} bytes) exceeds the maximum capacity (255) for a single-byte Byte Count field.`
      )
    }

    const buffer = Buffer.alloc(5 + dataBytesLength)
    buffer.writeUInt16BE(address, 0)
    buffer.writeUInt16BE(registerCount, 2)
    buffer.writeUInt8(dataBytesLength, 4)

    data.forEach((value, index) => {
      // Accept both unsigned (0..65535) and signed (-32768..-1) input; the
      // previous `setInt16` threw a RangeError for anything above 0x7FFF,
      // which made ordinary unsigned register values unwritable.
      if (!Number.isInteger(value) || value < -32768 || value > 65535) {
        throw new Error(
          `Invalid register value at index ${index}: ${value} (expected an integer in -32768..65535)`
        )
      }
      buffer.writeUInt16BE(value < 0 ? value + 0x10000 : value, 5 + index * 2)
    })

    return buffer
  }

  private requireClient(): ModbusRTU {
    if (!this.client || !this.client.isOpen) throw new Error('Modbus client is not connected.')
    return this.client
  }

  /** Resolves once the client is closed; never rejects and never hangs. */
  private closeQuietly(client: ModbusRTU): Promise<void> {
    // A deliberate close is not a lost link.
    this.linkDetach.get(client)?.()
    this.linkDetach.delete(client)
    this.guardLateErrors(client)
    return new Promise<void>((resolve) => {
      let done = false
      const finish = (): void => {
        if (done) return
        done = true
        clearTimeout(guard)
        resolve()
      }
      const guard = setTimeout(finish, CLOSE_GRACE_MS)
      try {
        client.close(() => finish())
      } catch (e) {
        console.warn('Error closing client:', e)
        finish()
      }
    })
  }

  /**
   * modbus-serial's close() removes its own port `error` listener, so a port
   * error that arrives after it (an unplugged adapter) would be an unhandled
   * 'error' event and throw in main. Swallow errors on the port wrapper and the
   * underlying stream until the stream reports `close`.
   */
  private guardLateErrors(client: ModbusRTU): void {
    const wrapper = (client as unknown as { _port?: EventSource })._port ?? null
    const stream = this.getStream(client) as unknown as EventSource | null
    const ignore = (): void => undefined
    const targets = [wrapper, stream].filter(
      (t): t is EventSource => !!t && typeof t.on === 'function'
    )
    targets.forEach((t) => t.on('error', ignore))
    if (stream && typeof stream.once === 'function') {
      stream.once('close', () => targets.forEach((t) => t.removeListener('error', ignore)))
    }
  }

  private getStream(client: ModbusRTU): ByteStream | null {
    const clientAny = client as unknown as {
      _port?: { _client?: ByteStream }
      _netSocket?: ByteStream
    }
    return clientAny._port?._client ?? clientAny._netSocket ?? null
  }

  private resetPortBuffer(client: ModbusRTU): void {
    const port = (client as unknown as { _port?: { _buffer?: Buffer } })._port
    if (port && Buffer.isBuffer(port._buffer)) port._buffer = Buffer.alloc(0)
  }

  /** Hooks the raw TX/RX log onto the stream; false when there is no stream to hook. */
  private setupTrafficMonitor(client: ModbusRTU): boolean {
    try {
      const stream = this.getStream(client) as
        (ByteStream & { write: (chunk: Buffer, ...args: unknown[]) => boolean }) | null

      if (stream) {
        // RX
        stream.on('data', (chunk: Buffer) => {
          this.logger.pushTxRx(undefined, chunk)
        })

        // TX (Monkey Patch write)
        const originalWrite = stream.write
        stream.write = (chunk: Buffer, ...args: unknown[]) => {
          this.logger.pushTxRx(chunk, undefined)
          return originalWrite.call(stream, chunk, ...args)
        }
        return true
      }
    } catch (e) {
      console.warn('Traffic monitor setup failed:', e)
    }
    return false
  }
}

const fcHex = (fc: number): string => `0x${fc.toString(16).toUpperCase().padStart(2, '0')}`

const isInt = (v: unknown, min: number, max: number): v is number =>
  typeof v === 'number' && Number.isInteger(v) && v >= min && v <= max

function validateFunctionCode(fc: unknown): asserts fc is number {
  if (!isInt(fc, 1, 0x7f)) throw new Error(`Invalid function code: ${fc} (expected 1-127)`)
  const own = OWN_LAYOUT_CODES[fc]
  if (own) {
    throw new Error(
      `Function code ${fcHex(fc)} (${own}) has its own request layout and is not supported`
    )
  }
}

function validateAddress(address: unknown): asserts address is number {
  if (!isInt(address, 0, 0xffff)) {
    throw new Error(`Invalid address: ${address} (expected an integer 0-65535)`)
  }
}

/**
 * Every read is checked here, in main, so the IPC handlers cannot pass a
 * request through that the renderer would have refused.
 */
function validateRead(params: ModbusReadParams): void {
  if (!params || typeof params !== 'object') throw new Error('Invalid read request')
  const { functionCode: fc, address, count } = params
  validateFunctionCode(fc)
  if (WRITE_ONLY_CODES.includes(fc)) {
    throw new Error(`Function code ${fcHex(fc)} is a write code and cannot be used for a read`)
  }
  validateAddress(address)
  // A custom read's reply PDU is [fc][byteCount][2 bytes per register]; the
  // 253-byte PDU limit allows 125 registers, as for 0x03/0x04.
  const max = fc <= 0x02 ? 2000 : 125
  if (!isInt(count, 1, max)) {
    throw new Error(`Invalid count: ${count} (expected 1-${max} for function code ${fcHex(fc)})`)
  }
  if (address + count > 0x10000) throw new Error('Read range extends beyond address 0xFFFF')
}

/** Checks direction, address and that the values match what the code carries. */
function validateWrite(params: ModbusWriteParams): void {
  if (!params || typeof params !== 'object') throw new Error('Invalid write request')
  const { functionCode: fc, address, values } = params
  validateFunctionCode(fc)
  if (STANDARD_READ_CODES.includes(fc)) {
    throw new Error(`Function code ${fcHex(fc)} is a read code and cannot be used for a write`)
  }
  validateAddress(address)

  const isWord = (v: unknown): boolean => isInt(v, 0, 0xffff)
  const isCustomWord = (v: unknown): boolean => isInt(v, -32768, 0xffff)
  const checkArray = (check: (v: unknown) => boolean, max: number, what: string): void => {
    if (
      !Array.isArray(values) ||
      values.length < 1 ||
      values.length > max ||
      !values.every((v) => check(v))
    ) {
      throw new Error(`Function code ${fcHex(fc)} needs 1-${max} ${what}`)
    }
    if (address + values.length > 0x10000) {
      throw new Error('Write range extends beyond address 0xFFFF')
    }
  }

  switch (fc) {
    case 0x05:
      if (typeof values !== 'boolean') throw new Error('Function code 0x05 needs one boolean')
      break
    case 0x06:
      if (!isWord(values)) throw new Error('Function code 0x06 needs one integer 0-65535')
      break
    case 0x0f:
      checkArray((v) => typeof v === 'boolean', 1968, 'booleans')
      break
    case 0x10:
      checkArray(isWord, 123, 'integers 0-65535')
      break
    default:
      // The custom request PDU is [fc][address:2][count:2][byteCount:1][2 bytes
      // per word]; the 253-byte PDU limit allows 123 words, as for 0x10.
      checkArray(isCustomWord, 123, 'integers -32768..65535')
  }
}

function assertAddress(address: number): number {
  if (address < 0 || address > 65535 || !Number.isInteger(address)) {
    throw new Error('Invalid Address')
  }
  return address
}

/** Slave ID 0-255; only a missing value defaults to 1 (0 is sent as typed). */
function validateSlaveId(slaveId: unknown): number {
  if (slaveId === undefined) return 1
  if (!isInt(slaveId, 0, 255)) throw new Error(`Invalid slave ID: ${slaveId} (expected 0-255)`)
  return slaveId
}

/** Response timeout in ms; a missing value means the default. */
function validateTimeout(timeout: unknown): number {
  if (timeout === undefined) return DEFAULT_TIMEOUT_MS
  if (!isInt(timeout, 1, 2147483647)) {
    throw new Error(`Invalid timeout: ${timeout} (expected an integer of at least 1 ms)`)
  }
  return timeout
}

/** TCP port 1-65535; a missing value means 502, an invalid one is refused. */
function validatePort(port: unknown): number {
  if (port === undefined) return 502
  if (!isInt(port, 1, 65535)) throw new Error(`Invalid port: ${port} (expected 1-65535)`)
  return port
}

function errorMessage(err: unknown): string {
  return (err as Error)?.message ?? String(err)
}

/** Decodes a `[fc][byteCount][data...]` reply into unsigned 16-bit registers. */
function decodeRegisterPdu(pdu: Uint8Array): number[] {
  const buf = Buffer.from(pdu)
  if (buf.length < 2) throw new Error('Malformed reply: no byte count')
  const byteCount = buf.readUInt8(1)
  if (byteCount % 2 !== 0) {
    throw new Error(`Malformed reply: odd byte count ${byteCount} for 16-bit registers`)
  }
  if (byteCount > buf.length - 2) {
    throw new Error(
      `Malformed reply: byte count ${byteCount} exceeds the ${buf.length - 2} data bytes received`
    )
  }
  const values: number[] = []
  for (let i = 0; i < byteCount; i += 2) values.push(buf.readUInt16BE(2 + i))
  return values
}

function withTimeout<T>(
  promise: Promise<T>,
  ms: number,
  message: string,
  onTimeout?: () => void
): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const timer = setTimeout(() => {
      onTimeout?.()
      reject(new Error(message))
    }, ms)
    promise.then(
      (v) => {
        clearTimeout(timer)
        resolve(v)
      },
      (e) => {
        clearTimeout(timer)
        reject(e)
      }
    )
  })
}
