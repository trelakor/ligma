// Runs in every frame before its page does. Tauri's scripts run in the page's own world, ahead
// of the page's scripts and outside its content security policy, as Tauri's other runtimes
// run them
'use strict'

const { contextBridge, ipcRenderer, webFrame } = require('electron')

const mainFrame = window === window.top

const { scripts, dragTypes, region: clipped, corners: rounded } = ipcRenderer.sendSync('tauri:scripts', mainFrame)

// Clipped by the app (`clip`): the page shows only its region, `{ add, cut }` in logical pixels,
// and is transparent elsewhere, for the view beneath to show. The pointer there goes on to it
// (see `tauri:pass` in main.js): these listeners come first, ahead of the page's own
if (mainFrame) {
  let region = clipped
  // Pressed outside the region, the press goes on there until it's let go, and its click
  // with it; pressed inside, it stays the page's, as a window keeps its own; the pointer's
  // outside it, and what cursor the page there wants
  let pressing = false
  let ending = false
  let own = false
  let outside = false
  let cursor = null
  const style = document.createElement('style')
  const cursorStyle = document.createElement('style')
  const zoom = () => webFrame.getZoomFactor()
  const single = buttons => buttons !== 0 && (buttons & (buttons - 1)) === 0
  const inShape = ([left, top, right, bottom, radius], x, y) => {
    if (x < left || x >= right || y < top || y >= bottom) return false
    const cx = Math.min(Math.max(x, left + radius), right - radius)
    const cy = Math.min(Math.max(y, top + radius), bottom - radius)
    return (x - cx) ** 2 + (y - cy) ** 2 <= radius ** 2
  }
  const inside = event => {
    const [x, y] = [event.clientX * zoom(), event.clientY * zoom()]
    return region.add.some(shape => inShape(shape, x, y)) && !region.cut.some(shape => inShape(shape, x, y))
  }
  // The page's corners rounded by this much, `[top left, top right, bottom right, bottom left]`
  // in logical pixels, for a view whose corners aren't all the window's, or null (`roundCorners`
  // in main.js)
  let corners = rounded
  let clipsCorners = false
  const color = element => {
    const value = element ? getComputedStyle(element).backgroundColor : 'transparent'
    return value === 'transparent' || /^rgba\(.*, 0\)$/.test(value) ? null : value
  }
  // Not a page that scrolls altogether, as what's clipped would scroll with it
  const still = root => {
    const hidden = [root, document.body].some(element => element && /hidden|clip/.test(getComputedStyle(element).overflowY))
    return hidden || root.scrollHeight <= root.clientHeight
  }
  const draw = () => {
    const root = document.documentElement
    if (!root) return
    const rounds = !!corners && !!document.body && still(root)
    if (rounds !== clipsCorners) {
      clipsCorners = rounds
      ipcRenderer.send('tauri:corners', rounds)
    }
    if (!region && !rounds) {
      style.remove()
      cursorStyle.remove()
      return
    }
    // The root's colour covers all of the view, clipped or not, so it's painted beneath the page
    // instead, as the body's is where the root has none. Read with this style off. Not fixed in
    // place, as that's a layer of its own, and text over it would lose its subpixels
    if (style.sheet) style.sheet.disabled = true
    const background = color(root) || color(document.body) || 'Canvas'
    if (style.sheet) style.sheet.disabled = false
    const z = zoom()
    const rules = ['min-height: 100vh !important', 'background: linear-gradient(transparent, transparent) !important']
    if (region) {
      // A mask, not a clip path, as a path can't take shapes out of overlapping ones. Over what
      // the page shows, scrolled as it is and whatever its root's size, though Chromium masks
      // nothing of a root without any
      const [width, height] = [innerWidth, innerHeight]
      const shape = ([left, top, right, bottom, radius], fill) =>
        `<rect x="${left / z}" y="${top / z}" width="${Math.max(0, right - left) / z}" height="${Math.max(0, bottom - top) / z}" rx="${radius / z}" fill="${fill}"/>`
      const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}">${region.add.map(s => shape(s, 'white')).join('')}${region.cut.map(s => shape(s, 'black')).join('')}</svg>`
      rules.push(`mask: url("data:image/svg+xml,${encodeURIComponent(svg)}") ${scrollX}px ${scrollY}px / ${width}px ${height}px no-repeat no-clip luminance !important`)
    }
    if (rounds) rules.push(`clip-path: inset(0 0 calc(100% - 100vh) 0 round ${corners.map(radius => `${radius / z}px`).join(' ')}) !important`)
    const css = `
      html { ${rules.join('; ')}; }
      html::before { content: ""; position: absolute; inset: 0; z-index: -2147483647; background: ${background}; pointer-events: none; }
    `
    if (style.textContent !== css) style.textContent = css
    if (!style.isConnected) root.append(style)
  }
  const showCursor = () => {
    cursorStyle.textContent = cursor && outside ? `html { cursor: ${cursor} !important; }` : ''
    if (region && !cursorStyle.isConnected && document.documentElement) document.documentElement.append(cursorStyle)
  }
  const modifiers = event => [
    event.shiftKey && 'shift', event.ctrlKey && 'control', event.altKey && 'alt', event.metaKey && 'meta',
    event.buttons & 1 && 'leftButtonDown', event.buttons & 2 && 'rightButtonDown', event.buttons & 4 && 'middleButtonDown',
  ].filter(Boolean)
  const pass = (type, event) => ipcRenderer.send('tauri:pass', {
    type, x: event.clientX, y: event.clientY, button: event.button, buttons: event.buttons, clickCount: event.detail,
    // Wheel deltas in the page's zoomed pixels, and Electron's in the window's
    modifiers: modifiers(event), deltaX: event.deltaX * zoom(), deltaY: event.deltaY * zoom(),
  })
  const leave = () => {
    if (!outside) return
    outside = false
    ipcRenderer.send('tauri:pass', { type: 'leave', x: 0, y: 0 })
    showCursor()
  }
  const passed = { mousedown: 'down', mouseup: 'up', mousemove: 'move', wheel: 'wheel' }
  // A press whose release was lost, to a drag or a menu, ends as the next starts or a move shows
  // no button held
  const fresh = event => (event.type === 'pointerdown' || event.type === 'mousedown') && single(event.buttons)
  const take = event => {
    if (fresh(event) || (!event.buttons && (event.type === 'pointermove' || event.type === 'mousemove'))) {
      if (!fresh(event) || event.type === 'pointerdown') own = false
      pressing = false
    }
    // Off the page altogether
    if (event.type === 'mouseleave' && event.target === document.documentElement) {
      if (!pressing) leave()
      return
    }
    if (ending && ['click', 'dblclick', 'auxclick'].includes(event.type)) {
      event.stopImmediatePropagation()
      event.preventDefault()
      return
    }
    if (!region || (!pressing && (own || inside(event)))) {
      if (!region) return
      // The pointer's, as a page that stops it gets no mouse events
      if (event.type === 'pointerdown') own = true
      if (event.type === 'mouseup' && !event.buttons) own = false
      leave()
      return
    }
    event.stopImmediatePropagation()
    // The pointer's own stay, as stopping them would stop the mouse's after them
    if (event.cancelable && !event.type.startsWith('pointer')) event.preventDefault()
    if (!outside) {
      outside = true
      showCursor()
    }
    const type = passed[event.type]
    if (!type) return
    if (type === 'down') pressing = true
    pass(type, event)
    if (type === 'up' && !event.buttons) {
      pressing = false
      ending = true
      setTimeout(() => { ending = false })
      // Let go off the page, which hears nothing more of the pointer
      if (event.clientX < 0 || event.clientY < 0 || event.clientX >= innerWidth || event.clientY >= innerHeight) leave()
    }
  }
  // Added now, clipped or not, as the page's own come first once it has loaded
  for (const type of ['pointerdown', 'pointermove', 'pointerup', 'pointerover', 'pointerout', 'pointerenter', 'pointerleave', 'mousedown', 'mousemove', 'mouseup', 'mouseover', 'mouseout', 'mouseenter', 'mouseleave', 'click', 'dblclick', 'auxclick', 'contextmenu', 'wheel']) {
    addEventListener(type, take, { capture: true, passive: false })
  }
  // Redrawn as the page changes its colour, which it does with its root's or body's class or
  // style, or its size, or as the system's theme changes. Not at once, as the page may change
  // them often, and reading the colour has Chromium style all of it again
  let queued = 0
  const redraw = () => {
    if ((region || corners) && !queued) queued = setTimeout(() => { queued = 0; draw() }, 250)
  }
  const watched = new MutationObserver(redraw)
  const sized = new ResizeObserver(redraw)
  if (document.documentElement) watched.observe(document.documentElement, { attributes: true })
  addEventListener('resize', () => region ? draw() : redraw())
  document.addEventListener('scroll', event => { if (region && event.target === document) draw() }, { passive: true })
  addEventListener('DOMContentLoaded', () => {
    if (document.body) {
      watched.observe(document.body, { attributes: true })
      sized.observe(document.body)
    }
    draw()
  })
  addEventListener('load', draw)
  matchMedia('(prefers-color-scheme: dark)').addEventListener('change', draw)
  ipcRenderer.on('tauri:clip', (_, value) => {
    if (!value) {
      leave()
      pressing = own = false
    }
    region = value
    draw()
    showCursor()
  })
  ipcRenderer.on('tauri:corners', (_, value) => {
    corners = value
    draw()
  })
  ipcRenderer.on('tauri:pass-cursor', (_, value) => {
    cursor = value
    showCursor()
  })
}

