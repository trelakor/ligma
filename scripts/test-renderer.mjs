// Checks what Ligma's renderer draws for regressions (Windows): builds its
// visual tests, runs them a few at a time out of the way of what else the
// computer's doing, holds what's drawn to Figma's pictures against fixed
// limits too (scripts/visual/audit.py), and leaves a page of what's off with
// the pictures side by side. See docs/DEVELOPMENT.md
//
//   npm run test:renderer                     all of them
//   npm run test:renderer -- blurs edits      those with either in their name
//   npm run test:renderer -- --accept         what's drawn now is right
//   npm run test:renderer -- --software       drawn by the processor, as where
//                                             there's no GPU
//   npm run test:renderer -- --checks         with D3D12 checking all that's
//                                             asked of it, slower. A test fails
//                                             on what it finds, as something let go
//                                             of before the GPU's done with it. A
//                                             picture may be a hair off with it on.
//                                             With LIGMA_NATIVE_D3D_DEBUG=2 it
//                                             checks what the GPU does too, far
//                                             slower still
//   npm run test:renderer -- --waits dense    how long a frame to show waits for
//                                             the GPU while busy scenes are drawn
//   npm run test:renderer -- --steady photos  how even frames are as the view
//                                             moves, as a file opens and after
//   npm run test:renderer -- --crowd          how long thousands of small photos
//                                             take to draw, and what memory
//   npm run test:renderer -- --speed          how long the GPU takes over
//                                             some, against the last time
//   npm run test:renderer -- --jobs 5         at once, 3 to 6 by the processor
//                                             unless it's said
//   npm run test:renderer -- --part 1/4       a quarter of them, for four computers
//                                             to do all between them
//   npm run test:renderer -- --no-build       with the last build
//   npm run test:renderer -- --no-run         only builds them
//   npm run programs                          compiles the programs the app has
//                                             ready anew
//   npm run programs -- --add                 adds only those --software tests
//                                             met that weren't there
import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { inflateRawSync } from "node:zlib";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const out = path.join(root, "src-tauri/target/visual");
const PREFIX = "native_renderer::render::visual::";

const args = process.argv.slice(2);
const flag = (name) => args.includes(name) && !!args.splice(args.indexOf(name), 1);
const accept = flag("--accept");
const software = flag("--software");
const checks = flag("--checks");
const speed = flag("--speed");
const waits = flag("--waits");
const steady = flag("--steady");
const crowd = flag("--crowd");
const programs = flag("--programs");
const add = flag("--add");
const build = !flag("--no-build");
const onlyBuild = flag("--no-run");
let jobs = Math.min(6, Math.max(3, Math.floor(os.cpus().length / 4)));
if (args.includes("--jobs")) jobs = Math.max(1, Number(args.splice(args.indexOf("--jobs"), 2)[1]) || jobs);
let [part, parts] = [1, 1];
if (args.includes("--part")) [part, parts] = (args.splice(args.indexOf("--part"), 2)[1] ?? "").split("/").map(Number);
if (!(part >= 1 && part <= parts)) fail("--part takes which part and how many there are, as 1/4");
const wrong = args.find((arg) => arg.startsWith("-"));
if (wrong) fail(`${wrong} isn't one of the options, see scripts/test-renderer.mjs`);
if (process.platform !== "win32") fail("Ligma's renderer is only on Windows");

function fail(message) {
  console.error(message);
  process.exit(1);
}

// What's started from here is as low
os.setPriority(os.constants.priority.PRIORITY_LOW);

// One that doesn't parse leaves Figma's renderer drawing without a word
for (const script of fs.readdirSync(path.join(root, "src-tauri/src/native_renderer")).filter((name) => name.endsWith(".js"))) {
  const { status, stderr } = spawnSync(process.execPath, ["--check", path.join(root, "src-tauri/src/native_renderer", script)]);
  if (status !== 0) fail(`${script} doesn't parse\n${stderr}`);
}

