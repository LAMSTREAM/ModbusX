import './assets/main.css'

import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import App from './App'
import { applyInitialTheme } from './hooks/useTheme'

// Set data-theme before the first paint so a stored or OS dark theme does not
// flash light while React mounts.
applyInitialTheme()

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <App />
  </StrictMode>
)
