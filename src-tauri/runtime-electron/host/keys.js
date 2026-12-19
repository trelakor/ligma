// Electron's `before-input-event` input as the runtime's PreKeyEvent, with
// the Windows virtual-key code CEF gives on every platform

// Keys with one virtual-key code wherever they are and whatever they type
const BY_CODE = {
  Backspace: 0x08,
  Tab: 0x09,
  Enter: 0x0d,
  NumpadEnter: 0x0d,
  ShiftLeft: 0x10,
  ShiftRight: 0x10,
  ControlLeft: 0x11,
  ControlRight: 0x11,
  AltLeft: 0x12,
  AltRight: 0x12,
  Pause: 0x13,
  CapsLock: 0x14,
  Escape: 0x1b,
  Space: 0x20,
  PageUp: 0x21,
  PageDown: 0x22,
  End: 0x23,
  Home: 0x24,
  ArrowLeft: 0x25,
  ArrowUp: 0x26,
  ArrowRight: 0x27,
  ArrowDown: 0x28,
  PrintScreen: 0x2c,
  Insert: 0x2d,
  Delete: 0x2e,
  MetaLeft: 0x5b,
  MetaRight: 0x5c,
  ContextMenu: 0x5d,
  NumpadMultiply: 0x6a,
  NumpadAdd: 0x6b,
  NumpadSubtract: 0x6d,
  NumpadDivide: 0x6f,
  NumLock: 0x90,
  ScrollLock: 0x91,
  Semicolon: 0xba,
  Equal: 0xbb,
  Comma: 0xbc,
  Minus: 0xbd,
  Period: 0xbe,
  Slash: 0xbf,
  Backquote: 0xc0,
  BracketLeft: 0xdb,
  Backslash: 0xdc,
  BracketRight: 0xdd,
  Quote: 0xde,
  IntlBackslash: 0xe2,
};

// What the number pad's keys are with Num Lock off, by `key`
const NUMPAD_BY_KEY = {
  Insert: 0x2d,
  Delete: 0x2e,
  End: 0x23,
  Home: 0x24,
  PageUp: 0x21,
  PageDown: 0x22,
  ArrowLeft: 0x25,
  ArrowUp: 0x26,
  ArrowRight: 0x27,
  ArrowDown: 0x28,
  Clear: 0x0c,
};

function keyCode(input) {
  const code = input.code || "";
  const key = input.key || "";
  // The number pad types digits or moves the caret, by Num Lock
  if (code.startsWith("Numpad") && !(code in BY_CODE)) {
    if (key in NUMPAD_BY_KEY) return NUMPAD_BY_KEY[key];
    if (/^Numpad[0-9]$/.test(code)) return 0x60 + Number(code[6]);
    if (code === "NumpadDecimal") return 0x6e;
    return 0;
  }
  if (code in BY_CODE) return BY_CODE[code];
  const fkey = /^F([0-9]{1,2})$/.exec(code);
  if (fkey && fkey[1] >= 1 && fkey[1] <= 24) return 0x6f + Number(fkey[1]);
  // A letter or digit is the one the layout types (T is VK_T wherever it
  // is on the keyboard), as Chromium has it
  if (/^[a-z]$/i.test(key)) return key.toUpperCase().charCodeAt(0);
  if (/^[0-9]$/.test(key)) return key.charCodeAt(0);
  // Layouts that type neither there (Cyrillic, a shifted digit) fall back
  // to the key's US meaning, as Chromium does
  const letter = /^Key([A-Z])$/.exec(code);
  if (letter) return letter[1].charCodeAt(0);
  const digit = /^Digit([0-9])$/.exec(code);
  if (digit) return digit[1].charCodeAt(0);
  return 0;
}

const KINDS = { keyDown: "keyDown", rawKeyDown: "keyDown", keyUp: "keyUp", char: "char" };

/**
 * @param {Electron.Input} input from `webContents.on("before-input-event")`
 * @returns {{kind: "keyDown"|"keyUp"|"char", keyCode: number, ctrl: boolean,
 *   shift: boolean, alt: boolean, meta: boolean, repeat: boolean}}
 */
function toPreKeyEvent(input) {
  const kind = KINDS[input.type] || "keyDown";
  return {
    kind,
    // A typed character has no key; its code point stands in, as in CEF
    keyCode: kind === "char" ? (input.key || "").codePointAt(0) || 0 : keyCode(input),
    ctrl: !!input.control,
    shift: !!input.shift,
    alt: !!input.alt,
    meta: !!input.meta,
    repeat: !!input.isAutoRepeat,
  };
}

module.exports = { toPreKeyEvent, keyCode };
