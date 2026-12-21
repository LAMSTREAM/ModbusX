// modbus-logger.ts
import { BrowserWindow } from 'electron'
import { ModbusRawLog } from './modbus'

export class ModbusLogger {
  pushTxRx(tx?: Uint8Array | Buffer, rx?: Uint8Array | Buffer): void {
    const log: ModbusRawLog = {
      timestamp: Date.now(),
      tx: tx ? new Uint8Array(tx) : undefined,
      rx: rx ? new Uint8Array(rx) : undefined
    }

    // Push to Frontend
    BrowserWindow.getAllWindows().forEach((win) => {
      win.webContents.send('modbus-raw-log', log)
    })
  }
}
