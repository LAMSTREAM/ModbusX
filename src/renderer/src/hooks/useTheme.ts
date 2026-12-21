import { useCallback, useEffect, useState } from 'react'

export type Theme = 'light' | 'dark'
export type ThemePreference = Theme | 'system'

const STORAGE_KEY = 'modbusx_theme'
const DARK_QUERY = '(prefers-color-scheme: dark)'

const systemTheme = (): Theme => (window.matchMedia?.(DARK_QUERY).matches ? 'dark' : 'light')

const storedTheme = (): ThemePreference => {
  try {
    const value = localStorage.getItem(STORAGE_KEY)
    return value === 'light' || value === 'dark' ? value : 'system'
  } catch {
    // localStorage can throw outright (private mode, blocked site data).
    return 'system'
  }
}

/** Sets `<html data-theme>` synchronously, before React mounts. */
export function applyInitialTheme(): void {
  const preference = storedTheme()
  document.documentElement.setAttribute(
    'data-theme',
    preference === 'system' ? systemTheme() : preference
  )
}

interface UseTheme {
  /** The theme actually in effect. */
  theme: Theme
  themePreference: ThemePreference
  setThemePreference: (preference: ThemePreference) => void
}

/**
 * Resolves the active theme and reflects it onto `<html data-theme>`, which is
 * what the palette in main.css keys off.
 *
 * An explicit choice is remembered and wins in both directions. With no stored
 * choice the OS setting is followed live, so changing the system theme while
 * the app is open updates it without a restart.
 */
export function useTheme(): UseTheme {
  const [themePreference, setPreference] = useState<ThemePreference>(storedTheme)
  const [system, setSystem] = useState<Theme>(systemTheme)

  useEffect(() => {
    const mq = window.matchMedia?.(DARK_QUERY)
    if (!mq) return undefined
    const onChange = (e: MediaQueryListEvent): void => setSystem(e.matches ? 'dark' : 'light')
    mq.addEventListener('change', onChange)
    return () => mq.removeEventListener('change', onChange)
  }, [])

  const theme = themePreference === 'system' ? system : themePreference

  useEffect(() => {
    document.documentElement.setAttribute('data-theme', theme)
  }, [theme])

  const setThemePreference = useCallback((next: ThemePreference) => {
    try {
      localStorage.setItem(STORAGE_KEY, next)
    } catch {
      // Not fatal — the choice just will not survive a restart.
    }
    setPreference(next)
  }, [])

  return { theme, themePreference, setThemePreference }
}