let exe = path.join(out, "bin/renderer-tests.exe");
if (build) {
  const cargo = spawnSync("cargo", ["test", "--manifest-path", path.join(root, "src-tauri/Cargo.toml"), "--bin", "ligma", "--no-run", "--message-format", "json-render-diagnostics"], {
    stdio: ["ignore", "pipe", "inherit"],
    env: { CARGO_BUILD_JOBS: String(Math.max(2, Math.ceil(os.cpus().length / 4))), ...process.env },
    maxBuffer: 1 << 30,
  });
  if (cargo.error) fail(`cargo: ${cargo.error.message}`);
  if (cargo.status !== 0) process.exit(cargo.status ?? 1);
  const built = cargo.stdout.toString().split("\n").filter(Boolean).map((line) => JSON.parse(line)).findLast((message) => message.executable);
  fs.mkdirSync(path.dirname(exe), { recursive: true });
  // A copy, so it can be built again while they run
  try {
    fs.copyFileSync(built.executable, exe);
  } catch {
    // Others still run with it
    exe = path.join(out, `bin/renderer-tests-${process.pid}.exe`);
    fs.copyFileSync(built.executable, exe);
    process.on("exit", () => fs.rmSync(exe, { force: true }));
  }
}
if (!fs.existsSync(exe)) fail("there's no build yet, run it without --no-build");
// One from before the last change would pass or fail for what's no longer so
if (!build) {
  const { mtimeMs } = fs.statSync(exe);
  const newer = ["src-tauri/src", "src-tauri/vendor", "src-tauri/Cargo.lock"].flatMap((from) => {
    const at = path.join(root, from);
    const files = fs.statSync(at).isDirectory() ? fs.readdirSync(at, { recursive: true, withFileTypes: true }).filter((file) => file.isFile()).map((file) => path.join(file.parentPath, file.name)) : [at];
    return files.filter((file) => fs.statSync(file).mtimeMs > mtimeMs);
  });
  if (newer.length) fail(`the last build is from before ${path.relative(root, newer[0])} changed${newer.length > 1 ? `, and ${newer.length - 1} more` : ""}, run it without --no-build`);
}

// Windows' own software renderer crashes on Vello's shaders as of Windows 11
// 26200, where the one Microsoft gives out for testing doesn't
const warp = path.join(path.dirname(exe), "d3d10warp.dll");
const WARP = { version: "1.0.23", sha256: "700769c2beeea43561f0a0e4337532fbd712be37db8a005ab72f17823f34f3f5" };
if ((software || programs) && !fs.existsSync(warp)) {
  const response = await fetch(`https://api.nuget.org/v3-flatcontainer/microsoft.direct3d.warp/${WARP.version}/microsoft.direct3d.warp.${WARP.version}.nupkg`);
  if (!response.ok) fail(`Microsoft's software renderer couldn't be downloaded: ${response.status}`);
  const bytes = Buffer.from(await response.arrayBuffer());
  if (createHash("sha256").update(bytes).digest("hex") !== WARP.sha256) fail("Microsoft's software renderer isn't the one expected");
  fs.writeFileSync(warp, unzip(bytes, "build/native/bin/x64/d3d10warp.dll"));
}

if (onlyBuild) process.exit();

function unzip(zip, name) {
  let at = zip.readUInt32LE(zip.lastIndexOf(Buffer.from("PK\x05\x06")) + 16);
  while (zip.readUInt32LE(at) === 0x02014b50) {
    const [packed, length, extra, comment, start] = [zip.readUInt32LE(at + 20), zip.readUInt16LE(at + 28), zip.readUInt16LE(at + 30), zip.readUInt16LE(at + 32), zip.readUInt32LE(at + 42)];
    if (zip.toString("utf8", at + 46, at + 46 + length) === name) {
      const data = start + 30 + zip.readUInt16LE(start + 26) + zip.readUInt16LE(start + 28);
      const bytes = zip.subarray(data, data + packed);
      return zip.readUInt16LE(at + 10) === 0 ? bytes : inflateRawSync(bytes);
    }
    at += 46 + length + extra + comment;
  }
  throw new Error(`no ${name}`);
}

