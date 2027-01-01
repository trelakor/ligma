// Tauri's windows and webviews in Electron, run by the app's Rust process (see src/host.rs).
// Messages come and go on fd 3, each an 8-byte header (JSON length, body length, both u32
// little-endian), the JSON and a body. Questions the app must answer before Electron can go
// on (may this page navigate or open a window, does the app take a key) go on fd 4, where Electron waits for
// the answer, as Tauri's handlers for them answer at once
'use strict'

const { app, protocol, session, BaseWindow, View, WebContentsView, ipcMain, screen, nativeImage, nativeTheme, Menu, clipboard, dialog } = require('electron')
const fs = require('fs')
const path = require('path')
const { Socket } = require('net')
const { toPreKeyEvent } = require('./keys.js')

const config = JSON.parse(process.env.TAURI_ELECTRON_CONFIG || '{}')
delete process.env.TAURI_ELECTRON_CONFIG

if (config.name) app.setName(config.name)
// Names the windows' Wayland app ID and X11 class, which match them to the app's desktop entry
if (config.desktopName) app.setDesktopName(config.desktopName)
if (config.userData) app.setPath('userData', config.userData)
for (const [name, value] of config.switches || []) app.commandLine.appendSwitch(name, value)
// Chromium's profile keeps no passwords here, so it has no need of the desktop's keyring, which
// it would ask the user to unlock
app.commandLine.appendSwitch('password-store', 'basic')
// Wayland desktops such as GNOME bring a window forward only with an XDG activation token,
// and otherwise just say the app is ready. A second launch of the app (a link it handles, say)
// has the token it was started with, but hands its arguments over through the app's own single
// instance check, which leaves the token behind. Its Electron, which starts first with the token
// as a switch (`ElectronRuntime::init`), takes this lock too, which sends its switches to this
// one, where Electron keeps the token for the next window brought forward. Neither process
// quits over the lock: the app decides that
app.requestSingleInstanceLock()

// Whether pages have WebGL, for the app to start Electron again with it on the CPU if not
// (`Electron::webgl_fallback`). Chromium knows once its GPU process has started and said what
// it can do, and its feature status reads disabled until then
const webgl = config.webglFallback
  ? new Promise(resolve => {
      const check = () => {
        const status = app.getGPUFeatureStatus().webgl ?? ''
        resolve(status.startsWith('enabled') || status === 'unavailable_software')
      }
      app.once('gpu-info-update', check)
      // A GPU process that doesn't say keeps the app waiting no longer, and what Chromium knows
      // by then decides. The fallback still tries the GPU first, so a slow one still draws
      setTimeout(check, 3000)
    })
  : Promise.resolve(true)

// Chrome's own user agent, without the app's and Electron's names, which sites such as Google's
// sign-in take for an embedded browser
const chromeMajor = process.versions.chrome.split('.')[0]
app.userAgentFallback = `Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/${chromeMajor}.0.0.0 Safari/537.36`

const SCHEME_PRIVILEGES = { standard: true, secure: true, supportFetchAPI: true, corsEnabled: true, stream: true, codeCache: true }
protocol.registerSchemesAsPrivileged((config.schemes || []).map(scheme => ({ scheme, privileges: SCHEME_PRIVILEGES })))

// Messages

const channel = new Socket({ fd: 3, readable: true, writable: true })
let incoming = []
let incomingLength = 0

channel.on('data', chunk => {
  incoming.push(chunk)
  incomingLength += chunk.length
  for (;;) {
    if (incomingLength < 8) return
    if (incoming[0].length < 8) incoming = [Buffer.concat(incoming, incomingLength)]
    const jsonLength = incoming[0].readUInt32LE(0)
    const bodyLength = incoming[0].readUInt32LE(4)
    const total = 8 + jsonLength + bodyLength
    // Joined once the frame is all here, not at every read of a long one
    if (incomingLength < total) return
    const buffer = incoming.length === 1 ? incoming[0] : Buffer.concat(incoming, incomingLength)
    const message = JSON.parse(buffer.toString('utf8', 8, 8 + jsonLength))
    const body = buffer.subarray(8 + jsonLength, total)
    const rest = buffer.subarray(total)
    incoming = rest.length ? [rest] : []
    incomingLength = rest.length
    try {
      handle(message, body)
    } catch (error) {
      console.error('tauri-runtime-electron:', message.op, message.method || '', error)
      if (message.rid && message.op === 'request') send({ op: 'reply', rid: message.rid, error: String((error && error.message) || error) })
    }
  }
})
channel.on('close', () => app.exit(0))
channel.on('error', () => app.exit(0))

function send(message, body) {
  const json = Buffer.from(JSON.stringify(message))
  const data = body ? Buffer.from(body) : Buffer.alloc(0)
  const header = Buffer.alloc(8)
  header.writeUInt32LE(json.length, 0)
  header.writeUInt32LE(data.length, 4)
  channel.write(Buffer.concat([header, json, data]))
}

function ask(message) {
  const json = Buffer.from(JSON.stringify(message))
  const header = Buffer.alloc(4)
  header.writeUInt32LE(json.length, 0)
  fs.writeSync(4, Buffer.concat([header, json]))
  const length = readExactly(4).readUInt32LE(0)
  return JSON.parse(readExactly(length).toString('utf8'))
}

function readExactly(length) {
  const buffer = Buffer.alloc(length)
  let offset = 0
  while (offset < length) {
    const read = fs.readSync(4, buffer, offset, length - offset, null)
    if (read === 0) throw new Error('the app closed its question channel')
    offset += read
  }
  return buffer
}

// State

// Windows by ID: `win`, its webviews' IDs, and `overlay` when the window is drawn inside
// another, as Wayland lets no app place its own windows (see `makeOverlay`)
const windows = new Map()
const views = new Map()
const viewOfContents = new Map()
const pendingProtocol = new Map()
let protocolRequests = 0
const downloads = new Map()
let downloadRequests = 0

function color(value) {
  if (!value) return undefined
  const [r, g, b, a = 255] = value
  return `rgba(${r}, ${g}, ${b}, ${a / 255})`
}

function rect(bounds) {
  return [bounds.x, bounds.y, bounds.width, bounds.height]
}

