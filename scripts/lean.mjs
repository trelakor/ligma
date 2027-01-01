// What `lean` in src-tauri/src/tabs.rs makes of the scripts Ligma adds to
// Figma's page, and whether each still means the same: the test of it, run by
// test-scripts.mjs
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

export const lean = (script) => script.replace(/^[^\S\n]*\/\/(?!#).*$/gm, "").replace(/[^\0-\x7f]/g, (c) => `\\u${c.charCodeAt().toString(16).padStart(4, "0")}`);

const SOURCES = "src-tauri/src";
// The code of a shader has comments of its own, as JavaScript's are
const SHADER = /\bvoid main\s*\(|\bfn \w+\s*\(|@(?:compute|vertex|fragment)\b|\b(?:uniform|vec[234]|float)\b/;

// Each script that's `lean` in the page by the name it has in the Rust code,
// found there, so one added later is as well
const scripts = (root, read) => {
  const files = fs.readdirSync(path.join(root, SOURCES), { recursive: true }).map((file) => file.replaceAll("\\", "/")).filter((file) => file.endsWith(".rs"));
  const fileOf = (parts) => {
    const file = `${parts.join("/")}.rs`;
    if (!files.includes(file)) throw new Error(`there's no ${file}`);
    return file;
  };
  // The text of a constant, or of what's in a `concat!`
  const textOf = (file, name) => {
    const source = read(`${SOURCES}/${file}`);
    const from = new RegExp(`const ${name}: &str =\\s*`).exec(source);
    if (!from) throw new Error(`there's no ${name} in ${file}`);
    let at = from.index + from[0].length;
    const part = () => {
      const rest = source.slice(at);
      const [, hashes] = /^r(#*)"/.exec(rest) ?? [];
      if (hashes != null) {
        const end = rest.indexOf(`"${hashes}`, hashes.length + 2);
        at += end + 1 + hashes.length;
        return rest.slice(hashes.length + 2, end);
      }
      const [all, included, plain] = /^include_str!\("([^"]+)"\)|^("(?:[^"\\]|\\[^\n])*")/.exec(rest) ?? [];
      if (!all) throw new Error(`${name} in ${file} isn't text`);
      at += all.length;
      return plain ? JSON.parse(plain) : read(path.posix.join(SOURCES, path.posix.dirname(file), included));
    };
    if (!source.startsWith("concat!(", at)) return part();
    at += "concat!(".length;
    let text = "";
    for (;;) {
      at += /^[\s,]*/.exec(source.slice(at))[0].length;
      if (source[at] === ")") return text;
      text += part();
    }
  };
  const found = new Map();
  for (const file of files) {
    for (const [, given] of read(`${SOURCES}/${file}`).matchAll(/(?:\.page_script|\btabs::lean)\(((?:[^()]|\([^()]*\))*)\)/g)) {
      const names = given.replace(/^&/, "").replace(/\(.*/s, "").split("::");
      const own = file.slice(0, -3).split("/");
      const name = names.pop();
      if (names[0] === "crate") names.shift();
      else if (names[0] === "super") names.splice(0, 1, ...own.slice(0, -1));
      else names.unshift(...own);
      const home = fileOf(names);
      let text = textOf(home, /^page_js/.test(name) ? "PAGE_JS" : name);
      const themes = () => read("dist/themes.js");
      text = text
        .replace("__LIGMA_THEMES__", themes)
        .replace("__LIGMA_HOME_HTML__", () => JSON.stringify(read("dist/home.html").replace('<script src="themes.js"></script>', () => `<script>${themes()}</script>`)))
        .replace(/__LIGMA_[A-Z0-9_]+__/g, "null");
      found.set(`${home} ${name}`, text);
    }
  }
  return found;
};

// Run in a node of its own, for its parser
const compare = (pairs) => {
  const { parse } = require("internal/deps/acorn/acorn/dist/acorn");
  // As characters, but for an escaped backslash with "u2026" after it
  const unescaped = (text) => text.replace(/\\(?:u([\da-fA-F]{4})|[^])/g, (all, code) => (code ? String.fromCharCode(parseInt(code, 16)) : all));
  const scriptOf = (text) => parse(text, { ecmaVersion: "latest", locations: true }).body;
  const comparing = (shader) => {
    const wrong = [];
    const at = (node) => `line ${node.loc.start.line}`;
    const same = (a, b, tagged) => {
      if (Array.isArray(a)) return a.length === b?.length ? a.forEach((each, i) => same(each, b[i])) : wrong.push(`${a.length} parts where there are ${b?.length}`);
      if (!a || a.type !== b?.type) return a !== b && wrong.push(`${at(a ?? b)}: ${b?.type} where there was ${a?.type}`);
      if (a.type === "TemplateLiteral") {
        const [was, now] = [a, b].map(({ quasis }) => quasis.map(({ value }) => (tagged ? value.raw : value.cooked)).join("(0)"));
        // A worker's code is compared as a script of its own
        if (was !== now && !tagged && /\bonmessage = /.test(was)) same(scriptOf(was), scriptOf(now));
        else if (was !== now && (tagged || !shader.test(was))) wrong.push(`${at(a)}: a template's text isn't what it was`);
        return same(a.expressions, b.expressions);
      }
      if (a.regex) {
        if (unescaped(a.regex.pattern) !== unescaped(b.regex?.pattern ?? "") || a.regex.flags !== b.regex.flags) wrong.push(`${at(a)}: a regex isn't what it was`);
        return;
      }
      for (const key in a) {
        if (["type", "start", "end", "loc", "raw"].includes(key)) continue;
        if (a[key] && typeof a[key] === "object") same(a[key], b[key], a.type === "TaggedTemplateExpression" && key === "quasi");
        else if (a[key] !== b[key]) wrong.push(`${at(a)}: ${a.type}'s ${key} isn't what it was`);
      }
    };
    return { wrong, same };
  };
  return ({ shader }) =>
    pairs.map(([name, was, now]) => {
      const { wrong, same } = comparing(new RegExp(shader));
      try {
        same(scriptOf(was), scriptOf(now));
      } catch (error) {
        wrong.push(String(error.message));
      }
      return wrong.map((what) => `${name}, ${what}`);
    });
};
const compared = (pairs) => {
  const { stdout, stderr } = spawnSync(
    process.execPath,
    ["--expose-internals", "-e", `const pairs = JSON.parse(require("fs").readFileSync(0, "utf8")); process.stdout.write(JSON.stringify((${compare})(pairs)(${JSON.stringify({ shader: SHADER.source })})))`],
    { input: JSON.stringify(pairs), encoding: "utf8", maxBuffer: 1 << 26 },
  );
  if (!stdout) throw new Error(`node's parser didn't run: ${stderr.slice(0, 300)}`);
  return JSON.parse(stdout);
};

// What's wrong with each script once it's `lean`, if anything, and how many
// there are
export const changed = (root, read) => {
  // The Rust test's own, so this `lean` is that one
  const [, script, expected] = /let script = (".*");\s*let expected = (".*");/.exec(read(`${SOURCES}/tabs.rs`)) ?? [];
  if (!script || lean(JSON.parse(script)) !== JSON.parse(expected)) return { wrong: ["`lean` isn't as tabs.rs has it"], count: 0 };
  // Ones whose meaning it does change, which have to be found out
  const broken = ["a = `one\n  // two\n`;", "a = String.raw`…`;", "a = /\\…/;", 'a = "\\…";', "a = `${b}\n// ${c}`;", "a = `onmessage = () => \"…\\\n// \";`;"];
  const found = [...scripts(root, read)];
  const all = compared([...broken.map((text) => ["", text]), ...found].map(([name, text]) => [name, text, lean(text)]));
  const missed = broken.filter((_, i) => !all[i].length).map((text) => `not found out: ${JSON.stringify(text)}`);
  return { wrong: [...missed, ...all.slice(broken.length).flat()], count: found.length };
};
