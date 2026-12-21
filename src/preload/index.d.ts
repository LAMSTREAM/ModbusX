import type { IModbusAPI } from '../modbus/modbus'
import type { IWindowAPI } from './window-api'

declare global {
  interface Window {
    modbusAPI: IModbusAPI
    windowAPI: IWindowAPI
  }
}
