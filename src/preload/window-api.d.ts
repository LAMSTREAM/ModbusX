/** Window controls for the renderer-drawn title bar, exposed as `window.windowAPI`. */
export interface IWindowAPI {
  minimize(): void
  toggleMaximize(): void
  close(): void
  isMaximized(): Promise<boolean>
  /** Fires on maximize/unmaximize from any source: the drag region, Win+Up, a snap. */
  onMaximizedChanged(cb: (maximized: boolean) => void): () => void
  platform: string
}