function windowState(id) {
  const entry = windows.get(id)
  if (!entry || entry.win.isDestroyed()) return
  if (entry.overlay) return overlayState(id)
  const win = entry.win
  const outer = win.getBounds()
  send({
    op: 'window-state',
    id,
    state: {
      content: rect(win.getContentBounds()),
      outer: rect(outer),
      scale: screen.getDisplayMatching(outer).scaleFactor,
      maximized: win.isMaximized(),
      minimized: win.isMinimized(),
      fullscreen: win.isFullScreen(),
      focused: win.isFocused(),
      visible: win.isVisible(),
      title: win.getTitle(),
    },
  })
}

function displays() {
  const primary = screen.getPrimaryDisplay().id
  return screen.getAllDisplays().map(display => ({
    name: display.label || null,
    primary: display.id === primary,
    bounds: rect(display.bounds),
    work: rect(display.workArea),
    scale: display.scaleFactor,
  }))
}

// Overlays: windows drawn as their webviews inside an owner window, at the owner's content
// origin plus their place in it, as the app computes their place from the owner's position

function ownerOf(entry) {
  const owner = entry.overlay && windows.get(entry.overlay.owner)
  return owner && !owner.win.isDestroyed() ? owner : null
}

function overlayRect(entry) {
  const overlay = entry.overlay
  const owner = ownerOf(entry)
  if (!owner) return null
  const origin = owner.win.getContentBounds()
  const [width, height] = owner.win.getContentSize()
  // Inside the owner, which is all an overlay can show in
  const w = Math.min(Math.round(overlay.width), width)
  const h = Math.min(Math.round(overlay.height), height)
  const x = Math.max(0, Math.min(Math.round(overlay.x - origin.x), width - w))
  const y = Math.max(0, Math.min(Math.round(overlay.y - origin.y), height - h))
  return { x, y, width: w, height: h }
}

function overlayState(id) {
  const entry = windows.get(id)
  const owner = ownerOf(entry)
  const overlay = entry.overlay
  const place = overlayRect(entry)
  const origin = owner ? owner.win.getContentBounds() : { x: 0, y: 0 }
  const content = place ? [origin.x + place.x, origin.y + place.y, place.width, place.height] : [overlay.x, overlay.y, overlay.width, overlay.height]
  send({
    op: 'window-state',
    id,
    state: {
      content,
      outer: content,
      scale: owner ? screen.getDisplayMatching(owner.win.getBounds()).scaleFactor : screen.getPrimaryDisplay().scaleFactor,
      maximized: false,
      minimized: false,
      fullscreen: false,
      focused: overlay.focused,
      visible: overlay.visible,
      title: entry.win.getTitle(),
    },
  })
}

// An overlay with a shadow has the rounded corners of a popup window, and a thin edge in place
// of the shadow, which nothing can draw around a page in its window
const OVERLAY_RADIUS = 8
const OVERLAY_EDGE = `html::after {
  content: "";
  position: fixed;
  inset: 0;
  border-radius: ${OVERLAY_RADIUS}px;
  box-shadow: inset 0 0 0 1px rgba(128, 128, 128, 0.35);
  pointer-events: none;
  z-index: 2147483647;
}`

function frameOverlayView(entry, record) {
  const framed = !!(entry.overlay && entry.shadow)
  record.view.setBorderRadius(framed ? OVERLAY_RADIUS : 0)
  if (record.edge) {
    record.contents.removeInsertedCSS(record.edge).catch(() => {})
    record.edge = null
  }
  if (framed && !record.contents.isLoading()) {
    record.contents.insertCSS(OVERLAY_EDGE, { cssOrigin: 'user' }).then(key => { record.edge = key }).catch(() => {})
  }
}

function placeOverlay(entry) {
  const owner = ownerOf(entry)
  const place = overlayRect(entry)
  for (const id of entry.views) {
    const record = views.get(id)
    if (!record) continue
    const shown = !!(owner && place && entry.overlay.visible)
    if (place) {
      if (record.fill) record.view.setBounds(place)
      else if (record.bounds) record.view.setBounds(roundBounds([record.bounds[0] + place.x, record.bounds[1] + place.y, record.bounds[2], record.bounds[3]]))
    }
    record.view.setVisible(shown && record.visible !== false)
  }
}

// Above everything else in the owner, tabs made since included
function raiseOverlays(ownerId) {
  for (const entry of windows.values()) {
    if (!entry.overlay || entry.overlay.owner !== ownerId || !entry.overlay.visible) continue
    const owner = ownerOf(entry)
    for (const id of entry.views) {
      const record = views.get(id)
      if (!record) continue
      owner.pages.removeChildView(record.view)
      owner.pages.addChildView(record.view)
    }
  }
}

function detachOverlay(entry) {
  const owner = ownerOf(entry)
  for (const id of entry.views) {
    const record = views.get(id)
    if (record && owner) owner.pages.removeChildView(record.view)
  }
}

function makeOverlay(id, ownerId) {
  const entry = windows.get(id)
  const owner = windows.get(ownerId)
  if (!entry || !owner || id === ownerId) return
  if (entry.overlay && entry.overlay.owner === ownerId) return
  if (entry.overlay) {
    detachOverlay(entry)
    entry.overlay.owner = ownerId
  } else {
    const content = entry.win.getContentBounds()
    entry.overlay = { owner: ownerId, x: content.x, y: content.y, width: content.width, height: content.height, visible: entry.win.isVisible(), focused: false }
    if (entry.win.isVisible()) entry.win.hide()
    for (const viewId of entry.views) {
      const record = views.get(viewId)
      if (record) entry.pages.removeChildView(record.view)
    }
  }
  for (const viewId of entry.views) {
    const record = views.get(viewId)
    if (!record) continue
    owner.pages.addChildView(record.view)
    frameOverlayView(entry, record)
  }
  placeOverlay(entry)
  overlayState(id)
}

