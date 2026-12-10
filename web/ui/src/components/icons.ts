// Centralized SVG paths. Each entry is a renderable SVG body, not a raw path,
// so we can encode fill/stroke conventions per icon.
export type IconName =
  | 'sync' | 'settings' | 'activity' | 'cloud' | 'google'
  | 'plus' | 'trash' | 'play' | 'pause' | 'check' | 'x' | 'refresh'
  | 'info' | 'help' | 'logout' | 'server' | 'folder' | 'folder-open' | 'folder-closed'
  | 'file' | 'chevron-right' | 'chevron-left' | 'chevron-up' | 'chevron-down' | 'device' | 'alert' | 'config-file' | 'forbid'
  | 'created' | 'modified' | 'deleted' | 'renamed' | 'failed'
  | 'download' | 'card' | 'sparkle' | 'home' | 'account'
  | 'more' | 'history' | 'phone' | 'external' | 'search' | 'menu' | 'copy'

interface IconDef {
  body: string
  // 'stroke' or 'fill' determines defaults applied in <Icon />
  mode?: 'stroke' | 'fill'
  strokeWidth?: number
}

export const icons: Record<IconName, IconDef> = {
  sync: {
    body: '<path d="M21 12a9 9 0 0 0-9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/><path d="M3 12a9 9 0 0 0 9 9 9.75 9.75 0 0 0 6.74-2.74L21 16"/><path d="M16 16h5v5"/>',
  },
  settings: {
    body: '<path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z"/><circle cx="12" cy="12" r="3"/>',
  },
  activity: { body: '<path d="M22 12h-4l-3 9L9 3l-3 9H2"/>' },
  cloud: { body: '<path d="M18 10h-1.26A8 8 0 1 0 9 20h9a5 5 0 0 0 0-10z"/>' },
  // Google's supplied mark (the branding bundle's 20×20 logo clip, scaled 1.1
  // into this 24 box) with the guidelines' four fills. Never recoloured.
  google: {
    mode: 'fill',
    body: '<path d="M22.56 12.25c0-.78-.07-1.53-.2-2.25H12v4.26h5.92a5.06 5.06 0 0 1-2.2 3.32v2.77h3.57c2.08-1.92 3.28-4.74 3.28-8.1z" fill="#4285F4"/><path d="M12 23c2.97 0 5.46-.98 7.28-2.66l-3.57-2.77c-.98.66-2.23 1.06-3.71 1.06-2.86 0-5.29-1.93-6.16-4.53H2.18v2.84C3.99 20.53 7.7 23 12 23z" fill="#34A853"/><path d="M5.84 14.09c-.22-.66-.35-1.36-.35-2.09s.13-1.43.35-2.09V7.07H2.18C1.43 8.55 1 10.22 1 12s.43 3.45 1.18 4.93l2.85-2.22.81-.62z" fill="#FBBC04"/><path d="M12 5.38c1.62 0 3.06.56 4.21 1.64l3.15-3.15C17.45 2.09 14.97 1 12 1 7.7 1 3.99 3.47 2.18 7.07l3.66 2.84c.87-2.6 3.3-4.53 6.16-4.53z" fill="#E94235"/>',
  },
  plus: { body: '<path d="M12 5v14M5 12h14"/>', strokeWidth: 2.5 },
  trash: {
    body: '<path d="M3 6h18"/><path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6"/><path d="M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/>',
  },
  play: { mode: 'fill', body: '<path d="M8 5v14l11-7z"/>' },
  pause: { mode: 'fill', body: '<path d="M6 4h4v16H6V4zM14 4h4v16h-4V4z"/>' },
  check: { body: '<path d="M20 6L9 17l-5-5"/>', strokeWidth: 2.5 },
  x: { body: '<path d="M18 6L6 18M6 6l12 12"/>', strokeWidth: 2.5 },
  refresh: {
    body: '<path d="M21 12a9 9 0 0 0-9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/><path d="M3 12a9 9 0 0 0 9 9 9.75 9.75 0 0 0 6.74-2.74L21 16"/><path d="M16 16h5v5"/>',
  },
  info: { body: '<circle cx="12" cy="12" r="10"/><path d="M12 16v-4"/><path d="M12 8h.01"/>' },
  help: { body: '<circle cx="12" cy="12" r="10"/><path d="M9.09 9a3 3 0 0 1 5.83 1c0 2-3 3-3 3"/><path d="M12 17h.01"/>' },
  logout: {
    body: '<path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4"/><polyline points="16 17 21 12 16 7"/><line x1="21" y1="12" x2="9" y2="12"/>',
  },
  // A rack (two units with their status lights); `device` below is the monitor.
  server: { body: '<rect x="2" y="2" width="20" height="8" rx="2"/><rect x="2" y="14" width="20" height="8" rx="2"/><path d="M6 6h.01M6 18h.01"/>' },
  folder: { mode: 'fill', body: '<path d="M3 6a2 2 0 012-2h5l2 2h7a2 2 0 012 2v10a2 2 0 01-2 2H5a2 2 0 01-2-2V6z"/>' },
  'folder-open': {
    mode: 'fill',
    body: '<path d="M2 6a2 2 0 012-2h5l2 2h5a2 2 0 012 2v1H2V6z"/><path fill-rule="evenodd" d="M2 9h16v5a2 2 0 01-2 2H4a2 2 0 01-2-2V9z" clip-rule="evenodd"/>',
  },
  'folder-closed': {
    mode: 'fill',
    body: '<path d="M2 6a2 2 0 012-2h5l2 2h5a2 2 0 012 2v10a2 2 0 01-2 2H4a2 2 0 01-2-2V6z"/>',
  },
  file: {
    mode: 'fill',
    body: '<path fill-rule="evenodd" d="M4 4a2 2 0 012-2h4.586A2 2 0 0112 2.586L15.414 6A2 2 0 0116 7.414V16a2 2 0 01-2 2H6a2 2 0 01-2-2V4z" clip-rule="evenodd"/>',
  },
  'chevron-right': { mode: 'fill', body: '<path d="M9 6l6 6-6 6V6z"/>' },
  'chevron-left': { body: '<path d="M15 6l-6 6 6 6"/>' },
  'chevron-up': { body: '<path d="M6 15l6-6 6 6"/>' },
  'chevron-down': { body: '<path d="M6 9l6 6 6-6"/>' },
  device: { body: '<rect x="2" y="3" width="20" height="14" rx="2"/><path d="M8 21h8M12 17v4"/>' },
  alert: { body: '<circle cx="12" cy="12" r="10"/><path d="M12 8v4M12 16h.01"/>' },
  'config-file': {
    body: '<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><path d="M14 2v6h6M16 13H8M16 17H8M10 9H8"/>',
  },
  forbid: { body: '<path d="M18.36 6.64a9 9 0 11-12.73 0M12 2v10"/>' },
  created: { body: '<path d="M12 5v14M5 12h14"/>', strokeWidth: 2.5 },
  modified: {
    body: '<path d="M11 4H4a2 2 0 00-2 2v14a2 2 0 002 2h14a2 2 0 002-2v-7"/><path d="M18.5 2.5a2.121 2.121 0 013 3L12 15l-4 1 1-4 9.5-9.5z"/>',
    strokeWidth: 2.5,
  },
  deleted: {
    body: '<path d="M3 6h18M8 6V4a2 2 0 012-2h4a2 2 0 012 2v2m3 0v14a2 2 0 01-2 2H7a2 2 0 01-2-2V6h14z"/>',
    strokeWidth: 2.5,
  },
  // An arrow (the row's own `old → new`), so it does not read as `modified`.
  renamed: { body: '<path d="M5 12h14M12 5l7 7-7 7"/>', strokeWidth: 2.5 },
  // Down-arrow to a line: the Sync details page's download rows.
  download: { body: '<path d="M12 4v11M6 10l6 6 6-6"/><path d="M4 20h16"/>' },
  failed: {
    body: '<circle cx="12" cy="12" r="10"/><path d="M15 9l-6 6M9 9l6 6"/>',
    strokeWidth: 2.5,
  },
  card: {
    body: '<rect x="2" y="5" width="20" height="14" rx="2"/><path d="M2 10h20M6 15h2M11 15h3"/>',
  },
  sparkle: {
    body: '<path d="M12 3l1.5 4.5L18 9l-4.5 1.5L12 15l-1.5-4.5L6 9l4.5-1.5L12 3zM18 14l.8 2.4L21 17l-2.2.6L18 20l-.8-2.4L15 17l2.2-.6L18 14z"/>',
    mode: 'fill',
  },
  // A house.
  home: {
    body: '<path d="M15 21v-8a1 1 0 0 0-1-1h-4a1 1 0 0 0-1 1v8"/><path d="M3 10a2 2 0 0 1 .709-1.528l7-6a2 2 0 0 1 2.582 0l7 6A2 2 0 0 1 21 10v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>',
  },
  // A person in a filled circle.
  account: {
    mode: 'fill',
    body: '<path fill-rule="evenodd" d="M12 2a10 10 0 1 0 0 20 10 10 0 0 0 0-20Zm0 4a3.5 3.5 0 1 1 0 7 3.5 3.5 0 0 1 0-7Zm0 14a7.98 7.98 0 0 1-6.16-2.9C7.1 15.3 9.4 14.5 12 14.5s4.9.8 6.16 2.6A7.98 7.98 0 0 1 12 20Z" clip-rule="evenodd"/>',
  },
  // Three bars: the web apps' menu on a phone.
  menu: { body: '<path d="M4 6h16M4 12h16M4 18h16"/>' },
  // Three dots in a row: a row's more button.
  more: { mode: 'fill', body: '<circle cx="5" cy="12" r="2"/><circle cx="12" cy="12" r="2"/><circle cx="19" cy="12" r="2"/>' },
  // A clock: changes waiting their turn.
  history: { body: '<circle cx="12" cy="12" r="10"/><path d="M12 6v6l4 2"/>' },
  // A phone: an Android or iOS device.
  phone: { body: '<rect x="6" y="2" width="12" height="20" rx="2.5"/><path d="M11 18h2"/>' },
  // An arrow out of a box: opens in another app.
  external: {
    body: '<rect x="3" y="3" width="18" height="18" rx="2"/><path d="M10 14l6-6M10 8h6v6"/>',
  },
  // A magnifier.
  search: { body: '<circle cx="11" cy="11" r="7"/><path d="M20 20l-4-4"/>' },
  // Two overlapping sheets: copies a value.
  copy: { body: '<rect x="9" y="9" width="12" height="12" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/>' },
}
