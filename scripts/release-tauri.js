// Builds the Tauri installer and prepares the GitHub release that installed copies of Huss update to.
//
//   1. raise "version" in src-tauri/tauri.conf.json (and the workspace Cargo.toml)
//   2. add an entry for that version at the top of the changelog (public/changelog.json, or ui/changelog.json once
//      the new UI has one); it becomes the release notes
//   3. commit and push, then:  node scripts/release-tauri.js            build + sign, print the gh command
//                              node scripts/release-tauri.js --dry      build without signing (no updater files)
//                              node scripts/release-tauri.js --publish  build + sign + run the gh command
//   add --prerelease to publish it as a GitHub pre-release: neither 1.x nor 2.x copies update to a pre-release
//   (both look at /releases/latest); promote it later with  gh release edit v<version> --prerelease=false --latest
//   A version with a "-" (2.0.0-beta.1) is always a pre-release. See docs/port/RELEASING.md.
//
// Signing (needed for updates; one time): `cargo tauri signer generate -w %USERPROFILE%\.tauri\huss.key`
//   - put the PUBLIC key (the .pub file's text) into src-tauri/tauri.conf.json -> plugins.updater.pubkey
//   - keep the private key out of the repo; before a release set
//       $env:TAURI_SIGNING_PRIVATE_KEY = Get-Content -Raw $env:USERPROFILE\.tauri\huss.key   (or the path itself)
//       $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = '<the password you chose>'
//   Losing the private key means installed copies can never update again: back it up.
//
// What the release holds:
//   Huss-Setup-<v>.exe (+ .sig)   the NSIS installer, per user
//   latest.json                   what 2.x copies check (tauri-plugin-updater, signed)
//   latest.yml                    what 1.x (Electron) copies check, so they move to 2.x by themselves
// Needs the GitHub CLI (gh) signed in to an account that can publish to the repo, only for --publish.
const fs = require('fs');
const path = require('path');
const crypto = require('crypto');
const { execSync } = require('child_process');

const root = path.join(__dirname, '..');
const OWNER = 'DivineToolkit', REPO = 'Huss';
const conf = JSON.parse(fs.readFileSync(path.join(root, 'src-tauri', 'tauri.conf.json'), 'utf8'));
const dry = process.argv.includes('--dry');
const publish = process.argv.includes('--publish');
const asPrerelease = process.argv.includes('--prerelease');
const version = conf.version, tag = 'v' + version;
const run = (cmd, env = {}) => { console.log('> ' + cmd); execSync(cmd, { cwd: root, stdio: 'inherit', env: { ...process.env, ...env } }); };
const quiet = (cmd) => { try { return execSync(cmd, { cwd: root, stdio: ['ignore', 'pipe', 'ignore'] }).toString(); } catch { return null; } };
const stop = (msg) => { console.error('\n' + msg); process.exit(1); };

// ---- checks ----
const logFile = ['ui/changelog.json', 'public/changelog.json'].map((f) => path.join(root, f)).find((f) => fs.existsSync(f));
if (!logFile) stop('No changelog.json found (ui/ or public/).');
const log = JSON.parse(fs.readFileSync(logFile, 'utf8'));
const rel = path.relative(root, logFile);
const entry = log.find((r) => r.version === version);
if (!entry) stop(`${rel} has no entry for ${version}. Add one at the top first.`);
if (log[0].version !== version) stop(`The newest entry in ${rel} is ${log[0].version}, not ${version}.`);
const pubkey = (conf.plugins?.updater?.pubkey || '').trim();
if (!dry) {
  if (!pubkey) stop('No update signing key yet: src-tauri/tauri.conf.json has an empty plugins.updater.pubkey.\n'
    + 'Make one (docs/port/RELEASING.md, step 1), or build an unsigned installer with --dry (2.x copies will not see it).');
  if (!/^[A-Za-z0-9+/=\s]+$/.test(pubkey)) stop('plugins.updater.pubkey in src-tauri/tauri.conf.json should be the base64 text of the .pub file.');
  if (!process.env.TAURI_SIGNING_PRIVATE_KEY) stop('TAURI_SIGNING_PRIVATE_KEY is not set. Set it to the private key (its text or its path) and\n'
    + 'TAURI_SIGNING_PRIVATE_KEY_PASSWORD to its password; see docs/port/RELEASING.md, step 3.');
  if (process.env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD === undefined) console.warn('TAURI_SIGNING_PRIVATE_KEY_PASSWORD is not set: fine only if the key has no password.');
}
if (publish && quiet('gh --version') === null) stop('The GitHub CLI (gh) is not installed.');
if (publish && quiet(`gh release view ${tag} -R ${OWNER}/${REPO}`) !== null) stop(`${tag} is already released. Raise the version first.`);