const overlayCalls = {
  setContentSize: (entry, width, height) => { entry.overlay.width = width; entry.overlay.height = height },
  setPosition: (entry, x, y) => { entry.overlay.x = x; entry.overlay.y = y },
  center: entry => {
    const owner = ownerOf(entry)
    if (!owner) return
    const origin = owner.win.getContentBounds()
    entry.overlay.x = origin.x + (origin.width - entry.overlay.width) / 2
    entry.overlay.y = origin.y + (origin.height - entry.overlay.height) / 2
  },
  show: entry => { entry.overlay.visible = true; raiseOverlays(entry.overlay.owner) },
  showInactive: entry => { entry.overlay.visible = true; raiseOverlays(entry.overlay.owner) },
  hide: entry => {
    entry.overlay.visible = false
    entry.overlay.focused = false
  },
  focus: entry => {
    const record = views.get(entry.views[0])
    if (record) record.contents.focus()
  },
  setBackgroundColor: (entry, value) => {
    for (const id of entry.views) {
      const record = views.get(id)
      if (record) record.view.setBackgroundColor(color(value) || '#00000000')
    }
  },
  setTitle: (entry, title) => entry.win.setTitle(title),
  setHasShadow: (entry, value) => {
    entry.shadow = value
    for (const id of entry.views) {
      const record = views.get(id)
      if (record) frameOverlayView(entry, record)
    }
  },
}

// Pointer: where it last was in a window's content, as Wayland gives no app the pointer's
// place on screen (see preload.js)

let pointer = null

ipcMain.on('tauri:pointer', (event, kind, x, y, buttons) => {
  const record = views.get(viewOfContents.get(event.sender.id))
  if (!record) return
  const entry = windows.get(record.window)
  if (!entry) return
  const owner = entry.overlay ? entry.overlay.owner : record.window
  // Rust keeps the buttons, which the app may check often
  if (buttons !== (pointer ? pointer.buttons : 0)) send({ op: 'buttons', buttons })
  // A page may hear the pointer leave after the next has it
  if (kind === 'leave') {
    if (pointer) pointer.buttons = buttons
    if (pointer && pointer.view === record.id) pointer.inside = false
    return
  }
  pointer = { window: owner, view: record.id, ...hostPoint(record, x, y), buttons, inside: true }
})

// Chromium's on X11. On Wayland, where Chromium only knows where the pointer was in the window
// it was last over, from the pages, over a window
const wayland = !!process.env.WAYLAND_DISPLAY && app.commandLine.getSwitchValue('ozone-platform') !== 'x11'

function cursor() {
  const owner = wayland && pointer && pointer.inside && windows.get(pointer.window)
  if (owner && !owner.win.isDestroyed()) {
    const origin = owner.win.getContentBounds()
    return { x: origin.x + pointer.x, y: origin.y + pointer.y, buttons: pointer.buttons }
  }
  const point = screen.getCursorScreenPoint()
  return { x: point.x, y: point.y, buttons: pointer ? pointer.buttons : 0 }
}

// Pages

// Every view's page asks for its scripts before its own run, and the drags it hands over (see
// preload.js)
ipcMain.on('tauri:scripts', (event, mainFrame) => {
  const record = views.get(viewOfContents.get(event.sender.id))
  event.returnValue = {
    scripts: record ? record.scripts.filter(script => mainFrame || !script.mainFrameOnly).map(script => script.script) : [],
    dragTypes: record && mainFrame ? record.dragTypes : [],
    region: record && mainFrame ? record.region : null,
  }
})

// Clipped views (`clip`): Electron gives views no shape, so a page draws only its region and
// passes the pointer elsewhere here (see preload.js), on to the view beneath whose page is there,
// as the window would with shaped views. Both are in the window's logical pixels, so the page's
// point is the same in the view it goes to but for the views' places
function inShape([left, top, right, bottom, radius], x, y) {
  if (x < left || x >= right || y < top || y >= bottom) return false
  const cx = Math.min(Math.max(x, left + radius), right - radius)
  const cy = Math.min(Math.max(y, top + radius), bottom - radius)
  return (x - cx) ** 2 + (y - cy) ** 2 <= radius ** 2
}

function inRegion(region, x, y) {
  return region.add.some(shape => inShape(shape, x, y)) && !region.cut.some(shape => inShape(shape, x, y))
}

// The view under `record`'s at the window's `point`: one that shows there
function viewBeneath(record, point) {
  const entry = windows.get(record.window)
  const host = entry && (ownerOf(entry) || entry)
  if (!host) return null
  const children = host.pages.children
  for (let i = children.indexOf(record.view) - 1; i >= 0; i--) {
    const below = [...views.values()].find(other => other.view === children[i])
    if (!below || below.visible === false || below.contents.isDestroyed()) continue
    const bounds = below.view.getBounds()
    const [x, y] = [point.x - bounds.x, point.y - bounds.y]
    if (x < 0 || y < 0 || x >= bounds.width || y >= bounds.height) continue
    if (below.region && !inRegion(below.region, x, y)) continue
    return below
  }
  return null
}

const BUTTONS = ['left', 'middle', 'right']

ipcMain.on('tauri:pass', (event, input) => {
  const record = views.get(viewOfContents.get(event.sender.id))
  if (!record) return
  const point = hostPoint(record, input.x, input.y)
  // A press goes on to where it began until it's let go, as the page under it would take it
  // Back and forward buttons would come out as left clicks
  if ((input.type === 'down' || input.type === 'up') && !BUTTONS[input.button]) return
  // A press whose release was lost ends as the next starts, or a move shows no button held
  const single = input.buttons && (input.buttons & (input.buttons - 1)) === 0
  if ((input.type === 'down' && single) || (input.type === 'move' && !input.buttons)) record.pressing = false
  let target = input.type === 'leave' ? null : record.pressing ? record.passTo : viewBeneath(record, point)
  if (target && target.contents.isDestroyed()) target = null
  if (record.passTo && record.passTo !== target && !record.passTo.contents.isDestroyed()) {
    record.passTo.contents.sendInputEvent({ type: 'mouseLeave', x: 0, y: 0 })
  }
  if (target !== record.passTo) record.contents.send('tauri:pass-cursor', target ? target.cursor || 'default' : null)
  record.passTo = target
  if (input.type === 'down') record.pressing = true
  if (input.type === 'up' && !input.buttons) record.pressing = false
  if (!target) return
  const bounds = target.view.getBounds()
  const at = { x: Math.round(point.x - bounds.x), y: Math.round(point.y - bounds.y), modifiers: input.modifiers }
  const sent = {
    down: { ...at, type: 'mouseDown', button: BUTTONS[input.button] || 'left', clickCount: input.clickCount },
    up: { ...at, type: 'mouseUp', button: BUTTONS[input.button] || 'left', clickCount: input.clickCount },
    move: { ...at, type: 'mouseMove' },
    // Chromium's wheel deltas go the other way to the page's
    wheel: { ...at, type: 'mouseWheel', deltaX: -input.deltaX, deltaY: -input.deltaY, canScroll: true, hasPreciseScrollingDeltas: true },
  }[input.type]
  if (sent) target.contents.sendInputEvent(sent)
})

