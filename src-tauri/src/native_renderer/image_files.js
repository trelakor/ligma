// The files of a page's images, let go of while no one reads them, for Ligma
// to give back (see image_files.rs). Only runs with `LIGMA_IMAGE_FILES` set
//
// Figma's engine holds each image it's downloaded as the file came, 114 MB in
// a file of 1,700 images, though it's rarely read once decoded. Its wasm has
// none of them itself: it has a number for each, which its script looks up in
// a table that nothing outside that script ever sees. All of what's done with
// one, by the wasm or by Figma's scripts, is given what's in that table. So an
// entry there is made to read the file back from Ligma's copy as it's looked
// at, however that is, and nothing else has to be known of. Never a stand-in:
// the same bytes, or an error
//
// Only what Figma downloaded, so its servers have it, once Ligma has the very
// bytes on disk in a file it holds open, which can't be written to or removed
(() => {
  const hook = window.__ligmaHook;
  if (!hook || window.top !== window) return;
  // How long after a file came or was last read back it's let go of
  const UNREAD = 20000;
  const EVERY = 5000;
  // Smaller ones aren't worth it
  const LEAST = 16 << 10;
  const files = (hook.imageFiles = { letGo: 0, letGoMB: 0, heldMB: 0, read: 0, readMB: 0, readMs: 0, longestMs: 0, ahead: 0, aheadMs: 0, off: null });
  const off = (why) => {
    files.off ??= String(why).slice(0, 200);
  };

  // What Figma gives its wasm that's needed, by name: what puts a value in the
  // table and takes one out, and four questions `answered` without a file
  const NAMED = ["_JsValue_new", "_JsValue_deleteSlot", "_JsValue_length", "_JsValue_isUint8Array", "_JsValue_isUndefined", "_JsValue_isNull"];
  let slots = null;
  // Entries let go of, with how many bytes their file has
  const lengths = new Map();
  const answered = {
    _JsValue_length: (native) => (entry) => lengths.get(entry) ?? native(entry),
    _JsValue_isUint8Array: (native) => (entry) => lengths.has(entry) || native(entry),
    _JsValue_isUndefined: (native) => (entry) => !lengths.has(entry) && native(entry),
    _JsValue_isNull: (native) => (entry) => !lengths.has(entry) && native(entry),
  };
  // Whether those do what's expected of them with `table`
  const asExpected = (table, [put, free, length, isBytes, isUndefined, isNull]) => {
    if (!Array.isArray(table) || Object.getPrototypeOf(table) !== Array.prototype) return false;
    const values = [new Uint8Array(3), {}];
    const entries = values.map((value) => put(value));
    const right =
      entries.every((entry, i) => Number.isInteger(entry) && table[entry] === values[i] && !isUndefined(entry) && !isNull(entry)) &&
      entries.map((entry) => length(entry)).join() === "3,0" &&
      isBytes(entries[0]) &&
      !isBytes(entries[1]);
    for (const entry of entries) free(entry);
    return right && entries.every((entry) => table[entry] === undefined && isUndefined(entry));
  };
  const taken = (imports) => {
    if (slots || files.off) return imports;
    try {
      for (const [module, given] of Object.entries(imports ?? {})) {
        const keys = {};
        for (const key of Object.keys(given)) if (typeof given[key] === "function" && NAMED.includes(given[key].name)) keys[given[key].name] = key;
        if (!Object.keys(keys).length) continue;
        const missing = NAMED.find((name) => !keys[name]);
        if (missing) return off(`no ${missing}`), imports;
        // The table's looked at by a name all arrays have for just this long
        const NAME = "__ligmaTable";
        let table = null;
        Object.defineProperty(Array.prototype, NAME, {
          configurable: true,
          get() {
            table = this;
          },
        });
        try {
          given[keys._JsValue_length](NAME);
        } finally {
          delete Array.prototype[NAME];
        }
        if (!asExpected(table, NAMED.map((name) => given[keys[name]]))) return off("the engine's table isn't as expected"), imports;
        slots = table;
        const own = { ...given };
        for (const [name, make] of Object.entries(answered)) own[keys[name]] = make(given[keys[name]]);
        return { ...imports, [module]: own };
      }
    } catch (error) {
      off(error);
    }
    return imports;
  };
  for (const name of ["instantiate", "instantiateStreaming"]) {
    const native = WebAssembly[name];
    WebAssembly[name] = function (code, imports, ...rest) {
      return native.call(this, code, taken(imports), ...rest);
    };
  }

  // Each file Figma's downloaded by its image's hash: its array, held only by
  // whoever else does, its bytes, when it came or was last read back, and the
  // entries let go of
  const known = new Map();
  const fileOf = new WeakMap();
  const note = (hash, array) => {
    if (typeof hash !== "string" || !(array instanceof Uint8Array) || array.length < LEAST) return;
    const file = { hash, array: new WeakRef(array), bytes: array.length, since: performance.now(), letGo: new Set() };
    fileOf.set(array, file);
    known.set(hash, file);
  };
  let bindings;
  Object.defineProperty(window, "ImageCppBindings", {
    configurable: true,
    enumerable: true,
    get: () => bindings,
    set(value) {
      bindings = value;
      if (!value || typeof value !== "object") return;
      let downloaded;
      Object.defineProperty(value, "imageDownloaded", {
        configurable: true,
        enumerable: true,
        get: () => downloaded,
        set(native) {
          downloaded = function (hash, array) {
            try {
              note(hash, array);
            } catch {}
            return native.apply(this, arguments);
          };
        },
      });
    },
  });

  // On this site, where Ligma answers itself. Kept, as the page has to read
  // them back for as long as it's there
  let to = null;
  const page = `${Date.now()}-${Math.random()}`;
  const ask = (key) => {
    const request = new XMLHttpRequest();
    request.open("GET", to + key, false);
    // One the page waits for can't be told to give bytes, only text
    request.overrideMimeType("text/plain; charset=x-user-defined");
    request.send();
    return request;
  };
  // Memory Ligma puts a file in part by part, most in one
  let memory = null;
  window.chrome?.webview?.addEventListener("sharedbufferreceived", (event) => {
    const number = event.additionalData?.ligmaFiles;
    if (number) memory = { bytes: new Uint8Array(event.getBuffer()), number };
  });
  const readBack = ({ hash, bytes }) => {
    const array = new Uint8Array(bytes);
    let at = 0;
    for (; memory && at < bytes; at += memory.bytes.length) {
      if (ask(`file-${hash}-${memory.number}-${at}`).status !== 204) break;
      array.set(memory.bytes.subarray(0, bytes - at), at);
    }
    if (at >= bytes) return array;
    const { status, responseText: text } = ask(`file-${hash}`);
    if (status !== 200 || text.length !== bytes) throw new Error(`${status}, ${text.length} of ${bytes} bytes`);
    for (let i = 0; i < bytes; i++) array[i] = text.charCodeAt(i);
    return array;
  };
  const bring = (file) => {
    const still = file.array.deref();
    if (still) return still;
    const from = performance.now();
    let array;
    try {
      array = readBack(file);
    } catch (error) {
      // Once more, then as any error in Figma's page. None's let go of after
      off(`an image's file couldn't be read back: ${error}`);
      array = readBack(file);
    }
    const took = performance.now() - from;
    files.read++;
    files.readMB += file.bytes / 1e6;
    files.readMs += took;
    files.longestMs = Math.max(files.longestMs, took);
    fileOf.set(array, file);
    file.array = new WeakRef(array);
    return array;
  };

  // Entries let go of are holes, which the table's own prototype answers for,
  // so those that aren't take about as long to look up as they did. One
  // that's read is as any other again, till its file's gone unread as long
  let behind = null;
  const put = (entry, file, value) => {
    lengths.delete(entry);
    delete behind[entry];
    slots[entry] = value;
    file.letGo.delete(entry);
    files.letGo--;
    files.letGoMB -= file.bytes / 1e6;
  };
  const letGo = (entry, file) => {
    if (!behind) Object.setPrototypeOf(slots, (behind = Object.create(Array.prototype)));
    Object.defineProperty(behind, entry, {
      configurable: true,
      get() {
        const array = bring(file);
        file.since = performance.now();
        put(entry, file, array);
        return array;
      },
      set: (value) => put(entry, file, value),
    });
    delete slots[entry];
    lengths.set(entry, file.bytes);
    file.letGo.add(entry);
    files.letGo++;
    files.letGoMB += file.bytes / 1e6;
  };

  // Those about to be read, brought back first, many in one request that the
  // page doesn't stand still for. Reading one takes it a trip through the
  // browser, 2 ms or so but tens on a busy computer, and Figma reads a whole
  // file's in one go. Any that don't come are read as they're looked at, and
  // whoever's to read one waits no longer than `patience` for the next to.
  // None are let go of till all have come, as the first would be by then
  const BATCH = 4 << 20;
  const PATIENCE = 5000;
  // For a single image, which takes no time to read on most computers
  const LITTLE = 300;
  const next = new Set();
  let brought = [];
  let turn = null;
  let late = null;
  const batch = async () => {
    const asked = [];
    let size = 0;
    for (const file of next) {
      if (asked.length && size + file.bytes > BATCH) break;
      asked.push(file);
      size += file.bytes;
    }
    const from = performance.now();
    try {
      const answer = await fetch(`${to}files-back`, { method: "POST", body: JSON.stringify(asked.map((file) => file.hash)), cache: "no-store", credentials: "omit", signal: AbortSignal.timeout(PATIENCE) });
      const all = answer.status === 200 ? new Uint8Array(await answer.arrayBuffer()) : [];
      if (all.length !== size) throw new Error(`${answer.status}, ${all.length} of ${size} bytes`);
      let at = 0;
      for (const file of asked) {
        const array = file.array.deref() ?? all.slice(at, at + file.bytes);
        at += file.bytes;
        fileOf.set(array, file);
        file.array = new WeakRef(array);
        for (const entry of [...file.letGo]) put(entry, file, array);
        brought.push(file);
        files.ahead++;
      }
    } catch {
      next.clear();
    }
    files.aheadMs += performance.now() - from;
    for (const file of asked) next.delete(file);
    turn = next.size ? batch() : null;
    if (turn) return;
    for (const file of brought) file.since = performance.now();
    brought = [];
  };
  files.back = async (hashes, patience = PATIENCE) => {
    const wanted = Array.from(hashes, (hash) => known.get(hash)).filter((file) => file?.letGo.size);
    for (const file of wanted) next.add(file);
    if (wanted.length) turn ??= batch();
    while (wanted.some((file) => next.has(file))) {
      const now = turn;
      if (patience < PATIENCE && late === now) return;
      if (await Promise.race([now, new Promise((resolve) => setTimeout(resolve, patience, "late"))])) return void (late = now);
    }
  };
  window.__ligmaModules?.patch([
    {
      // Saving a copy of the file, with all of its images
      match: ["attemptActiveDocumentSave(", "save-as-actual", /;for\(let ([\w$]+) of [\w$]+\)\{let ([\w$]+)=[\w$]+\.[\w$]+\.getCompressedImage\(\1\);\2\?/],
      source: (source) => source.replace(/;(for\(let ([\w$]+) of ([\w$]+)\)\{let ([\w$]+)=[\w$]+\.[\w$]+\.getCompressedImage\(\2\);\4\?)/, ";await window.__ligmaHook?.imageFiles?.back?.($3);$1"),
    },
    {
      // An image's bytes for a plugin, or for Ligma as it brings back those
      // of an export
      match: ["getImageBytes(", "loadImageByHash(", /\basync function [\w$]+\(([\w$]+)\)\{try\{return\(0,[\w$]+\.[\w$]+\)\(\)\.getImageBytes\(\1\)/],
      source: (source) =>
        source.replace(/(\basync function [\w$]+\(([\w$]+)\)\{)(?=try\{return\(0,[\w$]+\.[\w$]+\)\(\)\.getImageBytes\(\2\))/, `$1await window.__ligmaHook?.imageFiles?.back?.([$2],${LITTLE});`),
    },
  ]);

  const hex = (buffer) => Array.from(new Uint8Array(buffer), (byte) => byte.toString(16).padStart(2, "0")).join("");
  const idle = () => new Promise((resolve) => requestIdleCallback(resolve, { timeout: 2000 }));
  let tried = false;
  const round = async () => {
    if (hook.pushTo) to = location.origin + hook.pushTo;
    if (!slots || !to) return;
    const unread = (file) => !turn && performance.now() - file.since > UNREAD;
    const asked = new Map();
    const digests = {};
    let held = 0;
    for (const [hash, file] of known) {
      const array = file.array.deref();
      if (!array && !file.letGo.size) known.delete(hash);
      if (!array) continue;
      held += file.bytes;
      if (!unread(file)) continue;
      digests[hash] = hex(await crypto.subtle.digest("SHA-256", array));
      asked.set(hash, file);
    }
    files.heldMB = held / 1e6;
    if (!asked.size) return;
    // Which of them Ligma has, the same to the bit
    const answer = await fetch(`${to}files`, { method: "POST", body: JSON.stringify({ page, files: digests }), cache: "no-store", credentials: "omit" });
    const has = answer.status === 200 ? await answer.json() : [];
    await idle();
    const ready = new Set();
    for (const hash of has) if (asked.has(hash) && unread(asked.get(hash))) ready.add(asked.get(hash));
    if (!ready.size) return;
    if (!tried) {
      const [file] = ready;
      const array = file.array.deref();
      if (!array) return;
      if (!readBack(file).every((byte, i) => byte === array[i])) throw new Error("a file came back otherwise");
      tried = true;
    }
    for (let entry = 0; entry < slots.length; entry++) {
      if (lengths.has(entry)) continue;
      const file = slots[entry] instanceof Uint8Array && fileOf.get(slots[entry]);
      if (file && ready.has(file)) letGo(entry, file);
    }
  };
  const again = () =>
    setTimeout(async () => {
      try {
        await round();
      } catch (error) {
        off(error);
      }
      if (!files.off) again();
    }, EVERY);
  again();
})();