const env = { ...process.env };
delete env.LIGMA_VISUAL_ACCEPT;
delete env.LIGMA_VISUAL_SOFTWARE;
if (accept) env.LIGMA_VISUAL_ACCEPT = "1";
const missing = path.join(out, "missing-programs");
if (software) Object.assign(env, { LIGMA_VISUAL_SOFTWARE: "1", LIGMA_PROGRAMS_MISSING: missing });
if (checks) Object.assign(env, { LIGMA_NATIVE_DEV: "1", LIGMA_NATIVE_D3D_DEBUG: process.env.LIGMA_NATIVE_D3D_DEBUG || "1" });

// What's compiled can be another where there's no GPU, so it's both. Of the
// scenes each process draws a share
if (programs) {
  if (add) {
    if (!fs.existsSync(missing)) fail("no test met any that weren't there");
    const { status } = spawnSync(exe, [`${PREFIX}programs::adds`, "--exact", "--ignored", "--nocapture"], { env: { ...env, LIGMA_PROGRAMS_MISSING: missing }, stdio: "inherit" });
    if (status === 0) fs.rmSync(missing, { recursive: true });
    process.exit(status ?? 1);
  }
  const left = path.join(out, "programs");
  fs.rmSync(left, { recursive: true, force: true });
  fs.mkdirSync(left, { recursive: true });
  const run = (test, more) =>
    new Promise((resolve) => {
      const child = spawn(exe, [`${PREFIX}programs::${test}`, "--exact", "--ignored", "--nocapture"], { env: { ...env, ...more, LIGMA_PROGRAMS: left }, stdio: "inherit" });
      child.on("close", (code) => resolve(code === 0));
    });
  for (const more of [{}, { LIGMA_VISUAL_SOFTWARE: "1" }]) {
    const parts = await Promise.all(Array.from({ length: jobs }, (_, at) => run("left_to_pack", { ...more, LIGMA_PROGRAMS_PART: `${at + 1}` })));
    if (parts.includes(false)) process.exit(1);
  }
  process.exit((await run("packs", {})) ? 0 : 1);
}

if (waits || steady || crowd) {
  const { status } = spawnSync(exe, [`${PREFIX}${waits ? "speed::waits" : steady ? "steady::steady" : "crowd::crowd"}`, "--exact", "--ignored", "--nocapture", "--test-threads=1"], { env: { ...env, LIGMA_VISUAL_SPEED: args.join(" ") }, stdio: "inherit" });
  process.exit(status ?? 1);
}

if (speed) {
  await times();
  process.exit();
}

// Each scene's time, in ms, next to what it took when this last ran
async function times() {
  const before = path.join(out, "speed.json");
  const was = fs.existsSync(before) ? JSON.parse(fs.readFileSync(before, "utf8")) : {};
  const now = {};
  const child = spawn(exe, [`${PREFIX}speed::speed`, "--exact", "--ignored", "--nocapture", "--test-threads=1"], { env: { ...env, LIGMA_VISUAL_SPEED: args.join(" ") }, stdio: ["ignore", "pipe", "pipe"] });
  let said = "";
  child.stderr.on("data", (data) => (said += data));
  let line = "";
  child.stdout.on("data", (data) => {
    const lines = (line += data).split(/\r?\n/);
    line = lines.pop();
    for (const text of lines) {
      const [, json] = text.match(/speed (\{.*\})$/) ?? [];
      if (!json) continue;
      const { scene, ms } = JSON.parse(json);
      now[scene] = ms;
      const compared = (stage) => `${ms[stage].toFixed(2)}${was[scene]?.[stage] ? ` (${ms[stage] >= was[scene][stage] ? "+" : ""}${Math.round((ms[stage] / was[scene][stage] - 1) * 100)}%)` : ""}`;
      const { all, ...stages } = ms;
      console.log(`${scene.padEnd(16)} ${`${compared("all")} ms`.padEnd(20)} ${Object.entries(stages).filter(([, took]) => took >= 0.01).sort((a, b) => b[1] - a[1]).map(([stage]) => `${stage} ${compared(stage)}`).join(", ")}`);
    }
  });
  const code = await new Promise((resolve) => child.on("close", resolve));
  if (code) fail(said);
  fs.writeFileSync(before, JSON.stringify({ ...was, ...now }));
}