// Electron's cursors by CSS's names
const CURSORS = { nodrop: 'no-drop', 'm-panning': 'all-scroll', 'e-panning': 'e-resize', 'n-panning': 'n-resize', 'ne-panning': 'ne-resize', 'nw-panning': 'nw-resize', 's-panning': 's-resize', 'se-panning': 'se-resize', 'sw-panning': 'sw-resize', 'w-panning': 'w-resize', 'middle-panning-vertical': 'ns-resize', 'middle-panning-horizontal': 'ew-resize', 'ns-no-resize': 'not-allowed', 'ew-no-resize': 'not-allowed', 'nesw-no-resize': 'not-allowed', 'nwse-no-resize': 'not-allowed', 'drag-drop-none': 'no-drop', 'drag-drop-move': 'move', 'drag-drop-copy': 'copy', 'drag-drop-link': 'alias', 'dnd-none': 'no-drop', 'dnd-move': 'move', 'dnd-copy': 'copy', 'dnd-link': 'alias' }

// A page's cursor, which the page passing the pointer to it shows as its own
function watchCursor(record) {
  record.contents.on('cursor-changed', (_, type, image, scale, size, hotspot) => {
    record.cursor = type === 'custom' && image && !image.isEmpty()
      ? `image-set(url("${image.toDataURL()}") ${scale || 1}x) ${Math.round(hotspot.x / (scale || 1))} ${Math.round(hotspot.y / (scale || 1))}, auto`
      : CURSORS[type] || type
    for (const other of views.values()) {
      if (other.passTo === record && !other.contents.isDestroyed()) other.contents.send('tauri:pass-cursor', record.cursor)
    }
  })
}

// In the logical pixels of the window the view is drawn in, as the page's are zoomed and the
// view is placed in it
function hostPoint(record, x, y) {
  const zoom = record.contents.getZoomFactor()
  const bounds = record.view.getBounds()
  return { x: bounds.x + x * zoom, y: bounds.y + y * zoom }
}

// In its own window's, an overlay's included
function windowPoint(record, x, y) {
  const point = hostPoint(record, x, y)
  const entry = windows.get(record.window)
  const place = entry && entry.overlay && overlayRect(entry)
  return place ? { x: point.x - place.x, y: point.y - place.y } : point
}

ipcMain.on('tauri:drag', (event, kind, x, y, data) => {
  const id = viewOfContents.get(event.sender.id)
  const record = views.get(id)
  if (!record) return
  send({ op: 'drag', id, kind, ...windowPoint(record, x, y), data: data || null })
})

ipcMain.on('tauri:ipc', (event, message) => {
  const id = viewOfContents.get(event.sender.id)
  if (id === undefined) return
  send({ op: 'ipc', id, url: event.senderFrame ? event.senderFrame.url : event.sender.getURL() }, Buffer.from(String(message)))
})

// As browsers give it: Node's `URL` has no origin for schemes it doesn't know
function originOf(url) {
  try {
    const parsed = new URL(url)
    return parsed.protocol === 'about:' || parsed.protocol === 'data:' ? null : `${parsed.protocol}//${parsed.host}`
  } catch {
    return null
  }
}

const preparedSessions = new WeakSet()

function prepareSession(ses) {
  if (preparedSessions.has(ses)) return
  preparedSessions.add(ses)
  const schemes = config.schemes || []
  if (schemes.length) {
    // Requests carry the view they come from to the app, which answers them per webview
    ses.webRequest.onBeforeSendHeaders({ urls: schemes.map(scheme => `${scheme}://*/*`) }, (details, callback) => {
      const id = viewOfContents.get(details.webContentsId)
      if (id !== undefined) details.requestHeaders['X-Tauri-Webview'] = String(id)
      callback({ requestHeaders: details.requestHeaders })
    })
  }
  for (const scheme of schemes) {
    ses.protocol.handle(scheme, async request => {
      const rid = ++protocolRequests
      const headers = []
      let view = null
      for (const [name, value] of request.headers) {
        if (name === 'x-tauri-webview') view = Number(value)
        else headers.push([name, value])
      }
      // Chromium leaves out the origin of a custom scheme's page, which Tauri's IPC checks
      if (!headers.some(([name]) => name === 'origin')) {
        const page = request.referrer || (views.has(view) ? views.get(view).contents.getURL() : '')
        const origin = originOf(page)
        if (origin) headers.push(['origin', origin])
      }
      const body = request.body ? Buffer.from(await request.arrayBuffer()) : null
      return new Promise(resolve => {
        pendingProtocol.set(rid, resolve)
        send({ op: 'protocol', rid, view, scheme, method: request.method, url: request.url, headers }, body)
      })
    })
  }
  // The download goes to a file of its own while the app decides where it goes, which may take
  // a save dialog, and moves there once both are done
  ses.on('will-download', (_, item, contents) => {
    const id = viewOfContents.get(contents.id)
    if (id === undefined) return
    const rid = ++downloadRequests
    const directory = path.join(app.getPath('userData'), 'Downloads')
    fs.mkdirSync(directory, { recursive: true })
    const temporary = path.join(directory, `${process.pid}-${rid}.part`)
    const download = { id, item, url: item.getURL(), temporary, answer: null, state: null }
    downloads.set(rid, download)
    item.setSavePath(temporary)
    item.once('done', (_, state) => {
      download.state = state
      finishDownload(rid)
    })
    send({ op: 'download', rid, id, url: download.url, path: path.join(app.getPath('downloads'), item.getFilename()) })
  })
}

function answerDownload(message) {
  const download = downloads.get(message.rid)
  if (!download) return
  download.answer = { allow: message.allow, path: message.path }
  if (!message.allow && !download.state) download.item.cancel()
  finishDownload(message.rid)
}

