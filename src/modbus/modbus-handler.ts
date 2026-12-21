// modbus-handler.ts
import { ipcRenderer, IpcRendererEvent } from 'electron'
import {
  IModbusAPI,
  ModbusReadParams,
  ModbusWriteParams,
  ModbusRawLog,
  ModbusConnectionState,
  ConnectionSettings
} from './modbus'

export const modbusHandler: IModbusAPI = {
  connect: (options: ConnectionSettings) => ipcRenderer.invoke('modbus-connect', options),
  disconnect: () => ipcRenderer.invoke('modbus-disconnect'),

  read: (params: ModbusReadParams) => ipcRenderer.invoke('modbus-read', params),
  write: (params: ModbusWriteParams) => ipcRenderer.invoke('modbus-write', params),
  scanSerialPorts: () => ipcRenderer.invoke('modbus-list-ports'),

  subscribeRawLog: (callback) => {
    const handler = (_: IpcRendererEvent, data: ModbusRawLog) => callback(data)
    ipcRenderer.on('modbus-raw-log', handler)
    const unsubscribe = () => ipcRenderer.removeListener('modbus-raw-log', handler)
    return unsubscribe
  },

  onConnectionState: (callback) => {
    const handler = (_: IpcRendererEvent, state: ModbusConnectionState) => callback(state)
    ipcRenderer.on('modbus-connection-state', handler)
    return () => ipcRenderer.removeListener('modbus-connection-state', handler)
  },
  getConnectionState: () => ipcRenderer.invoke('modbus-get-state')
}
