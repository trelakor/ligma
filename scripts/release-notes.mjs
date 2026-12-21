// Prints the GitHub release notes for a version: its CHANGELOG.md section,
// then install steps naming that version's files. Exits with an error if
// CHANGELOG.md has no section for the version
//
//   node scripts/release-notes.mjs 0.5.0
//   node scripts/release-notes.mjs   # version from src-tauri/tauri.conf.json

import { readFileSync } from "node:fs";

const root = new URL("..", import.meta.url);
const version =
  process.argv[2] ?? JSON.parse(readFileSync(new URL("src-tauri/tauri.conf.json", root))).version;

// The section runs from "## <version>" to the next "## " heading
const changelog = readFileSync(new URL("CHANGELOG.md", root), "utf8");
const escaped = version.replaceAll(".", "\\.");
const section = changelog.match(new RegExp(`^## ${escaped}(?: .*)?\\n([\\s\\S]*?)(?=^## |(?![\\s\\S]))`, "m"));
const changes = section?.[1].trim();
if (!changes) {
  console.error(`CHANGELOG.md has no section for ${version}. Add "## ${version} - <date>" with its changes.`);
  process.exit(1);
}

// Ligma updates itself from 0.5.0 on
const [major, minor] = version.split(".").map(Number);
const selfUpdating = major > 0 || minor >= 5;
const firstSelfUpdating = version === "0.5.0";

const updating = selfUpdating
  ? firstSelfUpdating
    ? `
**Updating**: earlier versions can't update themselves, so install ${version} once by hand. From then on Ligma updates itself.
`
    : `
**Updating**: Ligma 0.5.0 or later updates itself to ${version}. It offers to restart when the update is ready. Older versions need to install ${version} once by hand.
`
  : "";

console.log(`## What's new in ${version}

${changes}

## Install

**macOS** (Apple Silicon and Intel): download \`Ligma_${version}_universal.dmg\` and drag Ligma to Applications.
The app is not notarized, so run \`xattr -dr com.apple.quarantine /Applications/Ligma.app\` once, or allow it in System Settings → Privacy & Security → Open Anyway.

**Windows**: download \`Ligma_${version}_x64-setup.exe\` and run it. The first time, it walks you through installing and picking a theme, then opens Ligma.
The installer is not signed. If SmartScreen warns, choose More info → Run anyway.

**Linux**: \`curl -fsSL https://www.useligma.com/install.sh | sh\` installs the package for your processor and distro. Or by hand:

**Linux** (x86_64): download \`Ligma_${version}_amd64.AppImage\`, make it executable (\`chmod +x Ligma_${version}_amd64.AppImage\`) and run it. Or install \`Ligma_${version}_amd64.deb\` (Debian, Ubuntu) with \`sudo apt install ./Ligma_${version}_amd64.deb\`, \`Ligma-${version}-1.x86_64.rpm\` with \`sudo dnf install ./Ligma-${version}-1.x86_64.rpm\` (Fedora) or \`sudo zypper install ./Ligma-${version}-1.x86_64.rpm\` (openSUSE), or \`ligma-bin-${version}-1-x86_64.pkg.tar.zst\` (Arch, Manjaro) with \`sudo pacman -U ./ligma-bin-${version}-1-x86_64.pkg.tar.zst\`.

**Linux** (ARM64): the same, with \`Ligma_${version}_aarch64.AppImage\`, \`Ligma_${version}_arm64.deb\`, \`Ligma-${version}-1.aarch64.rpm\` or \`ligma-bin-${version}-1-aarch64.pkg.tar.zst\`.
${updating}`);
