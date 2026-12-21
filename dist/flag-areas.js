// Areas of Figma for its feature flags (Settings > Figma Flags). Figma
// sends no descriptions or groups, only names like `ai_assistant_nux`.
// The figma-flags repository gives most flags an area, and the ids here
// are its own; a flag it doesn't have yet is guessed from its name: the
// first area in `MATCH` whose
// prefixes start the name, else the first with one of the name's words.
// Many prefixes are Figma teams' (`ce_`, `fspc_`, `uxp_`), so those go by
// words. What matches neither is Other
(() => {
  const AREAS = [
    { id: "canvas", name: "Canvas & editing",
      prefixes: ["fullscreen", "vec", "vem", "viewer", "render", "webgpu", "image", "shader", "font", "selection", "colorspace", "editor", "scenecursor", "text", "tl", "ce", "canvas", "vector"],
      words: ["canvas", "vector", "vectors", "pen", "text", "font", "fonts", "image", "images", "shader", "shaders", "render", "rendering", "renderer", "webgpu", "webgl", "selection", "layers", "layer", "frame", "frames", "stroke", "fill", "fills", "boolops", "brush", "export", "color", "colors", "zoom", "auto", "layout", "flexbox", "grid", "align", "paste", "copy", "undo", "toolbar", "tool", "tools", "viewport", "effects", "blur", "gradient", "raster"] },
    { id: "ds", name: "Design systems",
      prefixes: ["ds", "dsm", "dse", "dsp", "dsa", "sp", "library", "variable", "variables", "asset"],
      words: ["variable", "variables", "library", "libraries", "component", "components", "instance", "instances", "slot", "slots", "styles", "style", "tokens", "token", "ds", "swap", "props", "prop", "modes", "extract"] },
    { id: "proto", name: "Prototyping & motion",
      prefixes: ["prototype", "proto", "mix", "panama", "transitions"],
      words: ["prototype", "prototyping", "proto", "transition", "transitions", "animation", "animations", "animate", "motion", "interactions", "interaction", "video", "keyframe", "keyframes", "timeline"] },
    { id: "dev", name: "Dev Mode",
      prefixes: ["dt", "dev", "code", "specs", "h2d"],
      words: ["devmode", "dev", "code", "handoff", "inspect", "annotations", "annotation", "codegen", "specs"] },
    { id: "ai", name: "AI",
      prefixes: ["ai", "assistant", "agent", "genie", "mcp", "pixie", "weave", "aip", "expr", "cortex", "oai", "llm", "gen"],
      words: ["ai", "assistant", "agent", "agents", "genie", "mcp", "llm", "gpt", "prompt", "oai", "copilot", "weave", "chat", "model", "models", "generative", "agentic"] },
    { id: "make", name: "Figma Make",
      prefixes: ["make", "bake", "code_app", "code_agent", "code_layer", "code_layers", "fspc_code_layers"],
      words: ["make"] },
    { id: "figjam", name: "FigJam",
      prefixes: ["figjam", "jam"],
      words: ["figjam", "whiteboard", "sticky", "stickies"] },
    { id: "slides", name: "Slides",
      prefixes: ["slides", "deck"],
      words: ["slides", "slide", "deck", "presenter"] },
    { id: "sites", name: "Sites",
      prefixes: ["sites", "sts", "cms", "payload", "payloadcms"],
      words: ["sites", "site", "cms", "webpage"] },
    { id: "buzz", name: "Buzz",
      prefixes: ["buzz"],
      words: ["buzz"] },
    { id: "files", name: "Files & sharing",
      prefixes: ["file", "fb", "folder", "search", "team", "branching", "comment", "comments", "share", "recents"],
      words: ["file", "files", "folder", "folders", "browser", "search", "recents", "drafts", "team", "teams", "project", "projects", "branching", "branch", "comment", "comments", "share", "sharing", "invite", "invites", "notifications", "notification", "email", "version", "versions", "history"] },
    { id: "community", name: "Community & plugins",
      prefixes: ["cmty", "community", "curator", "gallery", "ext", "plugin", "plugins", "widget"],
      words: ["community", "plugin", "plugins", "widget", "widgets", "publish", "publishing", "marketplace", "template", "templates", "extensions", "ext"] },
    { id: "ui", name: "Interface & onboarding",
      prefixes: ["ui3", "ui3p", "i18n", "nux", "onboarding"],
      words: ["ui", "ui3", "panel", "panels", "modal", "modals", "popover", "nux", "onboarding", "tooltip", "tooltips", "help", "i18n", "l10n", "menu", "menus", "banner", "banners", "theme", "loading", "keyboard", "shortcut", "shortcuts", "a11y", "accessibility", "header", "sidebar", "tab", "tabs", "dialog", "toast", "learning", "pseudolocales", "promo", "marketing", "survey", "feedback", "tos"] },
    { id: "billing", name: "Plans & admin",
      prefixes: ["billing", "metronome", "admin", "org", "ff", "seat", "saml", "edu", "antiabuse", "waf", "ip", "scim", "checkout"],
      words: ["billing", "admin", "org", "orgs", "seat", "seats", "plan", "plans", "pricing", "checkout", "payment", "payments", "invoice", "credits", "credit", "saml", "scim", "sso", "enterprise", "trial", "subscription", "upgrade", "paywall", "license", "domain", "guest", "workspace", "stripe", "edu", "k12", "abuse", "antiabuse", "security", "permissions", "compliance"] },
    { id: "apps", name: "Desktop & mobile",
      prefixes: ["desktop", "mobile", "figment"],
      words: ["desktop", "mobile", "ios", "android", "electron", "ipad", "app"] },
    { id: "internal", name: "Performance & internals",
      prefixes: ["livegraph", "datadog", "autoperf", "perf", "tanstack", "statsig", "chunked", "initial", "defer", "loaf", "veru", "test", "qa", "internal", "sentry", "copy_paste_sg", "force", "recover", "skip", "use", "labmate", "sprig"],
      words: ["livegraph", "datadog", "logging", "log", "logs", "perf", "performance", "telemetry", "metrics", "statsig", "sentry", "tanstack", "preload", "prefetch", "cache", "caching", "worker", "wasm", "chunked", "killswitch", "kill", "debug", "migration", "migrator", "backfill", "holdout", "latency", "memory", "tracing", "trace", "telemetry", "validation", "rollout", "shadow", "experiment", "exposure", "throttle", "retry", "websocket", "multiplayer", "sync", "server", "profiling", "instrumentation", "analytics", "crash", "diagnostics", "error", "errors", "report", "flush", "materializer", "dirtying", "memo", "refactor", "logger", "event", "events", "reads", "writes", "auth", "sandbox", "routing", "revision", "oob", "dependency", "bus", "tracker", "heat"] },
  ];
  // Products first, so an agent in FigJam is FigJam's
  const MATCH = ["make", "figjam", "slides", "sites", "buzz", "ai", "dev", "ds", "proto", "billing", "apps", "files", "community", "ui", "internal", "canvas"];
  const byId = Object.fromEntries(AREAS.map((area) => [area.id, area]));
  const matching = MATCH.map((id) => byId[id]);

  window.LIGMA_FLAG_AREAS = [...AREAS.map(({ id, name }) => ({ id, name })), { id: "other", name: "Other" }];

  // The area's id for flag `name`
  window.ligmaFlagArea = (name) => {
    const lower = name.toLowerCase();
    for (const area of matching) {
      if (area.prefixes.some((prefix) => lower === prefix || lower.startsWith(prefix + "_"))) return area.id;
    }
    const words = lower.split(/[_\-.]+/);
    for (const area of matching) {
      if (words.some((word) => area.words.includes(word))) return area.id;
    }
    return "other";
  };
})();
