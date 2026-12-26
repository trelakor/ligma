// Shows what changed in Figma's plugin API since Ligma MCP
// (src-tauri/src/mcp) was last brought up to date with it, which
// scripts/figma-api.json records. Compares Figma's published typings, and
// says which of the changed names Ligma uses. Fails if anything changed, so
// the weekly run in .github/workflows/figma-api.yml tells you
//
//   npm run figma-api               what's new, changed or gone
//   npm run figma-api -- --update   records it, once Ligma handles it

import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const RECORD = join(root, "scripts/figma-api.json");
const MCP = join(root, "src-tauri/src/mcp");
const PACKAGE = "@figma/plugin-typings";

const get = async (url) => {
  const response = await fetch(url);
  if (!response.ok) throw new Error(`${url}: ${response.status}`);
  return response;
};
const { version } = await (await get(`https://registry.npmjs.org/${PACKAGE}/latest`)).json();
const typings = await (await get(`https://unpkg.com/${PACKAGE}@${version}/plugin-api.d.ts`)).text();

const tidy = (text) => text.replace(/\s+/g, " ").trim();

// Each interface's members and each type, with its options, by name, with
// what they take as the typings write it
const read = (source) => {
  const code = source.replace(/\/\*[\s\S]*?\*\//g, "").replace(/\/\/.*$/gm, "");
  const found = {};
  const starts = [...code.matchAll(/^(?:declare )?(interface|type) (\w+)/gm)];
  for (const [i, start] of starts.entries()) {
    // Up to anything else at the start of a line that isn't the end of it
    const body = code.slice(start.index + start[0].length, starts[i + 1]?.index).split(/\n(?=[a-z])/)[0];
    if (start[1] === "type") {
      found[start[2]] = tidy(body);
      for (const [, option] of body.matchAll(/'([^']+)'/g)) found[`${start[2]} '${option}'`] = "";
      continue;
    }
    const extended = /^(?:<[^{]*>)?\s*extends\b([^{]*)\{/.exec(body)?.[1];
    if (extended) found[`${start[2]} extends`] = tidy(extended);
    // Members are indented by two, and what's in them by more. One that takes
    // several lines ends with a bracket indented by two, or has one between
    for (const member of body.split(/\n(?=  [^\s)\]}>|&])/).slice(1)) {
      const name = /^\s*(?:readonly )?(\w+)/.exec(member)?.[1];
      if (!name) continue;
      const text = tidy(member.replace(/\n}[\s\S]*$/, ""));
      const key = `${start[2]}.${name}`;
      found[key] = found[key] ? `${found[key]} | ${text}` : text;
    }
  }
  return found;
};

const now = read(typings);
if (Object.keys(now).length < 1000) throw new Error(`Only ${Object.keys(now).length} names were read from the typings, so their format changed`);

if (process.argv.includes("--update")) {
  writeFileSync(RECORD, `${JSON.stringify({ version, names: now }, null, 1)}\n`);
  console.log(`Recorded ${PACKAGE} ${version}`);
  process.exit();
}

const { version: then, names: before } = JSON.parse(readFileSync(RECORD, "utf8"));
const code = readdirSync(MCP).filter((file) => file.endsWith(".js")).map((file) => readFileSync(join(MCP, file), "utf8")).join("\n");
const uses = (key) => {
  const [name, member = name] = key.replaceAll("'", "").split(/[. ]/);
  return new RegExp(`\\b${member === "extends" ? name : member}\\b`).test(code);
};
const list = (title, keys, about = () => "") => {
  if (!keys.length) return;
  console.log(`\n${title}`);
  for (const key of keys) console.log(`  ${uses(key) ? "[used] " : ""}${key}${about(key)}`);
};

const gone = Object.keys(before).filter((key) => !(key in now));
const changed = Object.keys(now).filter((key) => key in before && before[key] !== now[key]);
const added = Object.keys(now).filter((key) => !(key in before));
if (!gone.length && !changed.length && !added.length) {
  console.log(`Ligma MCP is up to date with ${PACKAGE} ${version}`);
  process.exit();
}
console.log(`${PACKAGE} went from ${then} to ${version}. [used] marks names in src-tauri/src/mcp`);
list("Gone", gone);
list("Changed", changed, (key) => `\n    was ${before[key]}\n    now ${now[key]}`);
list("New", added, (key) => (now[key] ? `\n    ${now[key]}` : ""));
console.log("\nOnce Ligma handles these, run npm run figma-api -- --update");
process.exitCode = 1;