const listed = (...more) =>
  spawnSync(exe, ["--list", ...more, PREFIX], { env, maxBuffer: 1 << 26 })
    .stdout.toString()
    .split(/\r?\n/)
    .filter((line) => line.endsWith(": test"))
    .map((line) => line.slice(0, -6));
// Not those that only run when asked, as the speed and compare.py's
const ignored = new Set(listed("--ignored"));
const known = listed().filter((name) => !ignored.has(name));
let names = known.filter((name) => !args.length || args.some((what) => name.slice(PREFIX.length).includes(what)));
if (!names.length) fail(`no test has ${args.join(" or ")} in its name`);

// Those of a recording together, in a process of their own, as they share
// what's drawn of it. The longest first, so the last to finish is short
const groups = new Map();
// Those that draw their own, some for a minute and more, a few to a process,
// and fewer where the processor draws, as one part would wait for them
const FEW = software ? { bursts: 1, editing: 1, lost: 1, memory: 3, others: 1, rounds: 3, settings: 4, soak: 1, "moving::resized": 4, "figma::in_patterns": 4 } : { editing: 2, lost: 3, memory: 6, others: 3, rounds: 3, settings: 7 };
const nth = {};
for (const name of names) {
  const [kind, recording] = name.slice(PREFIX.length).split("::");
  const few = (of) => FEW[of] && `${of} ${Math.floor((nth[of] = (nth[of] ?? -1) + 1) / FEW[of])}`;
  const key = few(`${kind}::${recording}`) ?? { scenes: recording, figma: recording, seams: recording, moving: recording, edits: `edits ${recording}`, skia: `skia ${recording}`, close: name, pieces: name, shuffled: name }[kind] ?? few(kind) ?? kind;
  groups.set(key, [...(groups.get(key) ?? []), name]);
}
const shares = Array.from({ length: parts }, () => []);
// How long each takes next to one of Figma's pictures, 1.5 s with a GPU and 4 s
// without, from what "Took" said
const WEIGHTS = software
  ? [[/^close::seen.*(layers|groups)/, 65], [/^close::seen/, 40], [/^close::/, 25], [/^shuffled::images/, 10], [/^shuffled::looks/, 65], [/^shuffled::/, 130], [/^editing::/, 45], [/^bursts::/, 55], [/^lost::/, 30], [/^soak::/, 24], [/^others::/, 18], [/^moving::resized/, 12], [/^memory::/, 8], [/^rounds::/, 8], [/^settings::/, 5], [/^pieces::.*glass/, 5], [/^figma::in_patterns/, 14], [/^figma::(glass_(groups|layers|settings)|glass|fading|blurs)::/, 4], [/^figma::(turned_things|panes)::/, 3], [/^figma::(glass|dense|faraway|blends|interface|photos)/, 2]]
  : [[/^close::deep/, 45], [/^close::seen/, 7], [/^close::/, 25], [/^shuffled::images/, 4], [/^shuffled::/, 20], [/^editing::/, 6], [/^rounds::/, 5], [/^memory::/, 5]];
