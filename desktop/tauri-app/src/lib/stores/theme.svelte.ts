const THEMES = ['dark', 'light', 'teal'] as const
export type Theme = (typeof THEMES)[number]

const STORAGE_KEY = 'syncden.theme'
const DEFAULT_THEME: Theme = 'dark'

function isTheme(value: string | null): value is Theme {
  return THEMES.some((theme) => theme === value)
}

// A stored value that is not a theme means the default, as in index.html's
// pre-CSS script.
function loadTheme(): Theme {
  try {
    const stored = localStorage.getItem(STORAGE_KEY)
    if (isTheme(stored)) return stored
  } catch { /* storage unavailable */ }
  return DEFAULT_THEME
}

function applyTheme(theme: Theme) {
  const root = document.documentElement
  root.setAttribute('data-theme', theme)
  // The pre-CSS script in index.html painted the root inline until the
  // stylesheet loaded; from here its `html` rule owns it.
  root.style.removeProperty('background-color')
}

class ThemeStore {
  current = $state<Theme>(loadTheme())

  init() {
    applyTheme(this.current)
  }

  set(theme: Theme) {
    if (theme === this.current) return
    this.current = theme
    applyTheme(theme)
    try { localStorage.setItem(STORAGE_KEY, theme) } catch { /* storage unavailable */ }
  }
}

export const themeStore = new ThemeStore()