function finishDownload(rid) {
  const download = downloads.get(rid)
  if (!download.answer || !download.state) return
  downloads.delete(rid)
  const { id, url, temporary, answer } = download
  let success = download.state === 'completed' && answer.allow
  if (success) {
    try {
      fs.mkdirSync(path.dirname(answer.path), { recursive: true })
      try {
        fs.renameSync(temporary, answer.path)
      } catch (error) {
        if (error.code !== 'EXDEV') throw error
        // Copied beside it first, so a copy that fails leaves a file already there as it was
        const beside = fs.mkdtempSync(path.join(path.dirname(answer.path), '.download-'))
        try {
          fs.copyFileSync(temporary, path.join(beside, 'file'))
          fs.renameSync(path.join(beside, 'file'), answer.path)
        } finally {
          try { fs.rmSync(beside, { recursive: true, force: true }) } catch {}
        }
      }
    } catch (error) {
      console.error('tauri-runtime-electron: failed to save the download', error)
      success = false
    }
  }
  // What's left of it, once copied to another drive or not saved, which doesn't change the result
  try {
    // Unless it was saved where it already was
    if (!success || path.resolve(temporary) !== path.resolve(answer.path)) fs.rmSync(temporary, { force: true })
  } catch (error) {
    console.error('tauri-runtime-electron: failed to remove the download', error)
  }
  // The app's handler hears of downloads it allowed
  if (answer.allow) send({ op: 'download-done', id, url, path: answer.path, success })
}

function sessionFor(options) {
  if (options.incognito) return session.fromPartition(`tauri-incognito-${options.id}`)
  if (options.dataDirectory) return session.fromPath(options.dataDirectory)
  return session.defaultSession
}

function layout(entry) {
  if (entry.overlay) return placeOverlay(entry)
  placeShape(entry)
  const [width, height] = entry.win.getContentSize()
  for (const id of entry.views) {
    const record = views.get(id)
    if (!record) continue
    if (record.fullscreen) record.view.setBounds({ x: 0, y: 0, width, height })
    else if (record.fill) record.view.setBounds({ x: 0, y: 0, width, height })
  }
}

// What Electron rounds a frameless window and its shadow by
const WINDOW_RADIUS = 8

// Electron rounds the window, but the pages in it are drawn over that, so they're in a view of
// the window's shape, which clips them
function shapeWindow(entry) {
  if (!entry.rounded) return
  entry.shape = new View()
  entry.pages = new View()
  // It clips what's in it only with a layer of its own, which a blur gives it, even of nothing
  entry.shape.setBackgroundBlur(0)
  entry.shape.setBorderRadius(WINDOW_RADIUS)
  entry.shape.addChildView(entry.pages)
  entry.win.contentView.addChildView(entry.shape)
  placeShape(entry)
}

// Past the window's edges where its corners are square, as a view with a layer and no radius
// shows nothing
function placeShape({ win, shape, pages }) {
  if (!shape || win.isDestroyed()) return
  const [width, height] = win.getContentSize()
  const past = win.isMaximized() || win.isFullScreen() ? WINDOW_RADIUS : 0
  shape.setBounds({ x: -past, y: -past, width: width + past * 2, height: height + past * 2 })
  pages.setBounds({ x: past, y: past, width, height })
}

// Window commands

function createWindow(message, body) {
  const options = message.options
  const win = new BaseWindow({
    show: false,
    useContentSize: true,
    width: Math.round(options.width),
    height: Math.round(options.height),
    x: options.x === null || options.x === undefined ? undefined : Math.round(options.x),
    y: options.y === null || options.y === undefined ? undefined : Math.round(options.y),
    center: options.center,
    minWidth: options.minWidth ? Math.round(options.minWidth) : undefined,
    minHeight: options.minHeight ? Math.round(options.minHeight) : undefined,
    maxWidth: options.maxWidth ? Math.round(options.maxWidth) : undefined,
    maxHeight: options.maxHeight ? Math.round(options.maxHeight) : undefined,
    resizable: options.resizable,
    maximizable: options.maximizable,
    minimizable: options.minimizable,
    closable: options.closable,
    focusable: options.focusable,
    title: options.title,
    frame: options.decorations,
    transparent: options.transparent,
    hasShadow: options.shadow,
    alwaysOnTop: options.alwaysOnTop,
    skipTaskbar: options.skipTaskbar,
    backgroundColor: color(options.backgroundColor),
    icon: body && body.length ? nativeImage.createFromBitmap(body, { width: options.iconWidth, height: options.iconHeight }) : undefined,
  })
  const id = message.id
  const entry = { id, win, pages: win.contentView, views: [], closing: false, overlay: null, shadow: options.shadow !== false && !options.decorations, rounded: options.shadow !== false && !options.decorations && !options.transparent }
  windows.set(id, entry)
  shapeWindow(entry)
  const state = () => windowState(id)
  for (const name of ['resize', 'move', 'maximize', 'unmaximize', 'minimize', 'restore', 'enter-full-screen', 'leave-full-screen', 'show', 'hide']) {
    win.on(name, state)
  }
  win.on('resize', () => {
    layout(entry)
    for (const other of windows.values()) if (other.overlay && other.overlay.owner === id) placeOverlay(other)
  })
  for (const name of ['maximize', 'unmaximize', 'enter-full-screen', 'leave-full-screen']) {
    win.on(name, () => placeShape(entry))
  }
  win.on('focus', () => { state(); send({ op: 'window-event', id, event: 'focused', value: true }) })
  win.on('blur', () => { state(); send({ op: 'window-event', id, event: 'focused', value: false }) })
  win.on('close', event => {
    if (entry.closing) return
    event.preventDefault()
    send({ op: 'window-event', id, event: 'close-requested' })
  })
  win.on('closed', () => {
    for (const viewId of [...entry.views]) destroyView(viewId)
    windows.delete(id)
    send({ op: 'window-event', id, event: 'destroyed' })
  })
  if (options.maximized) win.maximize()
  if (options.fullscreen) win.setFullScreen(true)
  if (options.visible) {
    if (options.focus) win.show()
    else win.showInactive()
  }
  state()
}

