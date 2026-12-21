import { contextBridge, ipcRenderer } from 'electron'
import { modbusHandler } from '../modbus/modbus-handler'
import type { IWindowAPI } from './window-api'

// Window controls for the renderer-drawn title bar (the window is frameless on
// Windows and Linux, hiddenInset on macOS).
const windowAPI: IWindowAPI = {
  minimize: (): void => ipcRenderer.send('window:minimize'),
  toggleMaximize: (): void => ipcRenderer.send('window:toggle-maximize'),
  close: (): void => ipcRenderer.send('window:close'),
  isMaximized: (): Promise<boolean> => ipcRenderer.invoke('window:is-maximized'),
  /** Fires on maximize/unmaximize from ANY source — the drag region, Win+Up, a snap. */
  onMaximizedChanged: (cb: (maximized: boolean) => void): (() => void) => {
    const handler = (_e: unknown, maximized: boolean): void => cb(maximized)
    ipcRenderer.on('window:maximized-changed', handler)
    return () => ipcRenderer.removeListener('window:maximized-changed', handler)
  },
  platform: process.platform
}

// Context isolation is always on, so the APIs are exposed through contextBridge.
try {
  contextBridge.exposeInMainWorld('modbusAPI', modbusHandler)
  contextBridge.exposeInMainWorld('windowAPI', windowAPI)
} catch (error) {
  console.error(error)
}
