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
  baudRate?: 9600 | 19200 | 38400 | 57600 | 115200 | number
  dataBits?: 8 | 7
  parity?: 'none' | 'even' | 'odd'
  stopBits?: 1 | 2
}

export interface ModbusReadParams {
  /** 0x01-0x04 use modbus-serial; any other code is read as a custom FC. */
  functionCode: 0x01 | 0x02 | 0x03 | 0x04 | number
  address: number
  count: number
}

export type ModbusReadResult = number[] | boolean[]

export interface ModbusWriteParams {
  functionCode: 0x05 | 0x06 | 0x0f | 0x10 | number
  address: number
  values: number | boolean | number[] | boolean[]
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
  write: (params: ModbusWriteParams) => Promise<void>
  scanSerialPorts: () => Promise<{ path: string; manufacturer?: string }[]>

  subscribeRawLog: (callback: (log: ModbusRawLog) => void) => () => void

  /** Pushed by main on every link state change; returns an unsubscribe function. */
  onConnectionState: (callback: (state: ModbusConnectionState) => void) => () => void
  /** The current link state, e.g. after a renderer reload. */
  getConnectionState: () => Promise<ModbusConnectionState>
}