function destroyWindow(id) {
  const entry = windows.get(id)
  if (!entry) return
  // Overlays in it live on, out of sight, for the next window they're shown in
  for (const other of windows.values()) {
    if (!other.overlay || other.overlay.owner !== id) continue
    detachOverlay(other)
    other.overlay.visible = false
    other.overlay.focused = false
    other.overlay.owner = null
    overlayState(other.id)
  }
  entry.closing = true
  if (entry.overlay) {
    detachOverlay(entry)
    for (const viewId of [...entry.views]) destroyView(viewId)
  }
  if (!entry.win.isDestroyed()) entry.win.destroy()
}

const windowCalls = {
  setTitle: (win, title) => win.setTitle(title),
  setContentSize: (win, width, height) => win.setContentSize(Math.round(width), Math.round(height)),
  setPosition: (win, x, y) => win.setPosition(Math.round(x), Math.round(y)),
  setMinimumSize: (win, width, height) => win.setMinimumSize(Math.round(width), Math.round(height)),
  setMaximumSize: (win, width, height) => win.setMaximumSize(Math.round(width), Math.round(height)),
  setResizable: (win, value) => win.setResizable(value),
  setMaximizable: (win, value) => win.setMaximizable(value),
  setMinimizable: (win, value) => win.setMinimizable(value),
  setClosable: (win, value) => win.setClosable(value),
  setFocusable: (win, value) => win.setFocusable(value),
  setAlwaysOnTop: (win, value) => win.setAlwaysOnTop(value),
  setSkipTaskbar: (win, value) => win.setSkipTaskbar(value),
  setFullScreen: (win, value) => win.setFullScreen(value),
  setIgnoreMouseEvents: (win, value) => win.setIgnoreMouseEvents(value, { forward: true }),
  setVisibleOnAllWorkspaces: (win, value) => win.setVisibleOnAllWorkspaces(value),
  setContentProtection: (win, value) => win.setContentProtection(value),
  setEnabled: (win, value) => win.setEnabled(value),
  setBackgroundColor: (win, value) => win.setBackgroundColor(color(value) || '#00000000'),
  setHasShadow: (win, value) => win.setHasShadow(value),
  maximize: win => win.maximize(),
  unmaximize: win => win.unmaximize(),
  minimize: win => win.minimize(),
  restore: win => win.restore(),
  show: win => win.show(),
  showInactive: win => win.showInactive(),
  hide: win => win.hide(),
  focus: win => win.focus(),
  close: win => win.close(),
  center: win => win.center(),
  flashFrame: (win, value) => win.flashFrame(value),
}

function callWindow(message, body) {
  const entry = windows.get(message.id)
  if (!entry || entry.win.isDestroyed()) return
  const args = message.args || []
  if (message.method === 'setIcon') {
    entry.win.setIcon(nativeImage.createFromBitmap(body, { width: args[0], height: args[1] }))
    return
  }
  if (entry.overlay) {
    if (message.method === 'close') return send({ op: 'window-event', id: message.id, event: 'close-requested' })
    const call = overlayCalls[message.method]
    if (call) {
      call(entry, ...args)
      if (message.method !== 'setTitle') {
        placeOverlay(entry)
        overlayState(message.id)
      }
    }
    return
  }
  windowCalls[message.method](entry.win, ...args)
}

// Webview commands

function createView(message) {
  const options = message.options
  const entry = windows.get(message.window)
  if (!entry) throw new Error(`no window ${message.window}`)
  const view = new WebContentsView({
    webPreferences: {
      preload: path.join(__dirname, 'preload.js'),
      contextIsolation: true,
      sandbox: true,
      nodeIntegrationInSubFrames: true,
      session: sessionFor(options),
      transparent: options.transparent,
      backgroundThrottling: options.backgroundThrottling,
      devTools: options.devtools,
      javascript: options.javascript,
      spellcheck: true,
      zoomFactor: options.zoom || 1,
    },
  })
  const contents = view.webContents
  prepareSession(contents.session)
  const record = { id: message.id, view, contents, window: message.window, fill: !options.bounds, bounds: options.bounds, scripts: options.scripts || [], dragTypes: options.dragTypes || [], zoom: options.zoom || 1, keys: false, fullscreen: false }
  views.set(message.id, record)
  viewOfContents.set(contents.id, message.id)
  record.background = options.backgroundColor ? color(options.backgroundColor) : options.transparent ? '#00000000' : '#ffffffff'
  view.setBackgroundColor(record.background)
  if (options.userAgent) contents.setUserAgent(options.userAgent)
  if (!options.zoomHotkeys) contents.setVisualZoomLevelLimits(1, 1).catch(() => {})
  setZoom(record, record.zoom)
  watchContents(record)
  watchCursor(record)
  entry.views.push(message.id)
  const host = ownerOf(entry) || entry
  host.pages.addChildView(view)
  if (entry.overlay) frameOverlayView(entry, record)
  if (entry.overlay) placeOverlay(entry)
  else {
    if (options.bounds) view.setBounds(roundBounds(options.bounds))
    else layout(entry)
    raiseOverlays(message.window)
  }
  if (options.url) load(contents, options.url)
  if (options.focus && !entry.overlay) contents.focus()
}

// The view's alone: Chromium zooms all pages of an origin together unless told otherwise, so a
// new one would zoom the others to its own until it's set. A load may put that back
function setZoom(record, zoom) {
  record.zoom = zoom
  const { contents } = record
  if (contents.getZoomMode() !== 'isolated') contents.setZoomMode('isolated')
  if (contents.getZoomFactor() !== zoom) contents.setZoomFactor(zoom)
}

// A load the page or the app replaces before it's done rejects, which is no error
function load(contents, url) {
  contents.loadURL(url).catch(() => {})
}

function roundBounds([x, y, width, height]) {
  return { x: Math.round(x), y: Math.round(y), width: Math.max(0, Math.round(width)), height: Math.max(0, Math.round(height)) }
}

function overlayFocus(record, focused) {
  const entry = windows.get(record.window)
  if (!entry || !entry.overlay || entry.overlay.focused === focused) return
  entry.overlay.focused = focused
  overlayState(entry.id)
  send({ op: 'window-event', id: entry.id, event: 'focused', value: focused })
}

