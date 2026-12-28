// Figma's canvas worker, not set up till it has something to draw. Only runs
// with `LIGMA_IDLE_WORKER` set
//
// Told to set up, the worker loads an engine of its own and a GPU device with
// buffers the size of the screen, some 30 MB in the page's process and more
// on the GPU, and draws nothing while Ligma does. So being told to is kept
// from it, and answered as the worker would. What only tells it how things
// are is kept too, the last of each, and answered. Whatever else is sent, as
// the first frame once Ligma hands drawing back or an export, has the worker
// set up first and gets all that was kept, then what was sent, in order. It
// takes 0.1 to 0.2 s, as long as it does as Figma starts
//
// Goes before page_hook.js, whose own `postMessage` is over this, so all that
// comes by here is on its way to the worker
(() => {
  if (location.hostname !== "www.figma.com" || window.top !== window) return;
  // Each `answer` is the worker's own before it's set up, when it does nothing
  // about these, and `keep` the name to keep it by, if it matters later
  const byName = (message) => message.method;
  const TELLS = {
    setPageBackgrounded: byName,
    setColorProfiles: byName,
    canvasResize: byName,
    setRenderWorkerHudMetricsEnabled: byName,
    // Effects it has none of, but for where their animations are
    forwardCustomEffectRuntimeRPC: ({ params }, last) => {
      if (params?.method === "resetCachesAfterFileDidClose") last.delete("updateFrameState");
      return params?.method === "updateFrameState" ? params.method : null;
    },
    // Of frames it's timing, none
    sendFrameActionsToRenderWorker: () => null,
    forceLogFrame: () => null,
    flushRenderWorkerHudSamples: () => null,
  };
  const idle = { held: 0, woken: 0, by: null, ms: 0, failed: null };
  // By the port to each worker: which GPU API it said it has, and once it's
  // told to set up, what's kept from it
  const backends = new WeakMap();
  const workers = new WeakMap();
  const ours = new WeakSet();

  const post = MessagePort.prototype.postMessage;
  const answer = (port, message, result) => {
    if (message.id == null) return;
    const data = { jsonrpc: "2.0", id: message.id, ...result };
    ours.add(data);
    queueMicrotask(() => port.dispatchEvent(new MessageEvent("message", { data })));
  };
  // Runs `then` with the worker's own answer. Figma's done with the id by
  // then, or gets it as well, and takes no notice of one it's done with
  const answered = (port, id, then) => {
    const listen = ({ data }) => {
      if (data?.id !== id || data.method || ours.has(data)) return;
      port.removeEventListener("message", listen);
      then(data);
    };
    port.addEventListener("message", listen);
  };

  const wake = (port, worker, by) => {
    worker.waking = [];
    idle.woken++;
    idle.by = by;
    const from = performance.now();
    const failed = (error) => {
      idle.failed = String(error?.message ?? "no reason").slice(0, 200);
      console.warn(`Ligma: Figma's canvas worker couldn't be set up: ${idle.failed}`);
      workers.delete(port);
      // As Figma does with one that fails later on
      window.__ligmaHook.canvasWorker.recoverFromCanvasFrameError();
    };
    answered(port, worker.init[0].id, (reply) => {
      if (reply.error || reply.result?.id !== "initialized") return failed(reply.error);
      const { start, last, waking } = worker;
      workers.delete(port);
      if (start) {
        answered(port, start[0].id, ({ error }) => error && failed(error));
        post.apply(port, start);
      }
      for (const args of [...last.values(), ...waking]) post.apply(port, args);
      idle.ms = Math.round(performance.now() - from);
    });
    post.apply(port, worker.init);
  };

  MessagePort.prototype.postMessage = function (message) {
    const method = message?.method;
    const worker = workers.get(this);
    if (worker) {
      if (worker.waking) return void worker.waking.push(arguments);
      if (method === "start") {
        worker.start = arguments;
        return answer(this, message, { result: { id: "started" } });
      }
      // Reported each few minutes, and only where there's something to
      if (method === "getMemoryMetrics") return answer(this, message, { error: { code: 0, message: "not set up" } });
      if (Object.hasOwn(TELLS, method)) {
        const name = TELLS[method](message, worker.last);
        if (name) {
          worker.last.delete(name);
          worker.last.set(name, arguments);
        }
        return answer(this, message, { result: {} });
      }
      wake(this, worker, method);
      return void worker.waking.push(arguments);
    }
    if (method === "probeCapabilities" && message.params?.role === "canvas") {
      answered(this, message.id, ({ result }) => result?.supported && backends.set(this, result.backend));
    } else if (method === "init" && message.params?.workerRole === "canvas" && backends.has(this)) {
      const hook = window.__ligmaHook;
      if (hook && !hook.error && !hook.toWorker && typeof hook.canvasWorker?.recoverFromCanvasFrameError === "function") {
        hook.idleWorker = idle;
        idle.held++;
        workers.set(this, { init: arguments, start: null, last: new Map(), waking: null });
        return answer(this, message, { result: { id: "initialized", usingWebGPU: backends.get(this) === "webgpu" } });
      }
    }
    return post.apply(this, arguments);
  };
})();