const weight = (group) => group.length * (WEIGHTS.find(([which]) => which.test(group[0].slice(PREFIX.length)))?.[1] ?? 1);
const size = (share) => share.reduce((sum, group) => sum + weight(group), 0);
// While accepting, Skia's in the part that accepts what they're compared with
const packs = Object.values(Object.groupBy(groups, ([key]) => (accept ? key.replace(/^skia /, "") : key))).map((pack) => pack.map(([, group]) => group));
for (const pack of packs.sort((a, b) => size(b) - size(a))) shares.reduce((least, share) => (size(share) < size(least) ? share : least)).push(...pack);
const all = shares[part - 1].sort((a, b) => weight(b) - weight(a));
names = all.flat();
if (!names.length) fail(`they don't make ${parts} parts`);
// Skia's are compared with what's approved, so while accepting that's first,
// or where it isn't accepted along with them, checked to be what's drawn now
const bySkia = (group) => group[0].startsWith(`${PREFIX}skia::`);
const approvedOf = (group) => known.filter((name) => name.startsWith(`${PREFIX}scenes::${folder(group[0])[1]}::`) && name.endsWith("::looks_right"));
const checked = accept ? all.filter(bySkia).map((group) => approvedOf(group).filter((name) => !names.includes(name))).filter((group) => group.length) : [];
names.push(...checked.flat());
// How long the GPU takes is only right with nothing else on it, so those are last
const timed = (group) => group[0].startsWith(`${PREFIX}gpu_times::`);
const rounds = accept ? [all.filter((group) => !bySkia(group)), [...checked], all.filter(bySkia)] : [all.filter((group) => !timed(group)), all.filter(timed)];

// What was left of them before
for (const name of names) fs.rmSync(path.join(out, ...folder(name)), { recursive: true, force: true });
function folder(name) {
  return name.slice(PREFIX.length).split("::");
}

const started = Date.now();
const passed = new Set();
const failed = [];
// What D3D12 found wrong, of those with no pictures to show it with
const wrongs = [];
let done = 0;
const tty = process.stdout.isTTY;
// With the renderer stuck in so many, it'd be in the rest too
const STUCK = 25;
let stuck = 0;
const progress = () => tty && process.stdout.write(`\r\x1b[K${done} of ${names.length}${failed.length ? `, ${failed.length} failed` : ""}`);
function report(test, why) {
  const name = test.replace(PREFIX, "");
  failed.push({ name, why });
  if (why.includes("still drawing after")) stuck++;
  if (tty) process.stdout.write("\r\x1b[K");
  console.log(`FAILED ${name}\n  ${why.trim().split("\n").join("\n  ")}`);
}

// The same said of one resource after another once, with how often
function listing(messages) {
  const kinds = new Map();
  for (const { severity, id, text, thread, from } of messages) {
    const key = `${id} ${thread}`;
    const kind = kinds.get(key) ?? { why: id ? `D3D12 ${severity} #${id} on ${thread}: ${text}${from}` : text, times: 0 };
    kind.times++;
    kinds.set(key, kind);
  }
  return [...kinds.values()].map(({ why, times }) => `${why}${times > 1 ? `\n  and ${times - 1} more of it` : ""}`).join("\n");
}

function reason(said, name) {
  const [, why = "for a reason it didn't give"] = said.match(new RegExp(`thread '${name}'[^\\n]*panicked at [^\\n]*\\n([\\s\\S]*?)\\n(?:note: |stack backtrace|\\r?\\n)`)) ?? [];
  return why;
}

// Everything else there's a test for, which draws no pictures. Those that
// start WebView2 have a process each, as they need its main thread
const ALONE = ["memory_shared_with_a_tab_made_again", "pictures_whats_under_a_page"].map((name) => `webview2::tests::${name}`);
let others = 0;
function rest(...which) {
  return new Promise((resolve) => {
    const child = spawn(exe, which, { env, stdio: ["ignore", "pipe", "pipe"] });
    let said = "";
    for (const from of [child.stdout, child.stderr]) from.on("data", (data) => (said += data));
    child.on("close", (code) => {
      const broken = [...said.matchAll(/^test (\S+) \.\.\. FAILED/gm)].map(([, name]) => name);
      for (const name of broken) report(name, reason(said, name));
      const [, passed] = said.match(/^test result: .*?(\d+) passed/m) ?? [];
      if (!Number(passed) || (code && !broken.length)) report("the rest of Ligma", `stopped with exit code ${code >>> 0}\n${said.trim().split("\n").slice(-6).join("\n")}`);
      others += Number(passed ?? 0);
      resolve();
    });
  });
}

