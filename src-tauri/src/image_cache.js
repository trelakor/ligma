// The image cache's part in Figma's page (see image_cache.rs)
(() => {
  if (location.hostname !== "www.figma.com" || window.top !== window) return;
  const NAME = "ligma-images";
  const KEY = "ligma-image-cache";
  // There while anything's kept, for a page opened after the setting's been
  // turned off to know it has to be deleted
  const KEPT = "ligma-image-cache-kept";
  const HOUR = 3600e3;
  const DAY = 24 * HOUR;
  const MB = 1024 * 1024;
  // How long it takes for having used an image to count half as much
  const HALF_LIFE = 7 * DAY;
  // How much more an image has to be worth than one it'd take the place of.
  // Without it, a file with more images than fit would push out its own
  // first ones for its last ones each time it's opened, and find none of
  // those it asks for
  const MARGIN = 3 * DAY;
  // How long an image is looked for before it's downloaded after all, in
  // turns, as a page that's been busy for longer has yet to hear of it
  const LOOK_MS = 400;
  const LOOK_TURNS = 4;
  const WRITE_AFTER_MS = 2000;
  const WRITE_AT_BYTES = 32 * MB;
  const MOST_WAITING_BYTES = 256 * MB;
  const CLOSE_AFTER_MS = 20000;

  // `{ on, rev, limit, files }`: the most bytes to keep, and the keys of the
  // files to keep images of, null for all. As when the tab was made, where a
  // page loaded later may find newer in `localStorage`
  let config = __LIGMA_IMAGE_CACHE__;
  try {
    const stored = JSON.parse(localStorage.getItem(KEY));
    if (stored?.rev > config.rev) config = stored;
  } catch {}

  const FILE = /^\/(?:design|file|board|slides|make|site|buzz|spec|proto|deck|presenter)\/([^/]+)/;
  const keeps = (file) => !config.files || config.files.includes(file);
  // The file in this page, if its images are to be kept
  const currentFile = () => {
    const file = FILE.exec(location.pathname)?.[1];
    return file && keeps(file) ? file : null;
  };

  // What an image is worth keeping for: when it was last used, in ms, later
  // the more often it was before that
  const worthAgain = (worth, now) => now + HALF_LIFE * Math.log2(2 ** Math.max((worth - now) / HALF_LIFE, -1000) + 1);
  // Small ones take about as long to ask for as large ones, so more time's
  // saved with the same storage
  const worthNew = (size, now) => now + HALF_LIFE * Math.min(2, Math.log2(1 + (64 * 1024) / size));

  // --- Storage ---
  const done = (request) =>
    new Promise((resolve, reject) => {
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
  // In a storage bucket of its own where there are any, as what's in one is
  // cleared as a whole when the disk's full, and Figma keeps unsaved changes
  // in the other
  // Held on to, as Chromium stops answering a bucket's databases once the
  // bucket itself is garbage collected
  let bucket = null;
  const databases = async () => {
    if (!navigator.storageBuckets) return indexedDB;
    bucket = await navigator.storageBuckets.open(NAME);
    return bucket.indexedDB;
  };
  let opened = null;
  // Whether it's taking too long to open, for the rest not to wait on it too
  let stuck = false;
  let closing = 0;
  const close = () => {
    clearTimeout(closing);
    const closed = opened;
    opened = null;
    closed?.then((db) => db.close(), () => {});
  };
  // Closed again once it isn't used for a while, as one that's open keeps
  // others from deleting it while its tab's suspended
  const database = () => {
    clearTimeout(closing);
    closing = setTimeout(close, CLOSE_AFTER_MS);
    return (opened ??= (async () => {
      try {
        localStorage.setItem(KEPT, "1");
      } catch {}
      const request = (await databases()).open(NAME, 1);
      request.onupgradeneeded = () => {
        const db = request.result;
        db.createObjectStore("images");
        // `{ hash, file, size, worth, at }`, with the file it was last used in
        const uses = db.createObjectStore("uses", { keyPath: "hash" });
        uses.createIndex("worth", "worth");
        uses.createIndex("file", "file");
        db.createObjectStore("totals");
      };
      const db = await done(request);
      stuck = false;
      db.onversionchange = close;
      db.onclose = close;
      return db;
    })().catch((error) => {
      opened = null;
      throw error;
    }));
  };
  // One change at a time across tabs, as changes wait for each other, and
  // whole or not at all
  const change = async (run) => {
    const db = await database();
    const transaction = db.transaction(["images", "uses", "totals"], "readwrite", { durability: "relaxed" });
    const finished = new Promise((resolve, reject) => {
      transaction.oncomplete = resolve;
      transaction.onabort = () => reject(transaction.error ?? new Error("not written"));
    });
    finished.catch(() => {});
    const store = (name) => transaction.objectStore(name);
    try {
      const totals = (await done(store("totals").get("all"))) ?? { bytes: 0 };
      const drop = ({ hash, size }) => {
        store("uses").delete(hash);
        store("images").delete(hash);
        totals.bytes -= size;
      };
      const first = async (index, range) => (await done(store("uses").index(index).openCursor(range)))?.value ?? null;
      const result = await run({ store, totals, drop, first });
      store("totals").put(totals, "all");
      await finished;
      return result;
    } catch (error) {
      try {
        transaction.abort();
      } catch {}
      throw error;
    }
  };

  // --- Finding images ---
  // Those asked for at once are looked up together
  let asked = new Map();
  const lookUp = async (looked) => {
    try {
      const store = (await database()).transaction("images").objectStore("images");
      for (const [hash, { answer }] of looked) {
        const request = store.get(hash);
        request.onsuccess = () => answer(request.result ?? null);
        request.onerror = () => answer(null);
      }
    } catch {
      for (const { answer } of looked.values()) answer(null);
    }
  };
  // An image as a Blob, or null where it isn't kept
  const find = (hash) => {
    if (!config.on || stuck) return Promise.resolve(null);
    if (!asked.size)
      queueMicrotask(() => {
        const looked = asked;
        asked = new Map();
        lookUp(looked);
      });
    let one = asked.get(hash);
    if (!one) {
      one = {};
      one.found = new Promise((resolve) => {
        let turns = 0;
        let ready = false;
        database().then(() => (ready = true), () => {});
        const late = setInterval(() => {
          if (++turns < LOOK_TURNS) return;
          if (!ready) stuck = true;
          one.answer(null);
        }, LOOK_MS);
        one.answer = (blob) => {
          clearInterval(late);
          resolve(blob);
        };
      });
      asked.set(hash, one);
    }
    return one.found;
  };

  // --- Keeping images ---
  let waiting = [];
  let waitingBytes = 0;
  let writing = null;
  // An image worth less than this wouldn't get in, as told by one that
  // didn't. There's no use in copying the rest of a file that doesn't fit
  let least = -Infinity;
  const later = (entry) => {
    waiting.push(entry);
    waitingBytes += entry.blob?.size ?? 0;
    if (waitingBytes >= WRITE_AT_BYTES) write();
    else writing ??= setTimeout(write, WRITE_AFTER_MS);
  };
  const keep = ({ file, hash, lost }, response, type) => {
    const size = response instanceof ArrayBuffer ? response.byteLength : response instanceof Blob ? response.size : 0;
    if (!size || size + waitingBytes > MOST_WAITING_BYTES || size > config.limit || worthNew(size, Date.now()) < least) return;
    // Copied now, as Figma hands what it's downloaded to a worker
    later({ file, hash, size, lost, blob: new Blob([response], { type }) });
  };
  const hex = (buffer) => Array.from(new Uint8Array(buffer), (byte) => byte.toString(16).padStart(2, "0")).join("");
  const isImage = async ({ hash, blob }) => !blob || hex(await crypto.subtle.digest("SHA-1", await blob.arrayBuffer())) === hash;

  const writeNow = async (entries) => {
    const checked = [];
    for (const entry of entries) if (await isImage(entry)) checked.push(entry);
    if (!config.on || !checked.length) return;
    // Where it shares its storage with Figma, no more than half of it
    if (!navigator.storageBuckets) {
      const { usage, quota } = await navigator.storage.estimate();
      if (usage > quota / 2) least = Infinity;
    }
    await change(async ({ store, totals, drop, first }) => {
      const now = Date.now();
      for (const { file, hash, size, blob, lost } of checked) {
        if (!keeps(file)) continue;
        const use = await done(store("uses").get(hash));
        if (use) {
          if (lost) store("images").put(blob, hash);
          // A file that's opened over and over in an hour is one use of it
          if (now - use.at > HOUR) store("uses").put({ ...use, file, worth: worthAgain(use.worth, now), at: now });
          continue;
        }
        if (!blob) continue;
        const worth = worthNew(size, now);
        // Makes room by taking out what's worth least, or leaves it be
        let room = true;
        while (room && totals.bytes + size > config.limit) {
          const last = await first("worth");
          room = !!last && last.worth <= worth - MARGIN;
          if (room) drop(last);
          else if (last) least = Math.max(least, last.worth + MARGIN);
        }
        if (!room) continue;
        store("uses").put({ hash, file, size, worth, at: now });
        store("images").put(blob, hash);
        totals.bytes += size;
      }
    });
  };
  // One after another
  let work = Promise.resolve();
  const after = (run) => (work = work.then(run, run));
  const write = () => {
    clearTimeout(writing);
    writing = null;
    const entries = waiting;
    waiting = [];
    waitingBytes = 0;
    after(() => writeNow(entries)).catch((error) => {
      // The disk's full
      if (error?.name === "QuotaExceededError") least = Infinity;
    });
  };

  // Takes out what's past the limit, and what's of files to keep none of,
  // after either's changed. A few hundred at a time, for images looked up
  // meanwhile not to wait
  const trim = async () => {
    const limits = JSON.stringify([config.limit, config.files]);
    for (let more = true; more && config.on; ) {
      more = await change(async ({ store, totals, drop, first }) => {
        // Done by another tab, or before
        if ((await done(store("totals").get("limits"))) === limits) return false;
        const unkept = await new Promise((resolve, reject) => {
          const files = [];
          const request = store("uses").index("file").openKeyCursor(null, "nextunique");
          request.onerror = () => reject(request.error);
          request.onsuccess = () => {
            const cursor = request.result;
            if (!cursor) return resolve(files);
            if (!keeps(cursor.key)) files.push(cursor.key);
            cursor.continue();
          };
        });
        const next = async () => {
          while (unkept.length) {
            const use = await first("file", IDBKeyRange.only(unkept[0]));
            if (use) return use;
            unkept.shift();
          }
          return totals.bytes > config.limit ? first("worth") : null;
        };
        for (let left = 300; left--; ) {
          const use = await next();
          if (!use) {
            store("totals").put(limits, "limits");
            return false;
          }
          drop(use);
        }
        return true;
      });
    }
  };

  const forget = async () => {
    close();
    try {
      if (!localStorage.getItem(KEPT)) return;
    } catch {}
    await done((await databases()).deleteDatabase(NAME));
    await navigator.storageBuckets?.delete(NAME);
    if (!config.on) localStorage.removeItem(KEPT);
  };

  const apply = (next) => {
    config = next;
    least = -Infinity;
    if (config.on) after(trim).catch(() => {});
    else {
      waiting = [];
      waitingBytes = 0;
      after(forget).catch(() => {});
    }
  };

  // --- For Settings, through Ligma ---
  const read = async () => {
    const totals = await done((await database()).transaction("totals").objectStore("totals").get("all"));
    return totals ?? { bytes: 0 };
  };
  const clear = async () => {
    await change(async ({ store, totals }) => {
      store("images").clear();
      store("uses").clear();
      totals.bytes = 0;
    });
    least = -Infinity;
    return read();
  };
  const answers = {};
  const cache = {
    apply(next) {
      try {
        localStorage.setItem(KEY, JSON.stringify(next));
      } catch {}
      apply(next);
    },
    find,
    // What `run` gives is in `answers` under `id` once it's there
    ask(id, run) {
      // Read right away, as there may be hundreds of images left to write
      const asking = config.on ? (run === "clear" ? after(clear) : read()) : Promise.reject(new Error("off"));
      asking.then((answer) => (answers[id] = answer), (error) => (answers[id] = { error: String(error?.message ?? error) }));
    },
    answers,
  };
  Object.defineProperty(window, "__ligmaImageCache", { value: cache });
  window.__ligmaDom?.follow(KEY, (stored) => stored.rev > config.rev && apply(stored));

  // --- Figma's downloads ---
  // Figma asks its server for the address of each image, which it only gives
  // to those who may see it, and downloads it with an XMLHttpRequest. The
  // address is another every few days, but ends in the SHA-1 of the image's bytes.
  // One that's kept is read from the disk by the same request instead
  const IMAGE = /\/img\/([0-9a-f]{4})\/([0-9a-f]{4})\/([0-9a-f]{32})(?:[?#]|$)/;
  const { open, send, abort, setRequestHeader } = XMLHttpRequest.prototype;
  const requests = new WeakMap();
  const follow = (request, one) => {
    const heard = ({ type }) => {
      if (requests.get(request) === one && type === "load" && request.status === 200) {
        if (one.blob) later({ file: one.file, hash: one.hash, size: one.blob.size });
        else keep(one, request.response, request.getResponseHeader("content-type") ?? "");
      }
      for (const type of ["load", "loadend"]) request.removeEventListener(type, heard);
      if (one.address) URL.revokeObjectURL(one.address);
    };
    for (const type of ["load", "loadend"]) request.addEventListener(type, heard);
  };
  const serve = (request, one, blob) => {
    try {
      one.address = URL.createObjectURL(blob);
      open.call(request, "GET", one.address, true);
      one.blob = blob;
    } catch {
      open.call(request, "GET", one.url, true);
    }
    send.call(request);
  };
  // Whether what's kept can still be read, as its file may be gone
  const readable = (one, blob) =>
    blob
      .slice(0, 1)
      .arrayBuffer()
      .then(() => blob, () => ((one.lost = true), null));
  XMLHttpRequest.prototype.open = function (method, url, async = true) {
    if (config.on) {
      const match = arguments.length <= 3 && async && /^get$/i.test(method) && IMAGE.exec(url);
      const file = match && currentFile();
      requests.delete(this);
      if (file) {
        const one = { url: String(url), hash: match[1] + match[2] + match[3], file };
        requests.set(this, one);
        // Ahead of Figma's own, as it may hand on what's come
        follow(this, one);
      }
    }
    return open.apply(this, arguments);
  };
  XMLHttpRequest.prototype.setRequestHeader = function () {
    // More than its address says what it asks for
    if (this.readyState === 1) requests.delete(this);
    return setRequestHeader.apply(this, arguments);
  };
  XMLHttpRequest.prototype.send = function () {
    const one = requests.get(this);
    if (!one || one.looking !== undefined || this.readyState !== 1) return send.apply(this, arguments);
    one.looking = true;
    const found = find(one.hash).then((blob) => blob && readable(one, blob));
    found.then((blob) => {
      if (!one.looking || requests.get(this) !== one) return;
      one.looking = false;
      if (blob) serve(this, one, blob);
      else send.call(this);
    });
  };
  XMLHttpRequest.prototype.abort = function () {
    const one = requests.get(this);
    if (one) one.aborted = true;
    // Told of as one that was on its way
    if (one?.looking) {
      one.looking = false;
      send.call(this);
    }
    return abort.apply(this, arguments);
  };

  if (config.on) {
    if (currentFile()) database().catch(() => {});
    setTimeout(() => config.on && after(trim).catch(() => {}), 10000);
  } else {
    // Turned off with no page of Figma's open
    setTimeout(() => config.on || after(forget).catch(() => {}), 10000);
  }
})();