function watchContents(record) {
  const { id, contents } = record
  contents.on('page-title-updated', (_, title) => send({ op: 'title', id, title }))
  contents.on('did-start-navigation', details => {
    if (details.isMainFrame && !details.isSameDocument) send({ op: 'page-load', id, event: 'started', url: details.url })
  })
  contents.on('did-finish-load', () => send({ op: 'page-load', id, event: 'finished', url: contents.getURL() }))
  contents.on('dom-ready', () => {
    const entry = windows.get(record.window)
    record.edge = null
    if (entry && entry.overlay) frameOverlayView(entry, record)
  })
  contents.on('did-navigate', (_, url) => send({ op: 'url', id, url }))
  contents.on('did-navigate-in-page', (_, url, isMainFrame) => { if (isMainFrame) send({ op: 'url', id, url }) })
  contents.on('render-process-gone', (_, details) => send({ op: 'gone', id, reason: details.reason }))
  contents.on('focus', () => overlayFocus(record, true))
  contents.on('blur', () => overlayFocus(record, false))
  // The page's zoom holds across its loads, as WebView2's and WKWebView's do
  contents.on('did-navigate', () => setZoom(record, record.zoom))
  // The new page's preload starts with no press, so neither does its passing on
  contents.on('did-navigate', () => {
    if (record.passTo && !record.passTo.contents.isDestroyed()) record.passTo.contents.sendInputEvent({ type: 'mouseLeave', x: 0, y: 0 })
    record.passTo = null
    record.pressing = false
  })
  const navigate = event => {
    if (!event.isMainFrame) return
    if (!ask({ op: 'navigation', id, url: event.url }).allow) event.preventDefault()
  }
  contents.on('will-navigate', navigate)
  contents.on('will-redirect', navigate)
  contents.setWindowOpenHandler(details => {
    const answer = ask({ op: 'new-window', id, url: details.url, features: details.features })
    if (answer.action === 'deny') return { action: 'deny' }
    return { action: 'allow' }
  })
  contents.on('before-input-event', (event, input) => {
    if (!record.keys) return
    if (ask({ op: 'key', id, event: toPreKeyEvent(input) }).handled) event.preventDefault()
  })
  // A page's fullscreen fills its window, as in a browser tab
  contents.on('enter-html-full-screen', () => {
    const entry = windows.get(record.window)
    if (!entry || entry.overlay) return
    record.fullscreen = true
    record.leaveFullscreen = !entry.win.isFullScreen()
    entry.win.setFullScreen(true)
    entry.pages.removeChildView(record.view)
    entry.pages.addChildView(record.view)
    layout(entry)
  })
  contents.on('leave-html-full-screen', () => {
    const entry = windows.get(record.window)
    record.fullscreen = false
    if (!entry) return
    if (record.leaveFullscreen) entry.win.setFullScreen(false)
    if (!record.fill && record.bounds) record.view.setBounds(roundBounds(record.bounds))
    layout(entry)
    raiseOverlays(record.window)
  })
  contents.on('context-menu', (_, params) => contextMenu(record, params))
  // A page asking to stay, as one with unsaved changes does, asks the user, as browsers do
  contents.on('will-prevent-unload', event => {
    const entry = windows.get(record.window)
    const host = entry && (ownerOf(entry) || entry)
    const options = {
      type: 'question',
      buttons: ['Leave', 'Stay'],
      defaultId: 0,
      cancelId: 1,
      title: 'Leave site?',
      message: 'Leave site?',
      detail: 'Changes you made may not be saved',
    }
    const choice = host && !host.win.isDestroyed() ? dialog.showMessageBoxSync(host.win, options) : dialog.showMessageBoxSync(options)
    if (choice === 0) event.preventDefault()
  })
}

// The edit menu of text fields and selections, and links, as a browser has them
function contextMenu(record, params) {
  const items = []
  const flags = params.editFlags
  if (params.isEditable && params.misspelledWord) {
    for (const suggestion of params.dictionarySuggestions.slice(0, 5)) {
      items.push({ label: suggestion, click: () => record.contents.replaceMisspelling(suggestion) })
    }
    if (!params.dictionarySuggestions.length) items.push({ label: 'No Suggestions', enabled: false })
    items.push(
      { label: 'Add to Dictionary', click: () => record.contents.session.addWordToSpellCheckerDictionary(params.misspelledWord) },
      { type: 'separator' },
    )
  }
  if (params.isEditable) {
    items.push(
      { label: 'Undo', role: 'undo', enabled: flags.canUndo },
      { label: 'Redo', role: 'redo', enabled: flags.canRedo },
      { type: 'separator' },
      { label: 'Cut', role: 'cut', enabled: flags.canCut },
      { label: 'Copy', role: 'copy', enabled: flags.canCopy },
      { label: 'Paste', role: 'paste', enabled: flags.canPaste },
      { type: 'separator' },
      { label: 'Select All', role: 'selectAll', enabled: flags.canSelectAll },
    )
  } else if (params.selectionText && params.selectionText.trim()) {
    items.push({ label: 'Copy', role: 'copy' })
  }
  if (params.linkURL && /^https?:/.test(params.linkURL)) {
    if (items.length) items.push({ type: 'separator' })
    items.push({ label: 'Copy Link Address', click: () => clipboard.writeText(params.linkURL) })
  }
  if (!items.length) return
  const entry = windows.get(record.window)
  const host = entry && (ownerOf(entry) || entry)
  Menu.buildFromTemplate(items).popup(host ? { window: host.win, frame: params.frame } : { frame: params.frame })
}

// Views passing the pointer to `record` stop, for when it goes or moves to another window
function stopPassingTo(record) {
  for (const other of views.values()) {
    if (other.passTo !== record) continue
    other.passTo = null
    other.pressing = false
    if (!other.contents.isDestroyed()) other.contents.send('tauri:pass-cursor', null)
  }
}

function destroyView(id) {
  const record = views.get(id)
  if (!record) return
  stopPassingTo(record)
  views.delete(id)
  viewOfContents.delete(record.contents.id)
  const entry = windows.get(record.window)
  if (entry) {
    entry.views = entry.views.filter(other => other !== id)
    const host = ownerOf(entry) || entry
    if (!host.win.isDestroyed()) host.pages.removeChildView(record.view)
  }
  if (!record.contents.isDestroyed()) record.contents.close()
}