for (const script of scripts) {
  webFrame.executeJavaScript(script)
}

contextBridge.exposeInMainWorld('ipc', {
  postMessage: message => ipcRenderer.send('tauri:ipc', String(message)),
})

// Where the pointer is in the page, which on Wayland is all an app can know of it
if (mainFrame) {
  let last = 0
  const report = (kind, event) => ipcRenderer.send('tauri:pointer', kind, event.clientX, event.clientY, event.buttons)
  const options = { capture: true, passive: true }
  addEventListener('pointermove', event => {
    const now = performance.now()
    if (now - last < 16) return
    last = now
    report('move', event)
  }, options)
  for (const kind of ['pointerdown', 'pointerup', 'contextmenu']) addEventListener(kind, event => report(kind, event), options)
  // A drag and drop takes the pointer from the page, which then sees no `pointerup`: the button
  // is let go as the drag ends, here or in the page dropped on
  for (const kind of ['dragend', 'drop']) addEventListener(kind, event => ipcRenderer.send('tauri:pointer', 'up', event.clientX, event.clientY, 0), options)
  // Only off the page, not one of its elements
  document.addEventListener('pointerleave', event => {
    if (event.target === document || event.target === document.documentElement) report('leave', event)
  }, options)
}

// Drags of the types the app takes from this page (`on_drag_drop`) go to the app, not the page:
// these listeners come first, being added before the page's own
if (dragTypes.length) {
  const taken = event => event.dataTransfer && dragTypes.some(type => event.dataTransfer.types.includes(type))
  const take = event => {
    event.preventDefault()
    event.stopImmediatePropagation()
  }
  let last = 0
  const over = event => {
    if (!taken(event)) return
    take(event)
    event.dataTransfer.dropEffect = 'move'
    const now = performance.now()
    if (now - last < 16) return
    last = now
    ipcRenderer.send('tauri:drag', 'over', event.clientX, event.clientY)
  }
  addEventListener('dragenter', over, true)
  addEventListener('dragover', over, true)
  addEventListener('dragleave', event => {
    if (!taken(event)) return
    take(event)
    // Only off the page, not from one of its elements to another
    if (!event.relatedTarget) ipcRenderer.send('tauri:drag', 'leave', 0, 0)
  }, true)
  addEventListener('drop', event => {
    if (!taken(event)) return
    take(event)
    const data = {}
    for (const type of dragTypes) if (event.dataTransfer.types.includes(type)) data[type] = event.dataTransfer.getData(type)
    ipcRenderer.send('tauri:drag', 'drop', event.clientX, event.clientY, data)
  }, true)
}
