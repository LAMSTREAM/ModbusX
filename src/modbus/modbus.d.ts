export type ModbusMode = 'RTU' | 'TCP'

export interface ConnectionSettings {
  mode: ModbusMode
  slaveId: number
  timeout?: number

  // TCP Specific
  ipAddress?: string
  port?: number

  // RTU Specific
  serialPort?: string
  /** Any positive integer; the standard rates are 1200-115200 (see BAUD_RATES in the renderer). */
  baudRate?: number
  dataBits?: 8 | 7
  parity?: 'none' | 'even' | 'odd'
  stopBits?: 1 | 2
}

export interface ModbusReadParams {
  /**
   * 1-127. The standard read codes 0x01-0x04 use modbus-serial; any other code
   * is read as a custom FC. Write codes (0x05, 0x06, 0x0F, 0x10) and the public
   * codes with their own request layout (0x07, 0x08, 0x0B, 0x0C, 0x11, 0x14-0x18,
   * 0x2B) are refused.
   */
  functionCode: number
  address: number
  count: number
}

export type ModbusReadResult = number[] | boolean[]

export interface ModbusWriteParams {
  /**
   * 1-127. The standard write codes are 0x05, 0x06, 0x0F and 0x10; any other
   * code except the read codes 0x01-0x04 and the codes with their own request
   * layout (see ModbusReadParams) is written as a custom FC.
   */
  functionCode: number
  address: number
  values: number | boolean | number[] | boolean[]
}

export interface ModbusWriteResult {
  /**
   * True for an RTU write to slave 0: a broadcast that every device applies and
   * none answers. It was sent, and no reply was awaited.
   */
  broadcast: boolean
  /**
   * Broadcasts only: set when the frame was handed to the port but its
   * transmission was not confirmed, so it may have reached the devices. Holds
   * why it was not confirmed. Absent when the broadcast was confirmed sent.
   */
  uncertain?: string
}

export interface ModbusRawLog {
  timestamp: number
  tx?: Uint8Array
  rx?: Uint8Array
}

/** Link state owned by main. `lost` = dropped without the user disconnecting. */
export type ModbusLinkState = 'disconnected' | 'connecting' | 'connected' | 'lost'

export interface ModbusConnectionState {
  state: ModbusLinkState
  /** Why the link was lost (state `lost` only). */
  reason?: string
  /** Problems that do not stop the link, e.g. the raw traffic monitor is unavailable. */
  warnings?: string[]
}

export interface IModbusAPI {
  connect: (options: ConnectionSettings) => Promise<void>
  disconnect: () => Promise<void>

  read: (params: ModbusReadParams) => Promise<number[] | boolean[]>
  write: (params: ModbusWriteParams) => Promise<ModbusWriteResult>
  scanSerialPorts: () => Promise<{ path: string; manufacturer?: string }[]>

  subscribeRawLog: (callback: (log: ModbusRawLog) => void) => () => void

  /** Pushed by main on every link state change; returns an unsubscribe function. */
  onConnectionState: (callback: (state: ModbusConnectionState) => void) => () => void
  /** The current link state, e.g. after a renderer reload. */
  getConnectionState: () => Promise<ModbusConnectionState>
}