function reparentView(id, windowId) {
  const record = views.get(id)
  const target = windows.get(windowId)
  if (!record || !target) return
  stopPassingTo(record)
  record.passTo = null
  record.pressing = false
  const from = windows.get(record.window)
  if (from) {
    from.views = from.views.filter(other => other !== id)
    const host = ownerOf(from) || from
    if (!host.win.isDestroyed()) host.pages.removeChildView(record.view)
  }
  record.window = windowId
  target.views.push(id)
  const host = ownerOf(target) || target
  host.pages.addChildView(record.view)
  if (target.overlay) placeOverlay(target)
  else {
    if (record.fill) layout(target)
    raiseOverlays(windowId)
  }
}

const viewCalls = {
  setBounds: (record, bounds) => {
    record.fill = false
    record.bounds = bounds
    const entry = windows.get(record.window)
    if (entry && entry.overlay) placeOverlay(entry)
    else if (!record.fullscreen) record.view.setBounds(roundBounds(bounds))
  },
  setVisible: (record, value) => {
    record.visible = value
    const entry = windows.get(record.window)
    if (entry && entry.overlay) placeOverlay(entry)
    else record.view.setVisible(value)
  },
  clip: (record, region) => {
    record.region = region || null
    record.view.setBackgroundColor(region ? '#00000000' : record.background)
    record.contents.send('tauri:clip', record.region)
  },
  setBackgroundColor: (record, value) => {
    record.background = color(value) || '#00000000'
    if (!record.region) record.view.setBackgroundColor(record.background)
  },
  setZoom,
  setAutoResize: (record, value) => { record.fill = value && !record.bounds },
  focus: record => record.contents.focus(),
  loadURL: (record, url) => load(record.contents, url),
  reload: record => record.contents.reload(),
  goBack: record => record.contents.navigationHistory.goBack(),
  goForward: record => record.contents.navigationHistory.goForward(),
  print: record => record.contents.print(),
  openDevTools: record => record.contents.openDevTools({ mode: 'detach' }),
  closeDevTools: record => record.contents.closeDevTools(),
  executeJavaScript: (record, script) => record.contents.executeJavaScript(script, true).catch(() => {}),
  setKeyEvents: (record, value) => { record.keys = value },
  setBorderRadius: (record, value) => record.view.setBorderRadius(Math.round(value)),
}

function devtools(record) {
  const target = record.contents.debugger
  if (!target.isAttached()) {
    target.attach('1.3')
    target.on('message', (_, method, params) => send({ op: 'devtools-event', id: record.id, method, params }))
  }
  return target
}

// Requests the app waits on, answered with a reply carrying their `rid`

function viewFor(message) {
  const record = views.get(message.id)
  if (!record || record.contents.isDestroyed()) throw new Error(`no webview ${message.id}`)
  return record
}

const requests = {
  cursor: () => cursor(),
  displays: () => displays(),
  canGoBack: message => viewFor(message).contents.navigationHistory.canGoBack(),
  canGoForward: message => viewFor(message).contents.navigationHistory.canGoForward(),
  isDevToolsOpened: message => viewFor(message).contents.isDevToolsOpened(),
  evaluate: async message => {
    const value = await viewFor(message).contents.executeJavaScript(message.script, true)
    return JSON.stringify(value === undefined ? null : value)
  },
  cookies: message => viewFor(message).contents.session.cookies.get(message.url ? { url: message.url } : {}),
  setCookie: message => viewFor(message).contents.session.cookies.set(message.cookie),
  removeCookie: message => viewFor(message).contents.session.cookies.remove(message.url, message.name),
  clearData: message => viewFor(message).contents.session.clearData(),
  capture: async message => {
    const image = await viewFor(message).contents.capturePage(message.rect || undefined)
    return { body: image.toPNG() }
  },
  devtools: message => devtools(viewFor(message)).sendCommand(message.command, message.params || {}),
  version: () => process.versions.chrome,
}

function handle(message, body) {
  switch (message.op) {
    case 'window-create': return createWindow(message, body)
    case 'window-destroy': return destroyWindow(message.id)
    case 'window-overlay': return makeOverlay(message.id, message.owner)
    case 'window': return callWindow(message, body)
    case 'view-create': return createView(message)
    case 'view-destroy': return destroyView(message.id)
    case 'view-reparent': return reparentView(message.id, message.window)
    case 'view': {
      const record = views.get(message.id)
      if (!record || record.contents.isDestroyed()) return
      viewCalls[message.method](record, ...(message.args || []))
      return
    }
    case 'protocol-response': {
      const resolve = pendingProtocol.get(message.rid)
      if (!resolve) return
      pendingProtocol.delete(message.rid)
      const status = message.status
      const nullBody = status === 101 || status === 204 || status === 205 || status === 304
      resolve(new Response(nullBody ? null : body, { status, headers: message.headers }))
      return
    }
    case 'request': {
      const answer = requests[message.method]
      Promise.resolve()
        .then(() => answer(message))
        .then(value => {
          if (value && value.body) send({ op: 'reply', rid: message.rid, value: null }, value.body)
          else send({ op: 'reply', rid: message.rid, value: value === undefined ? null : value })
        })
        .catch(error => send({ op: 'reply', rid: message.rid, error: String((error && error.message) || error) }))
      return
    }
    case 'download-answer': return answerDownload(message)
    case 'theme':
      nativeTheme.themeSource = message.theme || 'system'
      return
    case 'quit': return app.exit(message.code || 0)
    default:
      throw new Error(`unknown message ${message.op}`)
  }
}

// The app decides when Electron quits
app.on('window-all-closed', () => {})

// No menu, and with it none of Electron's default shortcuts, which reload, close and zoom
Menu.setApplicationMenu(null)

app.whenReady().then(async () => {
  // First, as the app takes no message before `ready`
  const pagesHaveWebgl = await webgl
  prepareSession(session.defaultSession)
  for (const name of ['display-added', 'display-removed', 'display-metrics-changed']) {
    screen.on(name, () => send({ op: 'displays', displays: displays() }))
  }
  // Whether pages are dark, the app's theme or the desktop's, for the windows' `theme`. On
  // Linux the desktop's comes from its settings portal after startup, as an update
  nativeTheme.on('updated', () => send({ op: 'dark', dark: nativeTheme.shouldUseDarkColors }))
  send({ op: 'ready', displays: displays(), version: process.versions.chrome, dark: nativeTheme.shouldUseDarkColors, webgl: pagesHaveWebgl })
  channel.resume()
})
channel.pause()