// ---- build ----
// NSIS dislikes very long paths: HUSS_TARGET_DIR (e.g. C:\hussb) puts the build output somewhere short
const target = process.env.HUSS_TARGET_DIR || process.env.CARGO_TARGET_DIR || path.join(root, 'target');
const overrides = { bundle: { createUpdaterArtifacts: !dry } };
const cfgFile = path.join(require('os').tmpdir(), `huss-release-${process.pid}.json`);
fs.writeFileSync(cfgFile, JSON.stringify(overrides));
try {
  // only the app goes to `target`: the engine step (scripts/build-engine.ps1) reads its wasm from the repo's own target
  // folder, so a CARGO_TARGET_DIR around it would leave an old engine in ui/pkg, or none
  run(`cargo tauri build --bundles nsis --config "${cfgFile}" -- --target-dir "${target}"`, { CARGO_TARGET_DIR: undefined });
} finally { fs.rmSync(cfgFile, { force: true }); }

const nsisDir = path.join(target, 'release', 'bundle', 'nsis');
const built = fs.readdirSync(nsisDir).find((f) => f.startsWith(`${conf.productName}_${version}_`) && f.endsWith('-setup.exe'));
if (!built) stop(`The build did not make ${conf.productName}_${version}_x64-setup.exe in ${nsisDir}.`);

const dist = path.join(root, 'dist', version);
fs.rmSync(dist, { recursive: true, force: true });
fs.mkdirSync(dist, { recursive: true });
const exe = `Huss-Setup-${version}.exe`;
fs.copyFileSync(path.join(nsisDir, built), path.join(dist, exe));
const files = [exe];
const url = `https://github.com/${OWNER}/${REPO}/releases/download/${tag}/${exe}`;
const notes = entry.items.map((t) => '- ' + t).join('\n');

if (!dry) {
  const sigFile = path.join(nsisDir, built + '.sig');
  if (!fs.existsSync(sigFile)) stop(`The build did not sign the installer (${built}.sig is missing).`);
  const signature = fs.readFileSync(sigFile, 'utf8').trim();
  fs.writeFileSync(path.join(dist, exe + '.sig'), signature);
  fs.writeFileSync(path.join(dist, 'latest.json'), JSON.stringify({
    version, notes, pub_date: new Date().toISOString(),
    platforms: { 'windows-x86_64': { signature, url } },
  }, null, 2));
  files.push(exe + '.sig', 'latest.json');
}

// 1.x copies (electron-updater) read latest.yml: it names the installer, its sha512 and size
const bytes = fs.readFileSync(path.join(dist, exe));
const sha512 = crypto.createHash('sha512').update(bytes).digest('base64');
fs.writeFileSync(path.join(dist, 'latest.yml'), [
  `version: ${version}`,
  'files:',
  `  - url: ${exe}`,
  `    sha512: ${sha512}`,
  `    size: ${bytes.length}`,
  `path: ${exe}`,
  `sha512: ${sha512}`,
  `releaseDate: '${new Date().toISOString()}'`,
  '',
].join('\n'));
files.push('latest.yml');

const notesFile = path.join(dist, 'notes.md');
fs.writeFileSync(notesFile, notes + `\n\nDownload **${exe}** below and run it. If you already have Huss 1.1.0 or newer, it updates itself.`);

// ---- publish ----
const prerelease = asPrerelease || /-/.test(version) ? ' --prerelease --latest=false' : ''; // pre-releases are not offered as updates
const branch = process.env.HUSS_RELEASE_BRANCH || (quiet('git rev-parse --abbrev-ref HEAD') || 'main').trim();
const gh = `gh release create ${tag} ${files.map((f) => `"${path.join(dist, f)}"`).join(' ')} -R ${OWNER}/${REPO} --title "Huss ${version}" --notes-file "${notesFile}" --target ${branch}${prerelease}`;
fs.writeFileSync(path.join(dist, 'publish.cmd'), gh + '\r\n');
console.log(`\nBuilt ${tag} in ${dist} (${(bytes.length / 1048576).toFixed(1)} MB).`);
if (dry) { console.log('Not signed (--dry): no latest.json, so 2.x copies would not see it.'); process.exit(0); }
if (!publish) { console.log(`To publish:\n  ${gh}\n(also saved as ${path.join(dist, 'publish.cmd')})`); process.exit(0); }
run(gh);
console.log(prerelease
  ? `\nPublished ${tag} as a pre-release: no installed copy updates to it. Promote it with\n  gh release edit ${tag} -R ${OWNER}/${REPO} --prerelease=false --latest`
  : `\nPublished ${tag}. Installed copies pick it up within a few hours, or on their next start.`);