// One that never ends would hold up the rest for good. The longest takes a
// minute or two with a GPU, and ten without
const ENDS_IN = (software ? 25 : 10) * 60_000;
const CDB = "C:\\Program Files (x86)\\Windows Kits\\10\\Debuggers\\x64\\cdb.exe";

// Where each thread of `pid` that's in Ligma's code is, told without stopping it
function whereabouts(pid) {
  if (!fs.existsSync(CDB)) return "";
  const symbols = path.join(root, "src-tauri/target/debug/deps");
  const { stdout } = spawnSync(CDB, ["-pv", "-p", String(pid), "-y", symbols, "-c", `.reload /f ${path.basename(exe)}; ~*kc 60; q`], { encoding: "utf8", timeout: 120_000, maxBuffer: 1 << 26 });
  const kept = /!(ligma|vello|wgpu|skia)|^(nv|d3d|dxgi)/;
  const threads = (stdout ?? "").split(/\r?\n(?=[ .#]+\d+ +Id: )/).slice(1).map((stack) => stack.trim().split(/\r?\n/));
  const told = threads.map(([thread, ...calls]) => [thread.replace(/^.*Unfrozen/, "thread"), ...calls.filter((call) => kept.test(call)).slice(0, 12)]);
  return `${threads.length} threads\n` + told.filter((stack) => stack.length > 1).map((stack) => stack.map((line) => line.replace(/^.*?!/, "    ").slice(0, 160)).join("\n")).join("\n");
}

function run(group) {
  const off = accept && bySkia(group) ? approvedOf(group).filter((name) => !passed.has(name)) : [];
  if (off.length) {
    report(group[0], `not accepted, as it's compared with pictures that aren't what's drawn now: ${off.map((name) => name.slice(PREFIX.length)).join(", ")}. Look at them and accept them first`);
    done += group.length;
    return;
  }
  return new Promise((resolve) => {
    const child = spawn(exe, [...group, "--exact", "--test-threads=1"], { env: checked.includes(group) ? { ...env, LIGMA_VISUAL_ACCEPT: undefined } : env, stdio: ["ignore", "pipe", "pipe"] });
    const left = new Set(group);
    const broken = new Set();
    // What D3D12 found wrong in each, or after it, before the next
    const found = new Map();
    let current = group[0];
    let said = "";
    let line = "";
    let endless;
    const still = () => {
      endless = `still going after ${ENDS_IN / 60_000} minutes. ${left.size - 1} more didn't run\n${whereabouts(child.pid)}`;
      child.kill();
    };
    let watch = setTimeout(still, ENDS_IN);
    child.stderr.on("data", (data) => (said += data));
    child.stdout.on("data", (data) => {
      said += data;
      line += data;
      const lines = line.split(/\r?\n/);
      line = lines.pop();
      for (const text of lines) {
        if (text.startsWith("D3D12 {")) {
          found.set(current, [...(found.get(current) ?? []), JSON.parse(text.slice(6))]);
          continue;
        }
        // On a line apart from its name after what's found in it
        const [, name, how] = text.match(/^(?:test (\S+))?(?: \.\.\. )?(ok|FAILED|ignored)?$/) ?? [];
        if (name) current = name;
        if (!how || !left.delete(current)) continue;
        done++;
        clearTimeout(watch);
        watch = setTimeout(still, ENDS_IN);
        if (how === "FAILED") broken.add(current);
        if (how === "ok") passed.add(current);
        progress();
      }
    });
    child.on("close", (code) => {
      clearTimeout(watch);
      for (const name of broken) report(name, reason(said, name));
      for (const [name, messages] of found) {
        const why = listing(messages);
        report(name, why);
        wrongs.push({ name: name.slice(PREFIX.length), why });
      }
      const [first] = left;
      const crash = said.indexOf("crashed with ");
      const last = crash < 0 ? said.trim().split("\n").slice(-6).join("\n") : said.slice(crash).trim();
      if (first && endless) report(left.has(current) ? current : first, `${endless}\nIt last said:\n${last}`);
      else if (first) report(first, `the renderer stopped in it, or in the test after, with exit code ${code >>> 0}. ${left.size - 1} more didn't run\n${last}`);
      done += left.size;
      resolve();
    });
  });
}

progress();
const lasted = [];
const whole = part === 1 && !args.length && !accept && !checks;
const beside = whole ? [rest("--skip", PREFIX, "--test-threads=4"), ...ALONE.map((name) => rest(name, "--exact", "--ignored"))] : [];
for (const queue of rounds) {
  const alone = queue.some(timed) && queue.every(timed);
  if (alone) await Promise.all(beside);
  const worker = async () => {
    for (let group; stuck < STUCK && (group = queue.shift()); ) {
      const began = Date.now();
      await run(group);
      lasted.push([Math.round((Date.now() - began) / 1000), folder(group[0]).slice(0, group.length > 1 ? 2 : 3).join("::"), group.length]);
    }
  };
  await Promise.all(Array.from({ length: alone ? 1 : jobs }, worker));
}
await Promise.all(beside);
if (tty) process.stdout.write("\r\x1b[K");
if (whole) console.log(`${others} tests of the rest of Ligma passed`);
// For parts that take as long as each other
if (parts > 1 || whole) console.log(`Took: ${lasted.sort((a, b) => b[0] - a[0]).slice(0, parts > 1 ? undefined : 12).map(([took, first, count]) => `${took} s for the ${count} from ${first}`).join(", ")}`);

// Where Figma's pictures were compared with, against fixed limits too, as
// figma.json only keeps them from getting further off than they were. Not
// with the software renderer, which draws otherwise than a GPU
const audited = [...new Set(names.map(folder).filter((parts) => parts[0] === "figma" && parts.length === 3).map((parts) => parts[1]))];
if (audited.length && software) console.log("Not audited against Figma's pictures, as that's only drawn by a GPU");
else if (audited.length && stuck < STUCK) {
  const audit = spawnSync("python", [path.join(root, "scripts/visual/audit.py"), "--check", ...(accept ? ["--accept"] : []), ...audited], {
    env: { ...env, LIGMA_VISUAL_TESTS: exe, LIGMA_VISUAL_AUDIT: parts > 1 ? `audit-${part}` : "audit" },
    encoding: "utf8",
    maxBuffer: 1 << 26,
  });
  const why = audit.error ? `it needs Python with numpy and opencv-python, pip install -r scripts/feel/requirements.txt (${audit.error.message})` : (audit.stdout + audit.stderr).trim();
  if (audit.error || audit.status) {
    failed.push({ name: "audit", why });
    console.log(`FAILED audit\n  ${why.split("\n").join("\n  ")}`);
  } else console.log(why);
}

// Every test that left pictures, with why
const shown = [];
for (const name of names) {
  const parts = folder(name);
  const look = (parts) => {
    const at = path.join(out, ...parts);
    if (!fs.existsSync(at)) return;
    const files = fs.readdirSync(at, { withFileTypes: true });
    if (files.some((file) => file.name === "why.txt")) shown.push({ name: parts.join("::"), why: fs.readFileSync(path.join(at, "why.txt"), "utf8"), pictures: files.filter((file) => file.name.endsWith(".png")).map((file) => path.relative(out, path.join(at, file.name)).replaceAll("\\", "/")) });
    for (const file of files) if (file.isDirectory()) look([...parts, file.name]);
  };
  look(parts);
}
for (const { name, why } of wrongs) shown.push({ name, why, pictures: [] });
const page = path.join(out, "report.html");
fs.rmSync(page, { force: true });
if (shown.length) {
  const text = (value) => value.replace(/[&<>"]/g, (c) => `&#${c.charCodeAt(0)};`);
  const label = (file) => path.basename(file, ".png").replace(/^\d+ /, "");
  const tests = shown.map(
    ({ name, why, pictures }) => `<section><h2>${text(name)}</h2><p>${text(why)}</p>
<div class="stage">${pictures.map((file, i) => `<img src="${encodeURI(file)}" alt="${text(label(file))}"${i ? " hidden" : ""} loading="lazy">`).join("")}</div>
<nav>${pictures.map((file, i) => `<button${i ? "" : ' class="on"'}>${text(label(file))}</button>`).join("")}</nav></section>`,
  );
  fs.writeFileSync(page, PAGE(accept ? "Accepted" : "What's off", tests.join("\n")));
}

function PAGE(title, body) {
  return `<!doctype html><meta charset="utf-8"><title>${title}</title>
<style>
:root { color-scheme: light dark; font: 14px system-ui; }
body { margin: 24px; }
section { margin: 0 0 40px; }
h2 { font-size: 15px; margin: 0 0 4px; }
p { margin: 0 0 10px; opacity: 0.7; max-width: 100ch; white-space: pre-wrap; }
.stage { overflow: auto; max-height: 90vh; border: 1px solid #8884; width: fit-content; max-width: 100%; }
img { display: block; image-rendering: pixelated; }
img[hidden] { display: none; }
nav { margin-top: 8px; display: flex; gap: 6px; }
button { font: inherit; padding: 4px 10px; }
button.on { outline: 2px solid currentColor; }
</style>
<h1>${title}</h1>
<p>Hover a name to see that picture in the same place. Scroll over a picture with Alt held to zoom in</p>
${body}
<script>
for (const section of document.querySelectorAll("section")) {
  const pictures = section.querySelectorAll("img"), buttons = section.querySelectorAll("button"), stage = section.querySelector(".stage");
  const show = (at) => { pictures.forEach((p, i) => (p.hidden = i !== at)); buttons.forEach((b, i) => b.classList.toggle("on", i === at)); };
  buttons.forEach((button, at) => { button.onmouseenter = button.onfocus = button.onclick = () => show(at); });
  let zoom = 1;
  stage.addEventListener("wheel", (e) => {
    if (!e.altKey) return;
    e.preventDefault();
    const r = stage.getBoundingClientRect(), x = e.clientX - r.x, y = e.clientY - r.y, was = zoom;
    zoom = Math.min(16, Math.max(1, zoom * (e.deltaY < 0 ? 2 : 0.5)));
    const left = (stage.scrollLeft + x) * (zoom / was) - x, top = (stage.scrollTop + y) * (zoom / was) - y;
    for (const p of pictures) p.style.width = p.naturalWidth * zoom + "px";
    stage.scrollTo(left, top);
  }, { passive: false });
}
</script>`;
}

const took = `${Math.round((Date.now() - started) / 1000)} s`;
if (accept) console.log(`${names.length - failed.length} of ${names.length} accepted in ${took}, ${shown.length} drawn otherwise than before${failed.length ? `, ${failed.length} failed, which can't be accepted` : ""}`);
else console.log(failed.length ? `${new Set(failed.map(({ name }) => name)).size} of ${names.length} failed in ${took}` : `All ${names.length} passed in ${took}`);
if (stuck >= STUCK) console.log(`The renderer never stopped drawing in ${stuck} of them, so the rest weren't run`);
if (shown.length) console.log(`See ${pathToFileURL(page)}`);
process.exitCode = failed.length ? 1 : 0;
