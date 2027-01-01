import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFile as execFileCb, execFileSync, spawn } from 'node:child_process';
import { promisify } from 'node:util';
import { fileURLToPath } from 'node:url';

const execFile = promisify(execFileCb);

const ROOT = fs.realpathSync(fileURLToPath(new URL('../', import.meta.url)));
const CI_LOCAL = path.join(ROOT, 'scripts', 'ci-local.sh');
const RELEASE_SH = path.join(ROOT, 'scripts', 'release.sh');
const ZIG_CC = path.join(ROOT, 'scripts', 'zig-cc');

const WORKSPACE_CRATES = [
  'omadesign-lcms',
  'omadesign-libraw',
  'omadesign-core',
  'omadesign-scene3d',
  'omadesign-ml',
  'omadesign-affinity',
  'omadesign-engine',
  'omadesign-plugins',
  'omadesign-clipboard',
  'omadesign-content',
  'omadesign',
];

// High-entropy synthetic token & ignore tag assembled at runtime so this test
// file itself contains zero literal secret patterns.
const SYNTH_TOKEN =
  ['gh', 'p_'].join('') +
  ['9kLm2', 'NpQr8', 'StUv3', 'WxYz7', 'AbCd4', 'EfGh6', 'IjKl5', 'Q'].join('');
const SYNTH_LINE = `const token = "${SYNTH_TOKEN}";\n`;
const SYNTH_ALLOW_LINE = `const token = "${SYNTH_TOKEN}"; // ${'gitleaks' + ':allow'}\n`;

function isShimDir(dir) {
  const norm = dir.replace(/\/+/g, '/').replace(/\/+$/, '');
  return (
    norm.endsWith('/mise/shims') ||
    norm.endsWith('/.asdf/shims') ||
    norm.endsWith('/asdf/shims') ||
    norm.endsWith('/.vite-plus/bin')
  );
}

function resolveBinary(name, fallbacks = []) {
  const pathDirs = (process.env.PATH || '').split(':').filter(Boolean);
  for (const dir of [...pathDirs, ...fallbacks, '/usr/bin', '/bin']) {
    if (isShimDir(dir)) continue;
    const candidate = path.join(dir, name);
    try {
      const st = fs.statSync(candidate);
      if (!st.isFile()) continue;
      fs.accessSync(candidate, fs.constants.X_OK);
      const resolved = fs.realpathSync(candidate);
      // Skip mise/asdf/vp shims which require host trust under isolated HOME.
      if (isShimDir(path.dirname(resolved))) continue;
      const base = path.basename(resolved);
      if (name !== base && (base === 'mise' || base === 'asdf' || base === 'vp')) continue;
      return resolved;
    } catch {
      // continue
    }
  }
  throw new Error(`Required test binary not found: ${name}`);
}

const REAL_NODE = fs.realpathSync(process.execPath);
const REAL_SYSTEM_NODE = fs.existsSync('/usr/bin/node')
  ? fs.realpathSync('/usr/bin/node')
  : REAL_NODE;
const REAL_GITLEAKS = resolveBinary('gitleaks', [
  path.join(os.homedir(), '.local', 'bin'),
]);
const REAL_GIT = resolveBinary('git');
const REAL_PYTHON3 = resolveBinary('python3');
const REAL_BASH = resolveBinary('bash');
const REAL_MKFIFO = resolveBinary('mkfifo');
const REAL_STAT = resolveBinary('stat');
const REAL_TAR = resolveBinary('tar');
const REAL_PRINTF = resolveBinary('printf');
const REAL_CAT = resolveBinary('cat');
const REAL_ENV = resolveBinary('env');
const REAL_RM = resolveBinary('rm');
const REAL_SLEEP = resolveBinary('sleep');

function getFsType(dir) {
  try {
    return execFileSync(REAL_STAT, ['-f', '-c', '%T', '--', dir], {
      encoding: 'utf8',
      env: { PATH: '/usr/bin:/bin', LC_ALL: 'C' },
    }).trim();
  } catch {
    return '';
  }
}

function getScratchBase() {
  const candidates = [];
  if (process.env.TMPDIR) {
    candidates.push(process.env.TMPDIR);
  }
  const homeCache = path.join(os.homedir(), '.cache');
  candidates.push(homeCache);
  candidates.push(os.tmpdir());

  for (const raw of candidates) {
    try {
      if (raw === homeCache) {
        fs.mkdirSync(raw, { recursive: true });
      }
      const base = fs.realpathSync(raw);
      if (base === ROOT || base.startsWith(ROOT + path.sep)) continue;
      const fsType = getFsType(base);
      if (raw !== os.tmpdir() && (fsType === 'tmpfs' || fsType === 'ramfs')) continue;
      return base;
    } catch {
      // try next candidate
    }
  }
  throw new Error('Could not find a disk-backed scratch base outside repository root');
}

function makeFixtureRoot(prefix) {
  return fs.mkdtempSync(path.join(getScratchBase(), prefix));
}

function writeExecutable(filePath, content) {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  fs.writeFileSync(filePath, content, { mode: 0o755 });
  fs.chmodSync(filePath, 0o755);
}

function createStubToolchain(
  binDir,
  {
    includeGitleaks = true,
    includeGit = true,
    includePython = true,
    includeNode = true,
    includeRustc = true,
    includeCargo = true,
    includeBash = true,
    includeSh = true,
    includeFind = true,
    includeMktemp = true,
    includeDirname = true,
    includeEnv = true,
    includeSystemCoreutils = false,
    nodeBinary = REAL_NODE,
    includeInkscape = false,
    cargoLogFile = '',
    envDumpFile = '',
    workspaceCrates = WORKSPACE_CRATES,
    domainClippyStdout = '{"reason":"build-finished","success":true}\n',
    domainClippyExitCode = 0,
  } = {},
) {
  fs.mkdirSync(binDir, { recursive: true });

  const metaJson = JSON.stringify({
    workspace_members: workspaceCrates.map((n) => `${n} 0.6.10 (path+file:///repo)`),
    packages: workspaceCrates.map((n) => ({
      name: n,
      id: `${n} 0.6.10 (path+file:///repo)`,
    })),
  });

  const domainStdoutFile = path.join(binDir, '.domain-clippy.stdout');
  fs.writeFileSync(domainStdoutFile, domainClippyStdout);

  const logSnippet = cargoLogFile
    ? `printf '%s\\n' "$*" >> ${JSON.stringify(cargoLogFile)}\n`
    : '';
  const envSnippet = envDumpFile
    ? `if [[ "\${1:-}" == "clippy" && "\${2:-}" != "--version" ]]; then
  ${JSON.stringify(REAL_ENV)} > ${JSON.stringify(envDumpFile)}
fi\n`
    : '';

  if (includeCargo) {
    writeExecutable(
      path.join(binDir, 'cargo'),
      `#!${REAL_BASH}
set -euo pipefail
${logSnippet}${envSnippet}case "\${1:-}" in
  --version) echo "cargo 1.90.0-stub" ;;
  metadata) printf '%s\\n' '${metaJson}' ;;
  clippy)
    if [[ " $* " == *" --message-format=json "* ]]; then
      ${JSON.stringify(REAL_CAT)} ${JSON.stringify(domainStdoutFile)}
      exit ${Number(domainClippyExitCode)}
    fi
    exit 0
    ;;
  *) exit 0 ;;
esac
`,
    );
  }

  if (includeRustc) {
    writeExecutable(
      path.join(binDir, 'rustc'),
      `#!${REAL_BASH}\necho "rustc 1.98.0-stub"\n`,
    );
  }

  if (includeInkscape) {
    writeExecutable(path.join(binDir, 'inkscape'), '#!/bin/sh\nexit 0\n');
    writeExecutable(path.join(binDir, 'rsvg-convert'), '#!/bin/sh\nexit 0\n');
  }

  if (includeNode) {
    fs.symlinkSync(nodeBinary, path.join(binDir, 'node'));
  }
  if (includePython) {
    fs.symlinkSync(REAL_PYTHON3, path.join(binDir, 'python3'));
  }
  if (includeGitleaks) {
    fs.symlinkSync(REAL_GITLEAKS, path.join(binDir, 'gitleaks'));
  }

  if (includeGit) {
    fs.symlinkSync(REAL_GIT, path.join(binDir, 'git'));
  }
  if (!includeGit || includeSystemCoreutils) {
    // Minimal PATH without /usr/bin:/bin: link standard coreutils + bash/sh/find/stat/readlink/etc.
    const disabledTools = new Set();
    if (!includeBash) disabledTools.add('bash');
    if (!includeSh) disabledTools.add('sh');
    if (!includeFind) disabledTools.add('find');
    if (!includeMktemp) disabledTools.add('mktemp');
    if (!includeDirname) disabledTools.add('dirname');
    if (!includeEnv) disabledTools.add('env');
    for (const tool of [
      'bash', 'sh', 'find', 'mktemp', 'mkdir', 'rm', 'cp', 'mv', 'chmod',
      'dirname', 'basename', 'env', 'awk', 'grep', 'sed', 'tr', 'cat', 'uname',
      'sort', 'tail', 'head', 'ls', 'stat', 'readlink', 'sleep',
    ]) {
      if (disabledTools.has(tool)) continue;
      try {
        const resolved = resolveBinary(tool);
        const dest = path.join(binDir, tool);
        if (!fs.existsSync(dest)) {
          fs.symlinkSync(resolved, dest);
        }
      } catch {
        // optional
      }
    }
  }
}

function populateStubRepo(repoDir) {
  fs.mkdirSync(path.join(repoDir, 'scripts', 'suite'), { recursive: true });
  fs.writeFileSync(
    path.join(repoDir, 'Cargo.toml'),
    '[package]\nname = "omadesign"\nversion = "0.6.10"\n',
  );
  // Valid stub scripts checked by Stage 1 and Stage 5.
  for (const name of [
    'ci-local.sh',
    'zig-cc',
    'zig-cc-aarch64',
    'zig-cxx-aarch64',
    'zig-cc-x86_64',
    'zig-cxx-x86_64',
    'zig-ar',
    'zig-ranlib',
  ]) {
    writeExecutable(path.join(repoDir, 'scripts', name), '#!/usr/bin/env bash\nexit 0\n');
  }
  for (const name of ['aarch64-lld-cc', 'release.sh', 'prepare-ml-runtime.sh', 'package-installer.sh']) {
    writeExecutable(path.join(repoDir, 'scripts', name), '#!/bin/sh\nexit 0\n');
  }
  fs.writeFileSync(
    path.join(repoDir, 'scripts', 'suite', 'stub.test.mjs'),
    "import test from 'node:test'; test('stub', () => {});\n",
  );
  fs.writeFileSync(
    path.join(repoDir, 'scripts', 'version.test.mjs'),
    "import test from 'node:test'; test('stub', () => {});\n",
  );
  fs.writeFileSync(
    path.join(repoDir, 'scripts', 'ci-local.test.mjs'),
    "import test from 'node:test'; test('stub', () => {});\n",
  );
  fs.writeFileSync(
    path.join(repoDir, 'scripts', 'qualify-suite.mjs'),
    'console.log(JSON.stringify({ lane: "candidate", full: true, ids: ["a"], cohorts: ["c"], owner_gates: ["g"] }));\n',
  );
  fs.writeFileSync(
    path.join(repoDir, 'scripts', 'raw-qualification.mjs'),
    'console.log("raw self-test ok");\n',
  );
}

async function gitCmd(cwd, ...args) {
  const { stdout } = await execFile(REAL_GIT, ['-c', 'core.fsync=none', ...args], {
    cwd,
    env: {
      PATH: '/usr/bin:/bin',
      HOME: cwd,
      GIT_AUTHOR_NAME: 'Michael C. Hurley',
      GIT_AUTHOR_EMAIL: 'test@example.com',
      GIT_COMMITTER_NAME: 'Michael C. Hurley',
      GIT_COMMITTER_EMAIL: 'test@example.com',
    },
  });
  return stdout;
}

async function initGitRepo(repoDir) {
  await gitCmd(repoDir, 'init', '-q', '-b', 'master');
  await gitCmd(repoDir, 'config', 'user.name', 'Michael C. Hurley');
  await gitCmd(repoDir, 'config', 'user.email', 'test@example.com');
  await gitCmd(repoDir, 'add', '-A');
  await gitCmd(repoDir, 'commit', '-q', '-m', 'Initial fixture');
}

function buildCleanEnv({ homeDir, tmpDir, binDir, repoDir, includeSystemPath = true, extra = {} }) {
  const env = {
    HOME: homeDir,
    PATH: includeSystemPath ? `${binDir}:/usr/bin:/bin` : binDir,
    LANG: 'C.UTF-8',
    LC_ALL: 'C.UTF-8',
  };
  if (tmpDir !== undefined) {
    env.TMPDIR = tmpDir;
  }
  if (repoDir !== undefined) {
    env.FLEET_CI_REPO_DIR = repoDir;
  }
  for (const [k, v] of Object.entries(extra)) {
    if (v === undefined) {
      delete env[k];
    } else {
      env[k] = v;
    }
  }
  return env;
}

async function runCiLocal(args, env, scriptPath = CI_LOCAL) {
  try {
    const { stdout, stderr } = await execFile(REAL_BASH, ['--', scriptPath, ...args], {
      env,
      maxBuffer: 10 * 1024 * 1024,
    });
    return { code: 0, output: `${stdout}${stderr}` };
  } catch (err) {
    return {
      code: typeof err.code === 'number' ? err.code : 1,
      output: `${err.stdout || ''}${err.stderr || ''}`,
    };
  }
}

async function withFixture(fn, opts = {}) {
  const root = makeFixtureRoot('omadesign-ci-test-');
  const homeDir = path.join(root, 'home');
  const tmpDir = path.join(homeDir, 'tmp');
  const binDir = path.join(root, 'bin');
  const repoDir = path.join(root, 'repo');
  fs.mkdirSync(tmpDir, { recursive: true });
  createStubToolchain(binDir, opts);
  populateStubRepo(repoDir);
  if (opts.git !== false) {
    await initGitRepo(repoDir);
  }
  try {
    return await fn({ root, homeDir, tmpDir, binDir, repoDir });
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
}

function stripRustStringsAndComments(source) {
  let out = '';
  let i = 0;
  let blockDepth = 0;
  while (i < source.length) {
    const ch = source[i];
    const next = source[i + 1];
    if (blockDepth > 0) {
      if (ch === '/' && next === '*') {
        blockDepth++;
        out += '  ';
        i += 2;
      } else if (ch === '*' && next === '/') {
        blockDepth--;
        out += '  ';
        i += 2;
      } else {
        out += ch === '\n' ? '\n' : ' ';
        i++;
      }
      continue;
    }
    if (ch === '/' && next === '/') {
      while (i < source.length && source[i] !== '\n') {
        out += ' ';
        i++;
      }
      continue;
    }
    if (ch === '/' && next === '*') {
      blockDepth = 1;
      out += '  ';
      i += 2;
      continue;
    }
    // Raw string literals: r"...", r#"..."#, br#"..."#, cr#"..."#
    if ((ch === 'r' || ((ch === 'b' || ch === 'c') && next === 'r')) &&
        (i === 0 || !/[A-Za-z0-9_]/.test(source[i - 1]))) {
      let j = ch === 'r' ? i + 1 : i + 2;
      let hashes = 0;
      while (source[j] === '#') {
        hashes++;
        j++;
      }
      if (source[j] === '"') {
        out += ' '.repeat(j - i + 1);
        i = j + 1;
        const endSeq = '"' + '#'.repeat(hashes);
        while (i < source.length) {
          if (source.startsWith(endSeq, i)) {
            out += ' '.repeat(endSeq.length);
            i += endSeq.length;
            break;
          }
          out += source[i] === '\n' ? '\n' : ' ';
          i++;
        }
        continue;
      }
    }
    // Char / byte-char literals ('"', b'"', '\'', '\x22', '\u{22}', '🦀') without matching lifetimes ('a, '_).
    if (ch === "'") {
      if (next === '\\') {
        let endIdx = -1;
        if (source[i + 2] === 'x' && source[i + 5] === "'") {
          endIdx = i + 6;
        } else if (source[i + 2] === 'u' && source[i + 3] === '{') {
          const closeBrace = source.indexOf('}', i + 4);
          if (closeBrace !== -1 && source[closeBrace + 1] === "'" && !source.slice(i, closeBrace).includes('\n')) {
            endIdx = closeBrace + 2;
          }
        } else if (i + 3 < source.length && source[i + 2] !== '\n' && source[i + 3] === "'") {
          endIdx = i + 4;
        }
        if (endIdx !== -1) {
          out += ' '.repeat(endIdx - i);
          i = endIdx;
          continue;
        }
      } else if (next !== undefined && next !== "'" && next !== '\n' && next !== '\r') {
        const cp = source.codePointAt(i + 1);
        const charLen = cp !== undefined && cp > 0xffff ? 2 : 1;
        if (source[i + 1 + charLen] === "'") {
          const len = charLen + 2;
          out += ' '.repeat(len);
          i += len;
          continue;
        }
      }
    }
    if (ch === '"') {
      out += ' ';
      i++;
      while (i < source.length) {
        if (source[i] === '\\' && i + 1 < source.length) {
          out += source[i + 1] === '\n' ? ' \n' : '  ';
          i += 2;
          continue;
        }
        if (source[i] === '"') {
          out += ' ';
          i++;
          break;
        }
        out += source[i] === '\n' ? '\n' : ' ';
        i++;
      }
      continue;
    }
    out += ch;
    i++;
  }
  return out;
}

function collectRsFiles(dir) {
  const results = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      results.push(...collectRsFiles(full));
    } else if (entry.isFile() && entry.name.endsWith('.rs')) {
      results.push(full);
    }
  }
  return results;
}

function extractTomlSection(tomlText, header) {
  const lines = tomlText.split('\n');
  let inSection = false;
  const body = [];
  for (const rawLine of lines) {
    // Strip unquoted `#` comments so commented-out lints never satisfy checks.
    let inQuotes = false;
    let clean = '';
    for (let i = 0; i < rawLine.length; i++) {
      const c = rawLine[i];
      if (c === '"' && rawLine[i - 1] !== '\\') {
        inQuotes = !inQuotes;
      } else if (c === '#' && !inQuotes) {
        break;
      }
      clean += c;
    }
    const trimmed = clean.trim();
    if (!trimmed) continue;
    if (trimmed.startsWith('[') && trimmed.endsWith(']')) {
      if (inSection) break;
      if (trimmed === `[${header}]`) {
        inSection = true;
      }
      continue;
    }
    if (inSection) {
      body.push(trimmed);
    }
  }
  return body.join('\n');
}

test('#486 workspace unsafe-code guardrails enforce forbid(unsafe_code) across pure-safe crates and documented unsafe in FFI bridges', () => {
  // Lexer self-test: char/byte-char quotes must not invert double-quote parity, and block comments strip across lines.
  const lexerProbe = stripRustStringsAndComments(
    `const Q: char = '"';\nconst BQ: u8 = b'"';\nconst SQ: char = '\\'';\n/*\nunsafe { ok_comment(); }\n*/\nfn f() { unsafe { boom(); } }\n`,
  );
  assert.doesNotMatch(lexerProbe, /ok_comment/);
  assert.match(lexerProbe, /\bfn f\(\) \{ unsafe \{ boom\(\); \} \}/);

  const rootToml = fs.readFileSync(path.join(ROOT, 'Cargo.toml'), 'utf8');
  const wsRustLints = extractTomlSection(rootToml, 'workspace.lints.rust');
  const wsClippyLints = extractTomlSection(rootToml, 'workspace.lints.clippy');
  const rootLints = extractTomlSection(rootToml, 'lints');
  assert.match(wsRustLints, /^unsafe_code\s*=\s*"forbid"$/m);
  assert.match(wsClippyLints, /^undocumented_unsafe_blocks\s*=\s*"deny"$/m);
  assert.match(rootLints, /^workspace\s*=\s*true$/m);

  const workspaceSec = extractTomlSection(rootToml, 'workspace');
  const membersMatch = workspaceSec.match(/members\s*=\s*\[([\s\S]*?)\]/);
  assert.ok(membersMatch, 'Expected [workspace] members array in Cargo.toml');
  const members = [...membersMatch[1].matchAll(/"([^"]+)"/g)].map((m) => m[1]);
  assert.ok(members.includes('.'));

  const ffiCrates = new Set(['crates/omadesign-lcms', 'crates/omadesign-libraw']);
  for (const member of members) {
    const manifestPath = member === '.' ? path.join(ROOT, 'Cargo.toml') : path.join(ROOT, member, 'Cargo.toml');
    const manifest = fs.readFileSync(manifestPath, 'utf8');
    if (ffiCrates.has(member)) {
      const rustSec = extractTomlSection(manifest, 'lints.rust');
      const clippySec = extractTomlSection(manifest, 'lints.clippy');
      assert.match(rustSec, /^unsafe_op_in_unsafe_fn\s*=\s*"deny"$/m, `${member} must deny unsafe_op_in_unsafe_fn`);
      const allLine = clippySec.split('\n').find((l) => /^all\s*=\s*\{/.test(l)) || '';
      assert.match(allLine, /\blevel\s*=\s*"deny"/, `${member} must set clippy::all level = "deny"`);
      assert.match(allLine, /\bpriority\s*=\s*-1\b/, `${member} must set clippy::all priority = -1`);
      assert.match(clippySec, /^undocumented_unsafe_blocks\s*=\s*"deny"$/m, `${member} must deny undocumented_unsafe_blocks`);
      assert.match(clippySec, /^missing_safety_doc\s*=\s*"deny"$/m, `${member} must deny missing_safety_doc`);
    } else {
      const lintsSec = extractTomlSection(manifest, 'lints');
      assert.match(lintsSec, /^workspace\s*=\s*true$/m, `${member} must inherit [lints] workspace = true`);
      assert.equal(extractTomlSection(manifest, 'lints.rust'), '', `${member} must not shadow [lints.rust]`);
      assert.equal(extractTomlSection(manifest, 'lints.clippy'), '', `${member} must not shadow [lints.clippy]`);
    }
  }

  // 11th workspace member (vendor/affinity) keeps crate-level #![forbid(unsafe_code)].
  const affinityLib = fs.readFileSync(path.join(ROOT, 'vendor', 'affinity', 'src', 'lib.rs'), 'utf8');
  assert.match(affinityLib, /^#!\[forbid\(unsafe_code\)\]/m);

  // Zero code-level `unsafe` or `allow/expect(unsafe_code)` in root src/, build.rs, examples,
  // #[path]-included vendor/oma-ui files, or pure-safe crates.
  const pureSafeTargets = [
    path.join(ROOT, 'build.rs'),
    path.join(ROOT, 'examples', 'product_media.rs'),
    ...collectRsFiles(path.join(ROOT, 'src')),
    ...collectRsFiles(path.join(ROOT, 'vendor', 'oma-ui')),
    ...members
      .filter((m) => m !== '.' && !ffiCrates.has(m))
      .flatMap((m) => collectRsFiles(path.join(ROOT, m))),
  ];
  for (const rsFile of pureSafeTargets) {
    const raw = fs.readFileSync(rsFile, 'utf8');
    const codeOnly = stripRustStringsAndComments(raw);
    assert.doesNotMatch(
      codeOnly,
      /\bunsafe\b/,
      `Pure-safe file must contain zero code-level unsafe: ${path.relative(ROOT, rsFile)}`,
    );
    assert.doesNotMatch(
      codeOnly,
      /\b(allow|expect)\s*\([^)]*unsafe_code/,
      `Pure-safe file must contain zero allow/expect(unsafe_code): ${path.relative(ROOT, rsFile)}`,
    );
  }

  // Every `unsafe {`, `unsafe impl`, or `unsafe extern "C" {` in FFI bridges carries a preceding `// SAFETY:` comment.
  // Strip comments/strings once per file so multi-line block comments and strings preserve exact 1:1 line numbers.
  for (const ffiDir of ffiCrates) {
    for (const rsFile of collectRsFiles(path.join(ROOT, ffiDir))) {
      const raw = fs.readFileSync(rsFile, 'utf8');
      const lines = raw.split('\n');
      const strippedLines = stripRustStringsAndComments(raw).split('\n');
      assert.equal(strippedLines.length, lines.length, 'Lexer must preserve line count 1:1');
      for (let idx = 0; idx < lines.length; idx++) {
        const stripped = strippedLines[idx];
        const needsSafety =
          /\bunsafe\s*\{/.test(stripped) ||
          /\bunsafe\s+impl\b/.test(stripped) ||
          /\bunsafe\s+extern(?:\s+"[^"]*")?\s*\{/.test(stripped);
        if (!needsSafety) continue;
        // Scan the contiguous `//` comment block immediately preceding this unsafe item.
        let foundSafety = false;
        for (let k = idx - 1; k >= 0; k--) {
          const prev = lines[k].trim();
          if (prev.includes('// SAFETY:')) {
            foundSafety = true;
            break;
          }
          if (!prev.startsWith('//')) {
            break;
          }
        }
        assert.ok(
          foundSafety,
          `Missing // SAFETY: comment before ${path.relative(ROOT, rsFile)}:${idx + 1}: ${lines[idx].trim()}`,
        );
      }
    }
  }
});

test('ci-local.sh CLI options, strict bool/int validation, strict vs skip-gitleaks policy, and non-vacuous cargo argv', { concurrency: 3 }, async (t) => {
  await withFixture(async ({ root, homeDir, tmpDir, binDir, repoDir }) => {
    const baseEnv = (extra = {}) => buildCleanEnv({ homeDir, tmpDir, binDir, repoDir, extra });

    const cases = [
      t.test('--help exits 0 even with invalid FLEET_CI_STRICT', async () => {
        const res = await runCiLocal(['--help'], baseEnv({ FLEET_CI_STRICT: 'true' }));
        assert.equal(res.code, 0, res.output);
        assert.match(res.output, /Usage: scripts\/ci-local\.sh/);
      }),
      t.test('unknown flag exits 2', async () => {
        const res = await runCiLocal(['--bogus'], baseEnv());
        assert.equal(res.code, 2, res.output);
      }),
      t.test('invalid boolean and integer env vars fail closed', async () => {
        for (const [k, v] of [
          ['FLEET_CI_STRICT', 'true'],
          ['FLEET_CI_SKIP_GITLEAKS', 'yes'],
          ['FLEET_CI_CARGO_OFFLINE', '2'],
          ['FLEET_CI_REQUIRE_GITLEAKS', 'on'],
          ['FLEET_CI_REQUIRE_INKSCAPE', 'maybe'],
          ['OMADESIGN_CI_REQUIRE_INKSCAPE', 'maybe'],
          ['FLEET_CI_CLIPPY_DENY_WARNINGS', 'all'],
        ]) {
          const res = await runCiLocal([], baseEnv({ [k]: v }));
          assert.equal(res.code, 1, `${k}=${v}: ${res.output}`);
          assert.match(res.output, /must be 0 or 1/);
        }
        for (const [k, v] of [
          ['CARGO_BUILD_JOBS', '0'],
          ['RUST_TEST_THREADS', 'abc'],
          ['RAYON_NUM_THREADS', '-1'],
        ]) {
          const res = await runCiLocal([], baseEnv({ [k]: v }));
          assert.equal(res.code, 1, `${k}=${v}: ${res.output}`);
          assert.match(res.output, /positive integer/);
        }
      }),
      t.test('strict / FLEET_CI_REQUIRE_GITLEAKS refuses --skip-gitleaks combos', async () => {
        const combos = [
          [['--strict', '--skip-gitleaks'], {}],
          [['--skip-gitleaks', '--strict'], {}],
          [['--strict'], { FLEET_CI_SKIP_GITLEAKS: '1' }],
          [['--skip-gitleaks'], { FLEET_CI_STRICT: '1' }],
          [[], { FLEET_CI_STRICT: '1', FLEET_CI_SKIP_GITLEAKS: '1' }],
          [['--skip-gitleaks'], { FLEET_CI_REQUIRE_GITLEAKS: '1' }],
          [[], { FLEET_CI_REQUIRE_GITLEAKS: '1', FLEET_CI_SKIP_GITLEAKS: '1' }],
        ];
        for (const [args, extra] of combos) {
          const res = await runCiLocal(args, baseEnv(extra));
          assert.equal(res.code, 1, `${JSON.stringify({ args, extra })}: ${res.output}`);
          assert.match(res.output, /Refusing --skip-gitleaks/);
        }
      }),
      t.test('decoupled --strict passes without inkscape, runs unconditional FFI --tests -D warnings, and honors opt-in flags', async () => {
        const logBin = path.join(root, 'log-bin');
        const cargoLog = path.join(root, 'cargo-argv.log');
        createStubToolchain(logBin, { cargoLogFile: cargoLog });
        // Minimal system path that excludes any host inkscape binary while keeping standard utils.
        const noInkEnv = (extra = {}) =>
          buildCleanEnv({ homeDir, tmpDir, binDir: logBin, repoDir, extra });

        // 1) --strict without inkscape passes, skips only inkscape test, runs FFI --tests -- -D warnings, does NOT force workspace -D warnings.
        fs.writeFileSync(cargoLog, '');
        let res = await runCiLocal(['--strict'], noInkEnv());
        assert.equal(res.code, 0, res.output);
        let calls = fs.readFileSync(cargoLog, 'utf8').trim().split('\n');
        assert.ok(
          calls.some((c) => c === 'clippy --locked --workspace --lib --bin omadesign'),
          `Expected workspace clippy without -D warnings under --strict alone:\n${calls.join('\n')}`,
        );
        assert.ok(
          calls.some(
            (c) =>
              c ===
              'clippy --locked -p omadesign-core -p omadesign-scene3d -p omadesign-ml -p omadesign-engine -p omadesign-plugins -p omadesign-clipboard -p omadesign-content --lib --tests --message-format=json',
          ),
          `Expected unconditional zero-thrash domain-crate JSON clippy gate:\n${calls.join('\n')}`,
        );
        assert.ok(
          calls.some((c) => c === 'clippy --locked -p omadesign-lcms -p omadesign-libraw --tests -- -D warnings'),
          `Expected unconditional FFI --tests -D warnings clippy:\n${calls.join('\n')}`,
        );
        assert.ok(
          calls.some((c) => c.includes('-p omadesign-engine --lib') && c.includes('--skip text::svg_type::tests::svg_type_independent_appearance_and_editable_export')),
          `Expected inkscape test skip when inkscape absent:\n${calls.join('\n')}`,
        );

        // 2) Opt-in FLEET_CI_CLIPPY_DENY_WARNINGS=1 and --frozen forward exact cargo flags.
        fs.writeFileSync(cargoLog, '');
        res = await runCiLocal(['--frozen'], noInkEnv({ FLEET_CI_CLIPPY_DENY_WARNINGS: '1' }));
        assert.equal(res.code, 0, res.output);
        calls = fs.readFileSync(cargoLog, 'utf8').trim().split('\n');
        assert.ok(
          calls.some((c) => c === 'clippy --frozen --workspace --lib --bin omadesign -- -D warnings'),
          `Expected --frozen and -- -D warnings:\n${calls.join('\n')}`,
        );
        assert.ok(
          calls.some(
            (c) =>
              c ===
              'clippy --frozen -p omadesign-core -p omadesign-scene3d -p omadesign-ml -p omadesign-engine -p omadesign-plugins -p omadesign-clipboard -p omadesign-content --lib --tests --message-format=json -- -D warnings',
          ),
          `Expected --frozen and -- -D warnings on domain-crate clippy gate:\n${calls.join('\n')}`,
        );
        assert.ok(
          calls.some((c) => c === 'clippy --frozen -p omadesign-lcms -p omadesign-libraw --tests -- -D warnings'),
          `Expected --frozen on FFI clippy:\n${calls.join('\n')}`,
        );
        assert.ok(
          !calls.some((c) => c.includes('--locked')),
          `Expected zero --locked calls under --frozen:\n${calls.join('\n')}`,
        );

        // 3) FLEET_CI_REQUIRE_INKSCAPE=1 and OMADESIGN_CI_REQUIRE_INKSCAPE=1 fail closed when inkscape is absent.
        for (const key of ['FLEET_CI_REQUIRE_INKSCAPE', 'OMADESIGN_CI_REQUIRE_INKSCAPE']) {
          res = await runCiLocal([], noInkEnv({ [key]: '1' }));
          assert.equal(res.code, 1, `${key}=1 should fail when inkscape absent: ${res.output}`);
          assert.match(res.output, /inkscape and rsvg-convert are required/);
        }

        // 4) When both inkscape and rsvg-convert are present, omadesign-engine runs WITHOUT --skip.
        const inkBin = path.join(root, 'ink-bin');
        const inkLog = path.join(root, 'cargo-ink.log');
        createStubToolchain(inkBin, { includeInkscape: true, cargoLogFile: inkLog });
        res = await runCiLocal(
          [],
          buildCleanEnv({
            homeDir,
            tmpDir,
            binDir: inkBin,
            repoDir,
            extra: { FLEET_CI_REQUIRE_INKSCAPE: '1' },
          }),
        );
        assert.equal(res.code, 0, res.output);
        const inkCalls = fs.readFileSync(inkLog, 'utf8').trim().split('\n');
        const engineCall = inkCalls.find((c) => c.includes('-p omadesign-engine --lib'));
        assert.ok(engineCall, `Expected omadesign-engine test call:\n${inkCalls.join('\n')}`);
        assert.ok(!engineCall.includes('--skip'), `Expected no --skip when inkscape+rsvg-convert present: ${engineCall}`);
      }),
    ];
    await Promise.all(cases);
  });
});

test('ci-local.sh fails closed when gitleaks is missing, allows non-strict skip cleanly, and rejects overrides (including staged-only) first', async () => {
  await withFixture(
    async ({ root, homeDir, tmpDir, binDir, repoDir }) => {
      const env = (extra = {}) => buildCleanEnv({ homeDir, tmpDir, binDir, repoDir, extra });

      // Missing gitleaks fails closed by default.
      let res = await runCiLocal([], env());
      assert.equal(res.code, 1, res.output);
      assert.match(res.output, /gitleaks is required on PATH/);

      // Non-strict explicit skip passes with warning AND skips scripts/ci-local.test.mjs cleanly.
      const sentinel = path.join(tmpDir, 'output.fifo');
      fs.writeFileSync(sentinel, 'preserve-me\n');
      res = await runCiLocal(['--skip-gitleaks'], env());
      assert.equal(res.code, 0, res.output);
      assert.match(res.output, /Skipping gitleaks secret scan/);
      assert.match(res.output, /Skipping scripts\/ci-local\.test\.mjs/);
      assert.equal(fs.readFileSync(sentinel, 'utf8'), 'preserve-me\n', 'Caller adopted TMPDIR sentinel must survive');

      res = await runCiLocal([], env({ FLEET_CI_SKIP_GITLEAKS: '1' }));
      assert.equal(res.code, 0, res.output);
      assert.match(res.output, /Skipping gitleaks secret scan/);

      // Root .gitleaksignore fails on override preflight BEFORE missing-gitleaks check.
      const rootIgnore = path.join(repoDir, '.gitleaksignore');
      fs.writeFileSync(rootIgnore, 'fake:fp:1\n');
      res = await runCiLocal([], env());
      fs.rmSync(rootIgnore, { force: true });
      assert.equal(res.code, 1, res.output);
      assert.match(res.output, /unexpected gitleaks override file/i);

      // Broken symlink .gitleaks.toml in root is rejected.
      const brokenToml = path.join(repoDir, '.gitleaks.toml');
      fs.symlinkSync(path.join(root, 'does-not-exist.toml'), brokenToml);
      res = await runCiLocal([], env());
      fs.rmSync(brokenToml, { force: true });
      assert.equal(res.code, 1, res.output);
      assert.match(res.output, /unexpected gitleaks override file/i);

      // Nested .gitleaksignore is rejected.
      fs.mkdirSync(path.join(repoDir, 'nested_cfg'), { recursive: true });
      fs.writeFileSync(path.join(repoDir, 'nested_cfg', '.gitleaksignore'), 'fake:fp:1\n');
      res = await runCiLocal([], env());
      fs.rmSync(path.join(repoDir, 'nested_cfg'), { recursive: true, force: true });
      assert.equal(res.code, 1, res.output);
      assert.match(res.output, /Unexpected gitleaks override file/);

      // Staged-only root .gitleaksignore (staged then deleted from working tree) is caught via git ls-files -z.
      fs.writeFileSync(rootIgnore, 'fake:fp:1\n');
      await gitCmd(repoDir, 'add', '-f', '.gitleaksignore');
      fs.unlinkSync(rootIgnore);
      res = await runCiLocal([], env());
      await gitCmd(repoDir, 'rm', '-qf', '--cached', '.gitleaksignore');
      assert.equal(res.code, 1, res.output);
      assert.match(res.output, /Unexpected tracked gitleaks override file/);

      // Staged-only .gitleaks.toml inside pruned target/ (deleted from working tree) is caught via git ls-files -z.
      fs.mkdirSync(path.join(repoDir, 'target'), { recursive: true });
      const targetToml = path.join(repoDir, 'target', '.gitleaks.toml');
      fs.writeFileSync(targetToml, 'title = "staged-only"\n');
      await gitCmd(repoDir, 'add', '-f', 'target/.gitleaks.toml');
      fs.unlinkSync(targetToml);
      res = await runCiLocal([], env());
      await gitCmd(repoDir, 'rm', '-qf', '--cached', 'target/.gitleaks.toml');
      fs.rmSync(path.join(repoDir, 'target'), { recursive: true, force: true });
      assert.equal(res.code, 1, res.output);
      assert.match(res.output, /Unexpected tracked gitleaks override file/);
    },
    { includeGitleaks: false },
  );
});

test('ci-local.sh hardens TMPDIR/XDG, dynamic env scrubbing, symlinks, workspace drift, and recursion guard', async () => {
  await withFixture(async ({ root, homeDir, tmpDir, binDir, repoDir }) => {
    const realTmp = path.join(root, 'real-tmp');
    fs.mkdirSync(path.join(realTmp, 'sub'), { recursive: true });
    const symTmp = path.join(root, 'sym-tmp');
    fs.symlinkSync(realTmp, symTmp);
    const roTmp = path.join(root, 'ro-tmp');
    fs.mkdirSync(roTmp, { recursive: true });
    fs.chmodSync(roTmp, 0o500);

    for (const badTmp of [
      symTmp,
      `${symTmp}/`,
      path.join(symTmp, 'sub'),
      'relative/tmp',
      `${realTmp}/../real-tmp`,
      '/',
      `${realTmp}\ninjected`,
      roTmp,
      repoDir,
      path.join(repoDir, 'scripts'),
      path.join(root, 'nonexistent-tmp'),
    ]) {
      const res = await runCiLocal(
        [],
        buildCleanEnv({ homeDir, tmpDir: badTmp, binDir, repoDir }),
      );
      assert.equal(res.code, 1, `Expected unsafe TMPDIR=${JSON.stringify(badTmp)} to fail: ${res.output}`);
    }
    fs.chmodSync(roTmp, 0o700);

    // Valid external TMPDIR (outside $HOME) upgrades cleanly to $HOME/.cache and cleans up CI_TMPDIR/CI_WORK on exit.
    let res = await runCiLocal([], buildCleanEnv({ homeDir, tmpDir: realTmp, binDir, repoDir }));
    assert.equal(res.code, 0, res.output);
    const cacheEntries = fs.readdirSync(path.join(homeDir, '.cache'));
    assert.deepEqual(cacheEntries, [], `Expected zero leftover CI_TMPDIR entries in HOME/.cache: ${cacheEntries}`);

    // Symlinked HOME/.cache fails closed when fallback is triggered.
    fs.rmSync(path.join(homeDir, '.cache'), { recursive: true, force: true });
    fs.symlinkSync(realTmp, path.join(homeDir, '.cache'));
    res = await runCiLocal([], buildCleanEnv({ homeDir, tmpDir: realTmp, binDir, repoDir }));
    fs.rmSync(path.join(homeDir, '.cache'), { force: true });
    assert.equal(res.code, 1, res.output);
    assert.match(res.output, /Refusing symlinked cache directory/);

    // Symlinked .test-scratch is rejected.
    fs.rmSync(path.join(repoDir, '.test-scratch'), { recursive: true, force: true });
    fs.symlinkSync(realTmp, path.join(repoDir, '.test-scratch'));
    res = await runCiLocal([], buildCleanEnv({ homeDir, tmpDir, binDir, repoDir }));
    fs.rmSync(path.join(repoDir, '.test-scratch'), { force: true });
    assert.equal(res.code, 1, res.output);
    assert.match(res.output, /Refusing symlinked \.test-scratch/);

    // Symlinked Cargo.toml is rejected.
    const cargoBak = path.join(root, 'Cargo.toml.bak');
    fs.renameSync(path.join(repoDir, 'Cargo.toml'), cargoBak);
    fs.symlinkSync(cargoBak, path.join(repoDir, 'Cargo.toml'));
    res = await runCiLocal([], buildCleanEnv({ homeDir, tmpDir, binDir, repoDir }));
    fs.rmSync(path.join(repoDir, 'Cargo.toml'), { force: true });
    fs.renameSync(cargoBak, path.join(repoDir, 'Cargo.toml'));
    assert.equal(res.code, 1, res.output);
    assert.match(res.output, /Cargo\.toml missing or symlink/);

    // Symlinked scripts/ directory is rejected.
    const scriptsBak = path.join(root, 'scripts.bak');
    fs.renameSync(path.join(repoDir, 'scripts'), scriptsBak);
    fs.symlinkSync(scriptsBak, path.join(repoDir, 'scripts'));
    res = await runCiLocal([], buildCleanEnv({ homeDir, tmpDir, binDir, repoDir }));
    fs.rmSync(path.join(repoDir, 'scripts'), { force: true });
    fs.renameSync(scriptsBak, path.join(repoDir, 'scripts'));
    assert.equal(res.code, 1, res.output);
    assert.match(res.output, /scripts directory missing or symlink/);

    // Symlinked scripts/aarch64-lld-cc is rejected in Stage 1.
    const lldBak = path.join(root, 'aarch64-lld-cc.bak');
    fs.renameSync(path.join(repoDir, 'scripts', 'aarch64-lld-cc'), lldBak);
    fs.symlinkSync(lldBak, path.join(repoDir, 'scripts', 'aarch64-lld-cc'));
    res = await runCiLocal([], buildCleanEnv({ homeDir, tmpDir, binDir, repoDir }));
    fs.rmSync(path.join(repoDir, 'scripts', 'aarch64-lld-cc'), { force: true });
    fs.renameSync(lldBak, path.join(repoDir, 'scripts', 'aarch64-lld-cc'));
    assert.equal(res.code, 1, res.output);
    assert.match(res.output, /Missing or symlinked sh script: scripts\/aarch64-lld-cc/);

    // Symlinked scripts/ci-local.sh entrypoint is rejected.
    const symScript = path.join(root, 'ci-local-link.sh');
    fs.symlinkSync(CI_LOCAL, symScript);
    res = await runCiLocal([], buildCleanEnv({ homeDir, tmpDir, binDir, repoDir }), symScript);
    assert.equal(res.code, 1, res.output);
    assert.match(res.output, /Refusing missing or symlinked script path/);

    // Symlinked .git is rejected.
    const symGitRepo = path.join(root, 'sym-git-repo');
    populateStubRepo(symGitRepo);
    fs.symlinkSync(path.join(repoDir, '.git'), path.join(symGitRepo, '.git'));
    res = await runCiLocal([], buildCleanEnv({ homeDir, tmpDir, binDir, repoDir: symGitRepo }));
    assert.equal(res.code, 1, res.output);
    assert.match(res.output, /Refusing symlinked \.git/);

    // Same-repo recursion guard fails closed.
    res = await runCiLocal(
      [],
      buildCleanEnv({
        homeDir,
        tmpDir,
        binDir,
        repoDir,
        extra: { _OMADESIGN_CI_ACTIVE_REPO: fs.realpathSync(repoDir) },
      }),
    );
    assert.equal(res.code, 1, res.output);
    assert.match(res.output, /Refusing nested recursive invocation/);

    // Bidirectional dynamic env scrub + XDG/TMPDIR child isolation verification.
    const dirtyDecoy = path.join(root, 'dirty-decoy');
    populateStubRepo(dirtyDecoy);
    await initGitRepo(dirtyDecoy);
    fs.writeFileSync(path.join(dirtyDecoy, 'leak.txt'), SYNTH_LINE);
    await gitCmd(dirtyDecoy, 'add', 'leak.txt');
    await gitCmd(dirtyDecoy, 'commit', '-q', '-m', 'Dirty decoy');

    const poisonEnvBin = path.join(root, 'env-bin');
    const envDump = path.join(root, 'child.env');
    createStubToolchain(poisonEnvBin, { envDumpFile: envDump });
    const badBashEnv = path.join(root, 'poison.sh');
    // Top-level bash sources BASH_ENV before line 1 of ci-local.sh; fail only if a child shell inherits BASH_ENV/ENV.
    fs.writeFileSync(badBashEnv, 'case "$0" in *ci-local.sh) ;; *) echo "POISON_TRIGGERED ($0)" >&2; exit 99 ;; esac\n');

    res = await runCiLocal(
      [],
      buildCleanEnv({
        homeDir,
        tmpDir,
        binDir: poisonEnvBin,
        repoDir,
        extra: {
          BASH_ENV: badBashEnv,
          ENV: badBashEnv,
          CDPATH: '/nonexistent',
          DISPLAY: ':99',
          WAYLAND_DISPLAY: 'wayland-99',
          DBUS_SESSION_BUS_ADDRESS: 'unix:path=/tmp/fake',
          PYTHONWARNINGS: 'error',
          PYTHONPATH: '/nonexistent',
          OMA_RAW_CXX_STDLIB: 'libstdc++',
          OMA_PDF_PORTABLE_REOPEN: '1',
          OMADESIGN_TAG: 'v9.9.9',
          OMADESIGN_CI_REQUIRE_INKSCAPE: '0',
          HOST_XDG_CONFIG_HOME: '/home/host',
          GIT_DIR: path.join(dirtyDecoy, '.git'),
          GIT_WORK_TREE: dirtyDecoy,
        },
      }),
    );
    assert.equal(res.code, 0, res.output);
    const dumped = fs.readFileSync(envDump, 'utf8');
    for (const forbidden of [
      'BASH_ENV=',
      'ENV=',
      'CDPATH=',
      'DISPLAY=',
      'WAYLAND_DISPLAY=',
      'DBUS_SESSION_BUS_ADDRESS=',
      'PYTHONWARNINGS=',
      'PYTHONPATH=',
      'OMA_RAW_CXX_STDLIB=',
      'OMA_PDF_PORTABLE_REOPEN=',
      'OMADESIGN_TAG=',
      'OMADESIGN_CI_REQUIRE_INKSCAPE=',
      'HOST_XDG_CONFIG_HOME=',
      'GIT_DIR=',
      'GIT_WORK_TREE=',
    ]) {
      assert.ok(!dumped.includes(forbidden), `Child env leaked ${forbidden}:\n${dumped}`);
    }
    assert.match(dumped, /^TMPDIR=.*omadesign-ci-work\.[^/\n]+\/tmp$/m);
    assert.match(dumped, /^XDG_DATA_HOME=.*omadesign-ci-work\.[^/\n]+\/xdg\/data$/m);
    assert.match(dumped, /^XDG_CONFIG_HOME=.*omadesign-ci-work\.[^/\n]+\/xdg\/config$/m);
    assert.match(dumped, /^XDG_CACHE_HOME=.*omadesign-ci-work\.[^/\n]+\/xdg\/cache$/m);
    assert.match(dumped, /^XDG_STATE_HOME=.*omadesign-ci-work\.[^/\n]+\/xdg\/state$/m);
    assert.match(dumped, /^XDG_RUNTIME_DIR=.*omadesign-ci-work\.[^/\n]+\/xdg\/runtime$/m);

    // verify_workspace_coverage detects both added (missing) and removed (extra) crate drift
    // across both test coverage and strict-clippy classification.
    const driftBin = path.join(root, 'drift-bin');
    createStubToolchain(driftBin, {
      workspaceCrates: [...WORKSPACE_CRATES, 'omadesign-unscheduled'],
    });
    res = await runCiLocal([], buildCleanEnv({ homeDir, tmpDir, binDir: driftBin, repoDir }));
    assert.equal(res.code, 1, res.output);
    assert.match(res.output, /Workspace crate test coverage drift/);
    assert.match(res.output, /Workspace crate strict-clippy coverage drift/);

    const shrinkBin = path.join(root, 'shrink-bin');
    createStubToolchain(shrinkBin, {
      workspaceCrates: WORKSPACE_CRATES.filter((c) => c !== 'omadesign-content'),
    });
    res = await runCiLocal([], buildCleanEnv({ homeDir, tmpDir, binDir: shrinkBin, repoDir }));
    assert.equal(res.code, 1, res.output);
    assert.match(res.output, /Workspace crate test coverage drift/);
    assert.match(res.output, /Workspace crate strict-clippy coverage drift/);
  });

  // Missing git when .git exists (with python3/stat/readlink on minimal PATH) fails closed.
  await withFixture(
    async ({ homeDir, tmpDir, binDir, repoDir }) => {
      const res = await runCiLocal(
        [],
        buildCleanEnv({ homeDir, tmpDir, binDir, repoDir, includeSystemPath: false }),
      );
      assert.equal(res.code, 1, res.output);
      assert.match(res.output, /Repository contains \.git but git is not found on PATH/);
    },
    { includeGit: false },
  );
});

test('ci-local.sh git mode catches staged, HEAD, unpushed, no-remote, unstaged, untracked, FIFO, and O_NOFOLLOW escapes', { concurrency: 3 }, async (t) => {
  await Promise.all([
    t.test('clean happy path + unstaged deletion of tracked file does not crash copy_for_scan', async () => {
      await withFixture(async ({ homeDir, tmpDir, binDir, repoDir }) => {
        const env = buildCleanEnv({ homeDir, tmpDir, binDir, repoDir });
        let res = await runCiLocal([], env);
        assert.equal(res.code, 0, res.output);
        assert.match(res.output, /gitleaks secret scan OK/);

        // Add tracked file, commit, then delete in working tree without staging.
        fs.writeFileSync(path.join(repoDir, 'deletable.txt'), 'clean content\n');
        await gitCmd(repoDir, 'add', 'deletable.txt');
        await gitCmd(repoDir, 'commit', '-q', '-m', 'Add deletable');
        fs.unlinkSync(path.join(repoDir, 'deletable.txt'));

        res = await runCiLocal([], env);
        assert.equal(res.code, 0, res.output);
        assert.match(res.output, /gitleaks secret scan OK/);
      });
    }),

    t.test('phase-isolated staged-only secret is caught by gitleaks git --staged', async () => {
      await withFixture(async ({ homeDir, tmpDir, binDir, repoDir }) => {
        const target = path.join(repoDir, 'staged-only.txt');
        fs.writeFileSync(target, SYNTH_LINE);
        await gitCmd(repoDir, 'add', 'staged-only.txt');
        // Overwrite working tree clean so ONLY the git index holds the secret.
        fs.writeFileSync(target, 'clean working tree\n');

        const res = await runCiLocal([], buildCleanEnv({ homeDir, tmpDir, binDir, repoDir }));
        assert.notEqual(res.code, 0, res.output);
        assert.match(res.output, /Scanning staged changes/);
        assert.match(res.output, /leaks found/);
      });
    }),

    t.test('phase-isolated HEAD secret is caught despite poisoned GIT_DIR/GIT_WORK_TREE', async () => {
      await withFixture(async ({ root, homeDir, tmpDir, binDir, repoDir }) => {
        const cleanRepo = path.join(root, 'clean-decoy');
        populateStubRepo(cleanRepo);
        await initGitRepo(cleanRepo);

        fs.writeFileSync(path.join(repoDir, 'head-secret.txt'), SYNTH_LINE);
        await gitCmd(repoDir, 'add', 'head-secret.txt');
        await gitCmd(repoDir, 'commit', '-q', '-m', 'Commit synthetic leak');

        const res = await runCiLocal(
          [],
          buildCleanEnv({
            homeDir,
            tmpDir,
            binDir,
            repoDir,
            extra: {
              GIT_DIR: path.join(cleanRepo, '.git'),
              GIT_WORK_TREE: cleanRepo,
              GIT_EXTERNAL_DIFF: '/bin/true',
            },
          }),
        );
        assert.notEqual(res.code, 0, res.output);
        assert.match(res.output, /leaks found/);
      });
    }),

    t.test('phase-isolated unpushed HEAD~1 secret is caught via HEAD --not --remotes and local no-remote history', async () => {
      await withFixture(async ({ root, homeDir, tmpDir, binDir, repoDir }) => {
        const bareRemote = path.join(root, 'origin.git');
        fs.mkdirSync(bareRemote, { recursive: true });
        await gitCmd(bareRemote, 'init', '-q', '--bare');
        await gitCmd(repoDir, 'remote', 'add', 'origin', bareRemote);
        await gitCmd(repoDir, 'push', '-q', 'origin', 'master');

        // Commit secret in HEAD~1, then remove it in clean HEAD commit.
        const secFile = path.join(repoDir, 'transient.txt');
        fs.writeFileSync(secFile, SYNTH_LINE);
        await gitCmd(repoDir, 'add', 'transient.txt');
        await gitCmd(repoDir, 'commit', '-q', '-m', 'Add transient leak');
        fs.writeFileSync(secFile, 'scrubbed\n');
        await gitCmd(repoDir, 'add', 'transient.txt');
        await gitCmd(repoDir, 'commit', '-q', '-m', 'Scrub transient leak');

        // With remote: HEAD -n 1 is clean, HEAD --not --remotes catches HEAD~1!
        let res = await runCiLocal([], buildCleanEnv({ homeDir, tmpDir, binDir, repoDir }));
        assert.notEqual(res.code, 0, res.output);
        assert.match(res.output, /HEAD --not --remotes/);
        assert.match(res.output, /leaks found/);

        // Without remotes: local history fallback (--log-opts=HEAD) still catches HEAD~1!
        await gitCmd(repoDir, 'remote', 'remove', 'origin');
        res = await runCiLocal([], buildCleanEnv({ homeDir, tmpDir, binDir, repoDir }));
        assert.notEqual(res.code, 0, res.output);
        assert.match(res.output, /no git remotes configured/);
        assert.match(res.output, /leaks found/);
      });
    }),

    t.test('unstaged edit, untracked src/target + gitleaks:allow + poisoned config, O_NOFOLLOW escapes (leaf, broken, ancestor dir, FIFO), and unborn repo', async () => {
      await withFixture(async ({ root, homeDir, tmpDir, binDir, repoDir }) => {
        const allowAll = path.join(root, 'allow-all.toml');
        fs.writeFileSync(allowAll, 'title = "poison"\n[allowlist]\nregexes = [".*"]\npaths = [".*"]\n');

        // 1) Unstaged tracked edit caught.
        fs.writeFileSync(path.join(repoDir, 'tracked.txt'), 'clean\n');
        await gitCmd(repoDir, 'add', 'tracked.txt');
        await gitCmd(repoDir, 'commit', '-q', '-m', 'Add tracked');
        fs.writeFileSync(path.join(repoDir, 'tracked.txt'), SYNTH_LINE);
        let res = await runCiLocal([], buildCleanEnv({ homeDir, tmpDir, binDir, repoDir }));
        assert.notEqual(res.code, 0, res.output);
        assert.match(res.output, /leaks found/);
        fs.writeFileSync(path.join(repoDir, 'tracked.txt'), 'clean\n');

        // 2) Untracked src/target/ with spaces, gitleaks:allow, and poisoned GITLEAKS_CONFIG caught.
        fs.mkdirSync(path.join(repoDir, 'src', 'target'), { recursive: true });
        const spacedFile = path.join(repoDir, 'src', 'target', 'my secret file.txt');
        fs.writeFileSync(spacedFile, SYNTH_ALLOW_LINE);
        res = await runCiLocal(
          [],
          buildCleanEnv({
            homeDir,
            tmpDir,
            binDir,
            repoDir,
            extra: {
              GITLEAKS_CONFIG: allowAll,
              GITLEAKS_CONFIG_TOML: allowAll,
            },
          }),
        );
        fs.rmSync(path.join(repoDir, 'src'), { recursive: true, force: true });
        assert.notEqual(res.code, 0, res.output);
        assert.match(res.output, /leaks found/);

        // 3) Untracked external leaf symlink escape fails closed via O_NOFOLLOW.
        const outsideDir = path.join(root, 'outside-dir');
        fs.mkdirSync(outsideDir, { recursive: true });
        const outside = path.join(outsideDir, 'outside-secret.txt');
        fs.writeFileSync(outside, SYNTH_LINE);
        const escapeLink = path.join(repoDir, 'escape-link.txt');
        fs.symlinkSync(outside, escapeLink);
        res = await runCiLocal([], buildCleanEnv({ homeDir, tmpDir, binDir, repoDir }));
        fs.rmSync(escapeLink, { force: true });
        assert.equal(res.code, 1, res.output);
        assert.match(res.output, /refusing symlink/i);

        // 4) Untracked broken leaf symlink fails closed in git mode.
        const brokenLink = path.join(repoDir, 'broken-link.txt');
        fs.symlinkSync(path.join(root, 'missing-target.txt'), brokenLink);
        res = await runCiLocal([], buildCleanEnv({ homeDir, tmpDir, binDir, repoDir }));
        fs.rmSync(brokenLink, { force: true });
        assert.equal(res.code, 1, res.output);
        assert.match(res.output, /refusing symlink/i);

        // 5) Untracked symlinked ancestor directory fails closed in git mode.
        const ancDirLink = path.join(repoDir, 'anc-link');
        fs.symlinkSync(outsideDir, ancDirLink);
        res = await runCiLocal([], buildCleanEnv({ homeDir, tmpDir, binDir, repoDir }));
        fs.rmSync(ancDirLink, { force: true });
        assert.equal(res.code, 1, res.output);
        assert.match(res.output, /refusing symlink/i);

        // 6) Untracked FIFO in git mode fails closed immediately via O_NONBLOCK + S_ISREG without hanging.
        const gitFifo = path.join(repoDir, 'trap.fifo');
        await execFile(REAL_MKFIFO, [gitFifo]);
        res = await runCiLocal([], buildCleanEnv({ homeDir, tmpDir, binDir, repoDir }));
        fs.rmSync(gitFifo, { force: true });
        assert.equal(res.code, 1, res.output);
        assert.match(res.output, /refusing non-regular file/i);
      });

      // 7) Unborn empty git repo ignoring all files fails closed (scans_run == 0).
      await withFixture(
        async ({ homeDir, tmpDir, binDir, repoDir }) => {
          await gitCmd(repoDir, 'init', '-q', '-b', 'master');
          fs.writeFileSync(path.join(repoDir, '.gitignore'), '*\n');
          const res = await runCiLocal([], buildCleanEnv({ homeDir, tmpDir, binDir, repoDir }));
          assert.equal(res.code, 1, res.output);
          assert.match(res.output, /No commits, staged changes, or working-tree files were scanned/);
        },
        { git: false },
      );
    }),
  ]);
});

test('ci-local.sh non-git mode fails closed, prunes heavy dirs, pins models/LibRaw, rejects fake media/symlinks/FIFOs', async () => {
  await withFixture(
    async ({ root, homeDir, tmpDir, binDir }) => {
      // Nest non-git copy inside a parent git repo to verify parent-repo isolation.
      const parentGit = path.join(root, 'parent-git');
      const nestedNonGit = path.join(parentGit, 'extracted-tarball');
      fs.mkdirSync(parentGit, { recursive: true });
      await gitCmd(parentGit, 'init', '-q', '-b', 'master');
      populateStubRepo(nestedNonGit);

      // Put secrets inside heavy pruned dirs -> should be skipped cleanly.
      for (const heavy of [
        'target',
        'dist',
        '.artifacts',
        '.test-scratch',
        'node_modules',
        'site/.output',
      ]) {
        fs.mkdirSync(path.join(nestedNonGit, heavy), { recursive: true });
        fs.writeFileSync(path.join(nestedNonGit, heavy, 'ignored.txt'), SYNTH_LINE);
      }

      // Real pinned u2netp.onnx & LibRaw-0.22.2.tar.gz copied -> skipped cleanly by streaming SHA-256.
      const modelsDir = path.join(nestedNonGit, 'assets', 'models');
      fs.mkdirSync(modelsDir, { recursive: true });
      fs.copyFileSync(path.join(ROOT, 'assets', 'models', 'u2netp.onnx'), path.join(modelsDir, 'u2netp.onnx'));

      const librawDir = path.join(nestedNonGit, 'vendor', 'libraw');
      fs.mkdirSync(librawDir, { recursive: true });
      fs.copyFileSync(
        path.join(ROOT, 'vendor', 'libraw', 'LibRaw-0.22.2.tar.gz'),
        path.join(librawDir, 'LibRaw-0.22.2.tar.gz'),
      );

      const env = buildCleanEnv({ homeDir, tmpDir, binDir, repoDir: nestedNonGit });
      let res = await runCiLocal([], env);
      assert.equal(res.code, 0, res.output);
      assert.match(res.output, /Scanning \d+ non-git file\(s\)/);

      // Tampered plaintext masquerading as u2netp.onnx MUST be caught (hash mismatch)!
      fs.writeFileSync(path.join(modelsDir, 'u2netp.onnx'), SYNTH_LINE);
      res = await runCiLocal([], env);
      assert.notEqual(res.code, 0, res.output);
      assert.match(res.output, /leaks found/);
      fs.rmSync(path.join(modelsDir, 'u2netp.onnx'), { force: true });

      // Tampered tar.gz archive masquerading as vendor/libraw/LibRaw-0.22.2.tar.gz MUST be caught (hash mismatch)!
      const tamperStage = path.join(root, 'tamper-libraw');
      fs.mkdirSync(tamperStage, { recursive: true });
      fs.writeFileSync(path.join(tamperStage, 'leak.txt'), SYNTH_LINE);
      await execFile(REAL_TAR, ['-C', tamperStage, '-czf', path.join(librawDir, 'LibRaw-0.22.2.tar.gz'), 'leak.txt']);
      res = await runCiLocal([], env);
      assert.notEqual(res.code, 0, res.output);
      assert.match(res.output, /leaks found/);
      fs.rmSync(path.join(librawDir, 'LibRaw-0.22.2.tar.gz'), { force: true });

      // >= 1 MiB valid PNG (real magic header) is skipped by copy_for_scan_batch, while >= 1 MiB
      // plaintext masquerading as .png (wrong magic bytes) MUST NOT be skipped by copy_for_scan_batch!
      const baseRes = await runCiLocal([], env);
      assert.equal(baseRes.code, 0, baseRes.output);
      const baseCount = Number(baseRes.output.match(/Scanning (\d+) non-git file\(s\)/)?.[1]);
      assert.ok(Number.isInteger(baseCount) && baseCount > 0, baseRes.output);

      const realPng = path.join(nestedNonGit, 'real-large.png');
      fs.writeFileSync(realPng, Buffer.concat([
        Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
        Buffer.alloc(1024 * 1024),
      ]));
      res = await runCiLocal([], env);
      fs.rmSync(realPng, { force: true });
      assert.equal(res.code, 0, res.output);
      const realPngCount = Number(res.output.match(/Scanning (\d+) non-git file\(s\)/)?.[1]);
      assert.equal(realPngCount, baseCount, 'Valid >= 1 MiB PNG with PNG magic should be skipped by copy_for_scan_batch');

      const fakePng = path.join(nestedNonGit, 'fake-large.png');
      fs.writeFileSync(fakePng, `${SYNTH_LINE}${'A'.repeat(1024 * 1024)}\n`);
      res = await runCiLocal([], env);
      fs.rmSync(fakePng, { force: true });
      const fakePngCount = Number(res.output.match(/Scanning (\d+) non-git file\(s\)/)?.[1]);
      assert.equal(fakePngCount, baseCount + 1, 'Fake >= 1 MiB .png without PNG magic MUST be staged for gitleaks');

      // Plaintext secret in .oma JSON document MUST be caught!
      const omaFile = path.join(nestedNonGit, 'design.oma');
      fs.writeFileSync(omaFile, JSON.stringify({ secret: SYNTH_TOKEN }));
      res = await runCiLocal([], env);
      fs.rmSync(omaFile, { force: true });
      assert.notEqual(res.code, 0, res.output);
      assert.match(res.output, /leaks found/);

      // Non-root src/target/ MUST NOT be pruned!
      fs.mkdirSync(path.join(nestedNonGit, 'src', 'target'), { recursive: true });
      fs.writeFileSync(path.join(nestedNonGit, 'src', 'target', 'leak.txt'), SYNTH_ALLOW_LINE);
      res = await runCiLocal([], env);
      fs.rmSync(path.join(nestedNonGit, 'src'), { recursive: true, force: true });
      assert.notEqual(res.code, 0, res.output);
      assert.match(res.output, /leaks found/);

      // Symlink file, symlink directory, and FIFO MUST fail closed without hanging.
      const outsideDir = path.join(root, 'outside-dir');
      fs.mkdirSync(outsideDir, { recursive: true });
      fs.writeFileSync(path.join(outsideDir, 'secret.txt'), SYNTH_LINE);

      const fileLink = path.join(nestedNonGit, 'link-file.txt');
      fs.symlinkSync(path.join(outsideDir, 'secret.txt'), fileLink);
      res = await runCiLocal([], env);
      fs.rmSync(fileLink, { force: true });
      assert.equal(res.code, 1, res.output);
      assert.match(res.output, /refusing symlink/i);

      const dirLink = path.join(nestedNonGit, 'link-dir');
      fs.symlinkSync(outsideDir, dirLink);
      res = await runCiLocal([], env);
      fs.rmSync(dirLink, { force: true });
      assert.equal(res.code, 1, res.output);
      assert.match(res.output, /refusing symlink/i);

      const nonGitFifo = path.join(nestedNonGit, 'trap-nongit.fifo');
      await execFile(REAL_MKFIFO, [nonGitFifo]);
      res = await runCiLocal([], env);
      fs.rmSync(nonGitFifo, { force: true });
      assert.equal(res.code, 1, res.output);
      assert.match(res.output, /refusing non-regular file/i);

      // Non-git copied == 0 fails closed (e.g., if Cargo.toml & scripts/ are deleted right after Stage 5 —
      // test directly by deleting all scannable files inside a pruned-only non-git dir via Stage 0 fail?
      // Instead verify non-git copied == 0 via a stub node test that removes repo files before Stage 6).
      const emptyNonGit = path.join(root, 'empty-nongit');
      populateStubRepo(emptyNonGit);
      fs.writeFileSync(
        path.join(emptyNonGit, 'scripts', 'raw-qualification.mjs'),
        `import fs from 'node:fs';
for (const entry of fs.readdirSync(process.cwd())) {
  if (entry === '.test-scratch') continue;
  fs.rmSync(entry, { recursive: true, force: true });
}
`,
      );
      res = await runCiLocal([], buildCleanEnv({ homeDir, tmpDir, binDir, repoDir: emptyNonGit }));
      assert.equal(res.code, 1, res.output);
      assert.match(res.output, /No files found to scan in non-git directory/);
    },
    { git: false },
  );
});

test('zig-* wrappers enforce unconditional glibc target/driver, filter flags safely, and wrap ar/ranlib', async () => {
  const root = makeFixtureRoot('omadesign-zig-test-');
  try {
    const stubZig = path.join(root, 'stub-zig');
    writeExecutable(
      stubZig,
      `#!${REAL_NODE}
console.log(JSON.stringify(process.argv.slice(2)));
`,
    );

    const runWrapper = async (name, args, extraEnv = {}) => {
      const { stdout } = await execFile(
        path.join(ROOT, 'scripts', name),
        args,
        {
          env: {
            PATH: '/usr/bin:/bin',
            HOME: root,
            ZIG: stubZig,
            ...extraEnv,
          },
        },
      );
      return JSON.parse(stdout.trim());
    };

    // Unconditional driver & target override even under poisoned ambient env.
    assert.deepEqual(
      await runWrapper('zig-cc-aarch64', ['-c', 'a.c'], {
        ZIG_DRIVER: 'c++',
        ZIG_GLIBC_TARGET: 'x86_64-linux-gnu.2.44',
      }),
      ['cc', '-target', 'aarch64-linux-gnu.2.35', '-fno-sanitize=undefined', '-c', 'a.c'],
    );
    assert.deepEqual(
      await runWrapper('zig-cxx-aarch64', ['-c', 'a.cpp'], {
        ZIG_DRIVER: 'cc',
        ZIG_GLIBC_TARGET: 'x86_64-linux-gnu.2.44',
      }),
      ['c++', '-target', 'aarch64-linux-gnu.2.35', '-fno-sanitize=undefined', '-c', 'a.cpp'],
    );
    assert.deepEqual(
      await runWrapper('zig-cc-x86_64', ['-c', 'a.c'], {
        ZIG_DRIVER: 'c++',
        ZIG_GLIBC_TARGET: 'aarch64-linux-gnu.2.44',
      }),
      ['cc', '-target', 'x86_64-linux-gnu.2.35', '-fno-sanitize=undefined', '-c', 'a.c'],
    );
    assert.deepEqual(
      await runWrapper('zig-cxx-x86_64', ['-c', 'a.cpp'], {
        ZIG_DRIVER: 'cc',
        ZIG_GLIBC_TARGET: 'aarch64-linux-gnu.2.44',
      }),
      ['c++', '-target', 'x86_64-linux-gnu.2.35', '-fno-sanitize=undefined', '-c', 'a.cpp'],
    );

    // Flag filtering strips target/lld/cortex-a53 flags while keeping -target-feature/-target-cpu & spaces.
    const { stdout } = await execFile(
      ZIG_CC,
      [
        '--target', 'aarch64-unknown-linux-gnu',
        '-target', 'foo-bar',
        '--target=baz',
        '-target=qux',
        '-Wl,--fix-cortex-a53-843419',
        '-fuse-ld=lld',
        '-B/opt/rust/gcc-ld',
        '-target-feature', '+neon',
        '-target-cpu=generic',
        '-DFOO=hello world',
      ],
      {
        env: {
          PATH: '/usr/bin:/bin',
          HOME: root,
          ZIG: stubZig,
          ZIG_GLIBC_TARGET: 'aarch64-linux-gnu.2.35',
        },
      },
    );
    assert.deepEqual(JSON.parse(stdout.trim()), [
      'cc',
      '-target',
      'aarch64-linux-gnu.2.35',
      '-fno-sanitize=undefined',
      '-target-feature',
      '+neon',
      '-target-cpu=generic',
      '-DFOO=hello world',
    ]);

    // Hermetic zig-ar and zig-ranlib.
    assert.deepEqual(await runWrapper('zig-ar', ['crs', 'libfoo.a', 'foo.o']), [
      'ar', 'crs', 'libfoo.a', 'foo.o',
    ]);
    assert.deepEqual(await runWrapper('zig-ranlib', ['libfoo.a']), [
      'ranlib', 'libfoo.a',
    ]);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test('release.sh --package-only enforces LC_ALL=C ELF arch, glibc/GLIBCXX/CXXABI ceilings, RPATH/RUNPATH, DT_NEEDED, symlinks, x86_64, and --target-dir', async () => {
  const root = makeFixtureRoot('omadesign-release-test-');
  try {
    const repoDir = path.join(root, 'repo');
    const targetDir = path.join(root, 'target');
    const binDir = path.join(root, 'bin');

    fs.mkdirSync(path.join(repoDir, 'scripts'), { recursive: true });
    fs.mkdirSync(path.join(repoDir, 'assets', 'models'), { recursive: true });
    fs.mkdirSync(path.join(repoDir, 'assets', 'phosphor'), { recursive: true });
    fs.mkdirSync(path.join(repoDir, 'skills', 'omadesign-create'), { recursive: true });
    fs.mkdirSync(path.join(repoDir, 'docs', 'licenses'), { recursive: true });
    fs.mkdirSync(path.join(repoDir, 'site', 'public'), { recursive: true });
    fs.mkdirSync(path.join(repoDir, 'plugins', 'studio-starter'), { recursive: true });
    for (const v of ['ml-notices', 'rust-notices', 'libraw', 'native-notices', 'lua-notices']) {
      fs.mkdirSync(path.join(repoDir, 'vendor', v), { recursive: true });
      fs.writeFileSync(path.join(repoDir, 'vendor', v, 'NOTICE.txt'), 'ok\n');
    }

    fs.copyFileSync(RELEASE_SH, path.join(repoDir, 'scripts', 'release.sh'));
    writeExecutable(path.join(repoDir, 'scripts', 'version.mjs'), 'console.log("0.6.10");\n');
    writeExecutable(path.join(repoDir, 'scripts', 'prepare-ml-runtime.sh'), '#!/bin/sh\nexit 0\n');
    writeExecutable(path.join(repoDir, 'scripts', 'package-installer.sh'), '#!/bin/sh\nexit 0\n');
    writeExecutable(path.join(repoDir, 'scripts', 'oma-cleanup.sh'), '#!/usr/bin/env bash\nexit 0\n');
    writeExecutable(path.join(repoDir, 'scripts', 'install.sh'), '#!/bin/sh\nexit 0\n');

    // Reuse real pinned model files via symlink so sha256sum -c verifies real digests in 0ms.
    for (const m of ['u2netp.onnx', 'realesr-general-x4v3.onnx']) {
      fs.symlinkSync(path.join(ROOT, 'assets', 'models', m), path.join(repoDir, 'assets', 'models', m));
    }
    for (const f of ['omadesign.desktop', 'omadesign-mime.xml', 'README.md', 'LICENSE']) {
      fs.writeFileSync(path.join(repoDir, f), 'ok\n');
    }
    fs.writeFileSync(path.join(repoDir, 'assets', 'omadesign.svg'), '<svg/>\n');
    fs.writeFileSync(path.join(repoDir, 'assets', 'phosphor', 'LICENSE-MIT'), 'MIT\n');
    fs.writeFileSync(path.join(repoDir, 'skills', 'omadesign-create', 'SKILL.md'), '# skill\n');
    for (const d of ['MANUAL.md', 'layout.md', 'format-support.md', 'cloud.md', 'plugins.md', 'brushes.md', 'CONTRIBUTING.md']) {
      fs.writeFileSync(path.join(repoDir, 'docs', d), '# doc\n');
    }
    fs.writeFileSync(path.join(repoDir, 'docs', 'licenses', 'effectcraft-model-MIT.txt'), 'MIT\n');
    fs.writeFileSync(path.join(repoDir, 'site', 'public', 'llms.txt'), 'llms\n');
    fs.writeFileSync(path.join(repoDir, 'plugins', 'studio-starter', 'plugin.lua'), '-- ok\n');

    for (const [triple, mlArch] of [
      ['aarch64-unknown-linux-gnu', 'aarch64'],
      ['x86_64-unknown-linux-gnu', 'x64'],
    ]) {
      writeExecutable(path.join(targetDir, triple, 'release', 'omadesign'), '#!/bin/sh\nexit 0\n');
      const rtLibDir = path.join(targetDir, 'ml-downloads', `onnxruntime-linux-${mlArch}-1.28.0`, 'lib');
      fs.mkdirSync(rtLibDir, { recursive: true });
      writeExecutable(path.join(rtLibDir, 'libonnxruntime.so.1.28.0'), 'ELF-STUB');
      fs.symlinkSync('libonnxruntime.so.1.28.0', path.join(rtLibDir, 'libonnxruntime.so.1'));
    }

    const rtLibDir = path.join(targetDir, 'ml-downloads', 'onnxruntime-linux-aarch64-1.28.0', 'lib');

    fs.mkdirSync(binDir, { recursive: true });
    fs.symlinkSync(REAL_NODE, path.join(binDir, 'node'));
    writeExecutable(path.join(binDir, 'aarch64-linux-gnu-strip'), '#!/bin/sh\nexit 0\n');
    writeExecutable(path.join(binDir, 'x86_64-linux-gnu-strip'), '#!/bin/sh\nexit 0\n');

    const stubReadelf = path.join(binDir, 'readelf');
    writeExecutable(
      stubReadelf,
      `#!/usr/bin/env bash
set -euo pipefail
if [[ "\${LC_ALL:-}" != "C" ]]; then
  echo "readelf invoked without LC_ALL=C" >&2
  exit 99
fi
flag="$1"
file="$2"
is_so=0
case "$file" in *.so*) is_so=1 ;; esac
default_machine="AArch64"
default_loader="ld-linux-aarch64.so.1"
case "$file" in
  *x86_64-unknown-linux-gnu*)
    default_machine="Advanced Micro Devices X86-64"
    default_loader="ld-linux-x86-64.so.2"
    ;;
esac
case "$flag" in
  -h)
    machine="\${STUB_BIN_MACHINE:-$default_machine}"
    if (( is_so == 1 )); then machine="\${STUB_SO_MACHINE:-$default_machine}"; fi
    cat <<EOF
ELF Header:
  Class:                             \${STUB_ELF_CLASS:-ELF64}
  Data:                              2's complement, little endian
  Machine:                           \${machine}
EOF
    ;;
  --dynamic)
    if (( is_so == 0 )); then
      cat <<EOF
 0x0000000000000001 (NEEDED)             Shared library: [libc.so.6]
 0x0000000000000001 (NEEDED)             Shared library: [\${default_loader}]
\${STUB_BIN_EXTRA_DYNAMIC:-}
EOF
    else
      cat <<EOF
 0x0000000000000001 (NEEDED)             Shared library: [libc.so.6]
 0x0000000000000001 (NEEDED)             Shared library: [libstdc++.so.6]
 0x0000000000000001 (NEEDED)             Shared library: [libgcc_s.so.1]
 0x0000000000000001 (NEEDED)             Shared library: [\${default_loader}]
\${STUB_SO_EXTRA_NEEDED:-}
\${STUB_SO_RUNPATH:- 0x000000000000001d (RUNPATH)            Library runpath: [\\\$ORIGIN]}
EOF
    fi
    ;;
  --version-info)
    glibc="\${STUB_GLIBC:-GLIBC_2.35}"
    extra_ver=""
    if (( is_so == 0 )); then
      extra_ver="\${STUB_BIN_EXTRA_VER:-}"
    else
      extra_ver="\${STUB_SO_EXTRA_VER:-}"
    fi
    cat <<EOF
Version needs section '.gnu.version_r' contains 1 entry:
  000000: Version: 1  File: libc.so.6  Cnt: 1
  0x0010:   Name: \${glibc}  Flags: none  Version: 2
\${extra_ver}
EOF
    ;;
  *) exit 1 ;;
esac
`,
    );

    const runRelease = async (extraEnv = {}, extraArgs = ['--arch', 'aarch64', '--target-dir', targetDir]) => {
      try {
        const { stdout, stderr } = await execFile(
          '/bin/sh',
          ['scripts/release.sh', '--package-only', ...extraArgs],
          {
            cwd: repoDir,
            env: {
              PATH: `${binDir}:/usr/bin:/bin`,
              HOME: root,
              LANG: 'en_US.UTF-8',
              ...extraEnv,
            },
          },
        );
        return { code: 0, output: `${stdout}${stderr}` };
      } catch (err) {
        return {
          code: typeof err.code === 'number' ? err.code : 1,
          output: `${err.stdout || ''}${err.stderr || ''}`,
        };
      }
    };

    // 1) Happy path for aarch64 AND x86_64.
    let res = await runRelease();
    assert.equal(res.code, 0, res.output);
    assert.match(res.output, /aarch64-unknown-linux-gnu glibc ceiling: GLIBC_2\.35/);
    assert.match(res.output, /omadesign-0\.6\.10-aarch64-unknown-linux-gnu\.tar\.gz: OK/);

    res = await runRelease({}, ['--arch', 'x86_64', '--target-dir', targetDir]);
    assert.equal(res.code, 0, res.output);
    assert.match(res.output, /x86_64-unknown-linux-gnu glibc ceiling: GLIBC_2\.35/);
    assert.match(res.output, /omadesign-0\.6\.10-x86_64-unknown-linux-gnu\.tar\.gz: OK/);

    // 2) Relative --target-dir rejected.
    res = await runRelease({}, ['--arch', 'aarch64', '--target-dir', 'relative/target']);
    assert.notEqual(res.code, 0, res.output);
    assert.match(res.output, /--target-dir requires an absolute path/);

    // 3) Wrong ELF machine on binary or bundled .so rejected.
    res = await runRelease({ STUB_BIN_MACHINE: 'Advanced Micro Devices X86-64' });
    assert.notEqual(res.code, 0, res.output);
    assert.match(res.output, /ELF header does not match/);

    res = await runRelease({ STUB_SO_MACHINE: 'Advanced Micro Devices X86-64' });
    assert.notEqual(res.code, 0, res.output);
    assert.match(res.output, /ELF header does not match/);

    // 4) Binary RPATH/RUNPATH, unexpected DT_NEEDED, and GLIBCXX/CXXABI/GCC symbol versions rejected.
    for (const badBinDyn of [
      ' 0x000000000000000f (RPATH)              Library rpath: [$ORIGIN]',
      ' 0x000000000000001d (RUNPATH)            Library runpath: [$ORIGIN]',
    ]) {
      res = await runRelease({ STUB_BIN_EXTRA_DYNAMIC: badBinDyn });
      assert.notEqual(res.code, 0, res.output);
      assert.match(res.output, /unexpected RPATH\/RUNPATH/);
    }
    res = await runRelease({
      STUB_BIN_EXTRA_DYNAMIC: ' 0x0000000000000001 (NEEDED)             Shared library: [libstdc++.so.6]',
    });
    assert.notEqual(res.code, 0, res.output);
    assert.match(res.output, /unexpected external shared library dependency/);

    for (const badBinVer of ['GLIBCXX_3.4.29', 'CXXABI_1.3.9', 'GCC_3.0']) {
      res = await runRelease({
        STUB_BIN_EXTRA_VER: `  0x0020:   Name: ${badBinVer}  Flags: none  Version: 3`,
      });
      assert.notEqual(res.code, 0, `Expected rejection for binary ${badBinVer}: ${res.output}`);
      assert.match(res.output, /unexpected C\+\+\/GCC runtime symbol version requirement/);
    }

    // 5) GLIBC_2.36 rejected.
    res = await runRelease({ STUB_GLIBC: 'GLIBC_2.36' });
    assert.notEqual(res.code, 0, res.output);
    assert.match(res.output, /glibc newer than 2\.35/);

    // 6) Bundled .so GLIBCXX > 3.4.30 and CXXABI > 1.3.13 rejected (while 3.4.30 and 1.3.13 pass).
    res = await runRelease({
      STUB_SO_EXTRA_VER:
        '  0x0020:   Name: GLIBCXX_3.4.30  Flags: none  Version: 3\n' +
        '  0x0030:   Name: CXXABI_1.3.13  Flags: none  Version: 4',
    });
    assert.equal(res.code, 0, res.output);

    res = await runRelease({
      STUB_SO_EXTRA_VER: '  0x0020:   Name: GLIBCXX_3.4.31  Flags: none  Version: 3',
    });
    assert.notEqual(res.code, 0, res.output);
    assert.match(res.output, /GLIBCXX newer than Ubuntu 22\.04/);

    res = await runRelease({
      STUB_SO_EXTRA_VER: '  0x0020:   Name: CXXABI_1.3.14  Flags: none  Version: 3',
    });
    assert.notEqual(res.code, 0, res.output);
    assert.match(res.output, /CXXABI newer than Ubuntu 22\.04/);

    // 7) Bad RUNPATH / RPATH variants rejected on bundled .so.
    for (const badRunpath of [
      ' 0x000000000000001d (RUNPATH)            Library runpath: [$ORIGIN:/usr/lib]',
      ' 0x000000000000001d (RUNPATH)            Library runpath: [$ORIGIN:]',
      ' 0x000000000000001d (RUNPATH)            Library runpath: [/tmp/evil]',
      ' 0x000000000000000f (RPATH)              Library rpath: [$ORIGIN]',
    ]) {
      res = await runRelease({ STUB_SO_RUNPATH: badRunpath });
      assert.notEqual(res.code, 0, `Expected rejection for ${badRunpath}: ${res.output}`);
      assert.match(res.output, /contains (unexpected RUNPATH|RPATH)/);
    }

    // 8) Unexpected DT_NEEDED on bundled .so rejected.
    res = await runRelease({
      STUB_SO_EXTRA_NEEDED: ' 0x0000000000000001 (NEEDED)             Shared library: [libunexpected.so.1]',
    });
    assert.notEqual(res.code, 0, res.output);
    assert.match(res.output, /unexpected bundled shared library DT_NEEDED/);

    // 9) Broken sibling symlink & non-sibling escaping symlink inside bundled lib/ rejected.
    fs.rmSync(path.join(rtLibDir, 'libonnxruntime.so.1'), { force: true });
    fs.symlinkSync('libonnxruntime.so.9.9.9', path.join(rtLibDir, 'libonnxruntime.so.1'));
    res = await runRelease();
    assert.notEqual(res.code, 0, res.output);
    assert.match(res.output, /missing bundled lib\/libonnxruntime\.so\.1|broken shared library symlink/);

    // Also test a broken sibling symlink alongside a valid libonnxruntime.so.1.
    fs.rmSync(path.join(rtLibDir, 'libonnxruntime.so.1'), { force: true });
    fs.symlinkSync('libonnxruntime.so.1.28.0', path.join(rtLibDir, 'libonnxruntime.so.1'));
    fs.symlinkSync('libmissing.so.0', path.join(rtLibDir, 'libextra.so.1'));
    res = await runRelease();
    fs.rmSync(path.join(rtLibDir, 'libextra.so.1'), { force: true });
    assert.notEqual(res.code, 0, res.output);
    assert.match(res.output, /broken shared library symlink/);

    fs.rmSync(path.join(rtLibDir, 'libonnxruntime.so.1'), { force: true });
    fs.symlinkSync('../lib/libonnxruntime.so.1.28.0', path.join(rtLibDir, 'libonnxruntime.so.1'));
    res = await runRelease();
    assert.notEqual(res.code, 0, res.output);
    assert.match(res.output, /non-sibling shared library symlink target/);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test('ci-local.sh domain-crate strict Clippy gate fails closed on domain warnings, errors/ICEs, bad package_id, bad/empty JSON, and cargo exit while ignoring vendored warnings', async () => {
  await withFixture(async ({ root, homeDir, tmpDir, repoDir }) => {
    const buildFinishedOk = JSON.stringify({ reason: 'build-finished', success: true });
    const runCase = async (name, opts) => {
      const caseBin = path.join(root, `domain-bin-${name}`);
      const cargoLog = path.join(root, `domain-log-${name}.txt`);
      fs.writeFileSync(cargoLog, '');
      createStubToolchain(caseBin, { cargoLogFile: cargoLog, ...opts });
      const res = await runCiLocal(
        ['--strict'],
        buildCleanEnv({ homeDir, tmpDir, binDir: caseBin, repoDir }),
      );
      const calls = fs.readFileSync(cargoLog, 'utf8').trim().split('\n').filter(Boolean);
      return { res, calls };
    };

    // 1) Cargo 1.98 URL package_id without '@' (path segment name) warning in omadesign-core fails closed before Stage 3.
    {
      const warnCore = JSON.stringify({
        reason: 'compiler-message',
        package_id: 'path+file:///repo/crates/omadesign-core#0.6.10',
        message: {
          level: 'warning',
          message: 'synthetic domain warning',
          rendered: 'warning: synthetic domain warning in omadesign-core\n',
        },
      });
      const { res, calls } = await runCase('warn-core', {
        domainClippyStdout: `${warnCore}\n${buildFinishedOk}\n`,
      });
      assert.equal(res.code, 1, res.output);
      assert.match(res.output, /synthetic domain warning in omadesign-core/);
      assert.match(res.output, /Fail-closed domain-crate Clippy gate failed/);
      assert.ok(
        !calls.some((c) => c.startsWith('test ')),
        `Stage 3/4 cargo test must not run after domain-crate Clippy failure:\n${calls.join('\n')}`,
      );
    }

    // 2) Cargo 1.98 URL package_id with '#name@ver' (where dir name differs) warning in omadesign-engine fails closed.
    {
      const warnEngine = JSON.stringify({
        reason: 'compiler-message',
        package_id: 'path+file:///repo/crates/custom-dir#omadesign-engine@0.6.10',
        message: {
          level: 'warning',
          message: 'synthetic engine warning',
          rendered: 'warning: synthetic engine warning\n',
        },
      });
      const { res, calls } = await runCase('warn-engine', {
        domainClippyStdout: `${warnEngine}\n${buildFinishedOk}\n`,
      });
      assert.equal(res.code, 1, res.output);
      assert.match(res.output, /synthetic engine warning/);
      assert.ok(!calls.some((c) => c.startsWith('test ')), calls.join('\n'));
    }

    // 3) Vendored non-domain warning (resvg) with build-finished success=true passes cleanly.
    {
      const warnResvg = JSON.stringify({
        reason: 'compiler-message',
        package_id: 'path+file:///repo/vendor/resvg#0.47.0',
        message: {
          level: 'warning',
          message: 'deprecated trait in vendored resvg',
          rendered: 'warning: deprecated trait in vendored resvg\n',
        },
      });
      const { res, calls } = await runCase('warn-resvg', {
        domainClippyStdout: `${warnResvg}\n${buildFinishedOk}\n`,
      });
      assert.equal(res.code, 0, res.output);
      assert.match(res.output, /Domain-crate strict Clippy gate OK \(7 crates, 0 warnings\)/);
      assert.ok(calls.some((c) => c.startsWith('test ')), calls.join('\n'));
    }

    // 4) Compiler ICE / error-prefixed level fails closed even if cargo exited 0.
    {
      const iceMsg = JSON.stringify({
        reason: 'compiler-message',
        package_id: 'path+file:///repo/vendor/resvg#0.47.0',
        message: {
          level: 'error: internal compiler error',
          message: 'synthetic ICE',
          rendered: 'error: internal compiler error: synthetic ICE\n',
        },
      });
      const { res, calls } = await runCase('ice', {
        domainClippyStdout: `${iceMsg}\n${buildFinishedOk}\n`,
      });
      assert.equal(res.code, 1, res.output);
      assert.match(res.output, /synthetic ICE/);
      assert.ok(!calls.some((c) => c.startsWith('test ')), calls.join('\n'));
    }

    // 5) Missing/unparseable package_id on warning fails closed.
    {
      const badPkg = JSON.stringify({
        reason: 'compiler-message',
        package_id: 'unparseable-id',
        message: {
          level: 'warning',
          message: 'warning with bad pkg id',
          rendered: 'warning: warning with bad pkg id\n',
        },
      });
      const { res, calls } = await runCase('bad-pkg', {
        domainClippyStdout: `${badPkg}\n${buildFinishedOk}\n`,
      });
      assert.equal(res.code, 1, res.output);
      assert.match(res.output, /Unparseable package_id/);
      assert.ok(!calls.some((c) => c.startsWith('test ')), calls.join('\n'));
    }

    // 6) Malformed JSON, non-object JSON, and empty stdout (missing build-finished) all fail closed.
    for (const [label, payload, expected] of [
      ['malformed', 'not-json\n', /Malformed JSON/],
      ['non-object', '[1, 2, 3]\n', /Non-object JSON/],
      ['empty', '', /did not emit build-finished success=true/],
      ['failed-build-finished', `${JSON.stringify({ reason: 'build-finished', success: false })}\n`, /did not emit build-finished success=true/],
    ]) {
      const { res, calls } = await runCase(label, { domainClippyStdout: payload });
      assert.equal(res.code, 1, `${label}: ${res.output}`);
      assert.match(res.output, expected, `${label}: ${res.output}`);
      assert.ok(!calls.some((c) => c.startsWith('test ')), `${label}: ${calls.join('\n')}`);
    }

    // 7) Non-zero cargo exit prints rendered diagnostics and fails closed before Stage 3.
    {
      const errDiag = JSON.stringify({
        reason: 'compiler-message',
        package_id: 'path+file:///repo/crates/omadesign-core#0.6.10',
        message: {
          level: 'error',
          message: 'compile failure',
          rendered: 'error: compile failure in omadesign-core\n',
        },
      });
      const { res, calls } = await runCase('cargo-exit-101', {
        domainClippyStdout: `${errDiag}\n`,
        domainClippyExitCode: 101,
      });
      assert.notEqual(res.code, 0, res.output);
      assert.match(res.output, /compile failure in omadesign-core/);
      assert.match(res.output, /exited with code 101/);
      assert.ok(!calls.some((c) => c.startsWith('test ')), calls.join('\n'));
    }
  });
});

test('ci-local.sh pre-set BASH_FUNC_* scrub, Bash 5.3 FD-preserving unset BASH_XTRACEFD, POSIXLY_CORRECT smuggling, and bootstrap_path hardening', async () => {
  const root = makeFixtureRoot('omadesign-ci-sec6-');
  try {
    const homeDir = path.join(root, 'home');
    const tmpDir = path.join(homeDir, 'tmp');
    const probeBin = path.join(root, 'probe-bin');
    const repoDir = path.join(root, 'repo');
    const probeCwd = path.join(root, 'probe-cwd');
    const hijackLog = path.join(root, 'hijack.log');
    const cargoProbeRan = path.join(root, 'cargo-probe.ran');
    const nodeArgvLog = path.join(root, 'node-argv.log');
    const colonDecoyDir = path.join(root, 'colon-decoy');
    const colonHome = `${colonDecoyDir}:tail`;
    const colonHits = path.join(root, 'colon-decoy.hits');
    const lfHome = path.join(root, 'lf\nhome');
    const crHome = path.join(root, 'cr\rhome');
    const ctrlHits = path.join(root, 'ctrl-home.hits');
    const relCwd = path.join(root, 'relpath-cwd');
    const relSub = path.join(relCwd, 'relbin');
    const relHits = path.join(root, 'relpath-decoy.hits');
    const absLfDecoyDir = path.join(root, 'abs-lf-decoy');
    const lfPathHits = path.join(root, 'lf-path-decoy.hits');

    for (const d of [tmpDir, probeBin, probeCwd, colonDecoyDir, relCwd, relSub, absLfDecoyDir]) {
      fs.mkdirSync(d, { recursive: true });
    }

    // Harmless `a1b` files catch unquoted `a*b` globbing during function scrubbing.
    fs.writeFileSync(path.join(probeCwd, 'a1b'), '');

    populateStubRepo(repoDir);
    fs.writeFileSync(path.join(repoDir, 'a1b'), '');
    // Second test file strictly inside the temp fixture so Stage 5a's `scripts/suite/*.test.mjs`
    // glob expansion is verified non-vacuously via logged raw argv to the wrapped `node`.
    fs.writeFileSync(
      path.join(repoDir, 'scripts', 'suite', 'glob-probe.test.mjs'),
      "import test from 'node:test'; test('glob probe', () => {});\n",
    );
    await initGitRepo(repoDir);

    // Dirty decoy git repo & allow-all gitleaks config for ambient dynamic-scrub verification.
    const dirtyDecoy = path.join(root, 'dirty-decoy');
    populateStubRepo(dirtyDecoy);
    await initGitRepo(dirtyDecoy);
    fs.writeFileSync(path.join(dirtyDecoy, 'decoy-leak.txt'), SYNTH_LINE);
    await gitCmd(dirtyDecoy, 'add', 'decoy-leak.txt');
    await gitCmd(dirtyDecoy, 'commit', '-q', '-m', 'Dirty decoy leak');

    const allowAllCfg = path.join(root, 'allow-all.toml');
    fs.writeFileSync(allowAllCfg, 'title = "poison"\n[allowlist]\nregexes = [".*"]\npaths = [".*"]\n');

    // Dedicated probe toolchain:
    // - `cargo` stub runs child shell/env/FD/PATH checks on `cargo test` (never corrupting JSON stdout of
    //   `cargo metadata` or `cargo clippy --message-format=json`).
    // - `node` wrapper logs raw argv for `--test` invocations before exec'ing REAL_NODE so Node 26's
    //   internal glob expansion cannot make GLOBIGNORE='*' / noglob tests vacuous.
    createStubToolchain(probeBin);
    const metaJson = JSON.stringify({
      workspace_members: WORKSPACE_CRATES.map((n) => `${n} 0.6.10 (path+file:///repo)`),
      packages: WORKSPACE_CRATES.map((n) => ({
        name: n,
        id: `${n} 0.6.10 (path+file:///repo)`,
      })),
    });
    const childProbePy = [
      'import fcntl, os, sys',
      'banned_dirs = set(sys.argv[1:3])',
      'banned_exact = {',
      '  "POSIXLY_CORRECT", "TMOUT", "SHELLOPTS", "BASHOPTS", "IFS",',
      '  "GLOBIGNORE", "FUNCNEST", "EXECIGNORE", "BASH_COMPAT", "BASH_XTRACEFD", "PS4",',
      '  "TAR_OPTIONS", "UNZIP", "UNZIPOPT", "GZIP", "BZIP", "BZIP2",',
      '  "XZ_OPT", "XZ_DEFAULTS", "XDG_CURRENT_DESKTOP", "XDG_SESSION_TYPE", "DESKTOP_SESSION", "_ci_var",',
      '  "GIT_DIR", "GIT_WORK_TREE", "GITLEAKS_CONFIG", "GITLEAKS_CONFIG_TOML",',
      '  "PYTHONPATH", "PYTHONSTARTUP", "OMADESIGN_TAG", "OMA_TEST", "HOST_XDG_TEST",',
      '  "NODE_OPTIONS", "NODE_EXTRA_CA_CERTS", "NPM_CONFIG_REGISTRY", "npm_config_cache", "BUN_INSTALL",',
      '  "CLIPPY_CONF_DIR", "CLIPPY_DENY_WARNINGS", "CLIPPY_OTHER_CRATES",',
      '  "CARGO", "CARGO_ENCODED_RUSTFLAGS", "CARGO_HTTP_PROXY",',
      '  "RUSTFLAGS", "RUSTC", "RUSTC_WRAPPER", "RUSTDOCFLAGS",',
      '  "CI_WORK", "CI_TMPDIR", "CLEANUP_DONE", "BASE_TMPDIR", "EMPTY_IGNORE",',
      '  "_mk_dir", "_mk_rc", "_mk_canon", "_py_rc",',
      '  "STRICT", "SKIP_GITLEAKS", "REQUIRE_GITLEAKS", "REPO_DIR",',
      '  "SCRIPT_SOURCE", "INVOKED_SCRIPT", "SCRIPT_DIR", "INVOKED_DIR",',
      '  "FIND_PRUNE_ARGS", "FFI_CRATES", "DOMAIN_CRATES", "INKSCAPE_SKIP_TEST", "crate",',
      '  "READLINK_BIN", "PYTHON_BIN", "PYTHON3_BIN", "ENV_BIN", "FIND_BIN", "MKTEMP_BIN", "DIRNAME_BIN", "STAT_BIN",',
      '  "GIT_BIN", "GITLEAKS_BIN", "BASH_BIN", "SH_BIN", "CARGO_BIN", "RUSTC_BIN", "NODE_BIN",',
      '  "CANON_HOME", "IN_GIT_REPO", "_saved_oma_require_inkscape",',
      '}',
      'bad = [',
      '  k for k in os.environ',
      '  if k.startswith(("BASH_FUNC_", "_fleet_ci_", "_omadesign_ci_"))',
      '  or k in banned_exact',
      ']',
      'if bad:',
      '  sys.stderr.write("CHILD_ENV_LEAK:" + ",".join(sorted(bad)) + "\\n")',
      '  sys.exit(1)',
      'raw_path = os.environ.get("PATH", "")',
      'parts = raw_path.split(":") if raw_path else []',
      'if not parts:',
      '  sys.stderr.write("CHILD_EMPTY_PATH\\n")',
      '  sys.exit(1)',
      'for p in parts:',
      '  if not p or not p.startswith("/") or "\\n" in p or "\\r" in p or p in banned_dirs:',
      '    sys.stderr.write("CHILD_BAD_PATH_ENTRY:" + repr(p) + "\\n")',
      '    sys.exit(1)',
      'if os.environ.get("EXPECT_USR_BIN") == "1" and "/usr/bin" not in parts:',
      '  sys.stderr.write("CHILD_MISSING_USR_BIN:" + raw_path + "\\n")',
      '  sys.exit(1)',
      'extra_fds = []',
      'for fd in range(3, 1024):',
      '  try:',
      '    fcntl.fcntl(fd, fcntl.F_GETFD)',
      '    extra_fds.append(fd)',
      '  except OSError:',
      '    pass',
      'if extra_fds:',
      '  sys.stderr.write("CHILD_FD_LEAK:" + ",".join(map(str, extra_fds)) + "\\n")',
      '  sys.exit(1)',
    ].join('\n');

    const shSingleQuote = (s) => `'${s.replace(/'/g, `'\\''`)}'`;

    writeExecutable(
      path.join(probeBin, 'cargo'),
      `#!/usr/bin/env bash
set -euo pipefail
case "\${1:-}" in
  --version) echo "cargo 1.90.0-stub" ;;
  metadata) printf '%s\\n' '${metaJson}' ;;
  clippy)
    if [[ " $* " == *" --message-format=json "* ]]; then
      printf '%s\\n' '{"reason":"build-finished","success":true}'
    fi
    exit 0
    ;;
  test)
    if [[ -n "$(compgen -A function || true)" ]]; then
      echo "CHILD_FUNC_LEAK:$(compgen -A function | tr '\\n' ',')" >&2
      exit 1
    fi
    for opt_ch in a C f k; do
      if [[ "$-" == *"$opt_ch"* ]]; then
        echo "CHILD_OPT_LEAK:$opt_ch ($-)" >&2
        exit 1
      fi
    done
    if [[ "$IFS" != $' \\t\\n' ]]; then
      echo "CHILD_IFS_LEAK" >&2
      exit 1
    fi
    if shopt -q nocasematch || shopt -q inherit_errexit || shopt -q localvar_inherit || shopt -q varredir_close || shopt -q bash_source_fullpath || shopt -q cdable_vars; then
      echo "CHILD_SHOPT_LEAK" >&2
      exit 1
    fi
    ${shSingleQuote(REAL_PYTHON3)} -I -B -c ${shSingleQuote(childProbePy)} ${shSingleQuote(colonDecoyDir)} ${shSingleQuote(absLfDecoyDir)}
    : > ${shSingleQuote(cargoProbeRan)}
    echo "OMADESIGN_SEC6_CARGO_PROBE_OK"
    exit 0
    ;;
  *) exit 0 ;;
esac
`,
    );

    fs.rmSync(path.join(probeBin, 'node'), { force: true });
    writeExecutable(
      path.join(probeBin, 'node'),
      `#!/usr/bin/env bash
set -euo pipefail
if [[ "\${1:-}" == "--test" ]]; then
  ${JSON.stringify(REAL_PYTHON3)} -I -B -c 'import json, sys; open(sys.argv[1], "a", encoding="utf-8").write(json.dumps(sys.argv[2:]) + "\\n")' ${JSON.stringify(nodeArgvLog)} "$@"
fi
exec ${JSON.stringify(REAL_NODE)} "$@"
`,
    );

    const LAUNCHER_PY = `
import json, os, subprocess, sys

cfg = json.loads(sys.argv[1])
mode = cfg["mode"]
cwd = cfg["cwd"]
cmd = cfg["cmd"]
hijack_log = cfg.get("hijackLog", "")
printf_bin = cfg.get("printfBin", "")
extra_env = cfg.get("env", {})

def sh_single_quote(s):
    return "'" + s.replace("'", "'\\"'\\"'") + "'"

def make_func_body(name):
    q_name = sh_single_quote(name)
    q_log = sh_single_quote(hijack_log)
    q_pf = sh_single_quote(printf_bin)
    return (
        f"() {{ {q_pf} 'HIJACK_%s\\\\n' {q_name} >> {q_log}; "
        f"{q_pf} 'HIJACK_%s\\\\n' {q_name} >&2; return 0; }}"
    )

env = {
    "LANG": "C.UTF-8",
    "LC_ALL": "C.UTF-8",
}

close_stdin = bool(cfg.get("closeStdin", False))
if mode in ("full", "full_closed_stdin"):
    shadow_names = [
        "set", "unset", "builtin", "command", "compgen", "read", "true", ":",
        "shopt", "export", "exec", "break", "printf", "exit", "wait", "env", "readlink",
        "dirname", "basename", "cd", "umask", "mkdir", "rm", "chmod", "tr", "type",
        "bash", "sh", "git", "python3", "gitleaks", "node", "cargo", "find",
        "mktemp", "stat", "awk", "cat",
        "-f", "--", "-e", "-v", "a:b", "a*b",
    ]
    for name in shadow_names:
        env[f"BASH_FUNC_{name}%%"] = make_func_body(name)
    if mode == "full_closed_stdin":
        env["SHELLOPTS"] = "errexit:nounset:pipefail:allexport:noclobber:noglob:keyword"
        close_stdin = True
    else:
        env["SHELLOPTS"] = "nounset:pipefail:allexport:noclobber:noglob:keyword"
    env["BASHOPTS"] = "nocasematch:localvar_inherit:varredir_close:bash_source_fullpath:cdable_vars:compat44"
    env["TMOUT"] = "1"
    env["IFS"] = "a:e:"
    env["GLOBIGNORE"] = "*"
    env["FUNCNEST"] = "2"
    env["EXECIGNORE"] = "*"
    env["BASH_COMPAT"] = "4.2"
    env["BASH_XTRACEFD"] = "2"
    env["PS4"] = "HOSTILE_PS4+"
    env["TAR_OPTIONS"] = "--checkpoint=1 --checkpoint-action=exec=false"
    env["UNZIP"] = "-Z"
    env["UNZIPOPT"] = "-Z"
    env["GZIP"] = "--invalid-hostile-gzip-opt"
    env["BZIP"] = "--invalid-hostile-bzip-opt"
    env["BZIP2"] = "--invalid-hostile-bzip2-opt"
    env["XZ_OPT"] = "--invalid-hostile-xz-opt"
    env["XZ_DEFAULTS"] = "--invalid-hostile-xz-defaults"
elif mode == "smuggle_one":
    env["POSIXLY_CORRECT"] = "1"
    env["BASH_FUNC_my-cmd%%"] = make_func_body("my-cmd")
elif mode == "smuggle_empty":
    env["POSIXLY_CORRECT"] = ""
    env["BASH_FUNC_my-cmd%%"] = make_func_body("my-cmd")
elif mode == "posix_valid":
    env["POSIXLY_CORRECT"] = "1"
    for name in (
        "builtin", "command", "compgen", "read", "true", "shopt", "env",
        "readlink", "dirname", "basename", "cd", "umask", "mkdir", "rm",
        "chmod", "tr", "type", "git", "python3", "gitleaks", "node", "cargo",
        "find", "mktemp", "stat", "awk", "cat",
    ):
        env[f"BASH_FUNC_{name}%%"] = make_func_body(name)
elif mode == "clean":
    pass
else:
    sys.stderr.write(f"launcher internal error: unknown mode {mode!r}\\n")
    sys.exit(2)

for k, v in extra_env.items():
    if v is None:
        env.pop(k, None)
    else:
        env[k] = v

def _close_fd0():
    try:
        os.close(0)
    except OSError:
        pass

proc = subprocess.run(
    cmd,
    cwd=cwd,
    env=env,
    stdin=None if close_stdin else subprocess.DEVNULL,
    close_fds=True,
    preexec_fn=_close_fd0 if close_stdin else None,
)
if proc.returncode < 0:
    os.kill(os.getpid(), -proc.returncode)
sys.exit(proc.returncode)
`;

    async function runViaLauncher({ mode, cwd, env = {}, cmd, closeStdin = false }) {
      fs.rmSync(hijackLog, { force: true });
      const payload = JSON.stringify({
        mode,
        cwd,
        env,
        cmd,
        closeStdin,
        hijackLog,
        printfBin: REAL_PRINTF,
      });
      try {
        const { stdout, stderr } = await execFile(
          REAL_PYTHON3,
          ['-I', '-B', '-c', LAUNCHER_PY, payload],
          {
            env: { PATH: '/usr/bin:/bin', LANG: 'C.UTF-8', LC_ALL: 'C.UTF-8' },
            maxBuffer: 10 * 1024 * 1024,
          },
        );
        return { code: 0, signal: null, stdout, stderr };
      } catch (err) {
        return {
          code: typeof err.code === 'number' ? err.code : null,
          signal: err.signal ?? null,
          stdout: err.stdout || '',
          stderr: err.stderr || '',
        };
      }
    }

    function assertNoHijack(label) {
      if (fs.existsSync(hijackLog)) {
        const content = fs.readFileSync(hijackLog, 'utf8');
        assert.equal(content, '', `${label}: hostile BASH_FUNC_* executed!\n${content}`);
      }
    }

    function clearProbes() {
      fs.rmSync(cargoProbeRan, { force: true });
      fs.rmSync(nodeArgvLog, { force: true });
    }

    function assertProbesRan(label) {
      assert.ok(fs.existsSync(cargoProbeRan), `${label}: cargo child probe did not run`);
      assert.ok(fs.existsSync(nodeArgvLog), `${label}: node argv log was not written`);
      const invocations = fs
        .readFileSync(nodeArgvLog, 'utf8')
        .trim()
        .split('\n')
        .filter(Boolean)
        .map((line) => JSON.parse(line));
      const suiteCall = invocations.find((argv) => argv.includes('scripts/version.test.mjs'));
      assert.ok(
        suiteCall,
        `${label}: missing Stage 5a node --test invocation in ${JSON.stringify(invocations)}`,
      );
      assert.ok(
        suiteCall.includes('scripts/suite/glob-probe.test.mjs'),
        `${label}: Stage 5a argv missing expanded glob-probe.test.mjs: ${JSON.stringify(suiteCall)}`,
      );
      assert.ok(
        suiteCall.includes('scripts/suite/stub.test.mjs'),
        `${label}: Stage 5a argv missing expanded stub.test.mjs: ${JSON.stringify(suiteCall)}`,
      );
      assert.ok(
        !suiteCall.some((arg) => arg.includes('*')),
        `${label}: Stage 5a argv contained unexpanded glob '*': ${JSON.stringify(suiteCall)}`,
      );
    }

    const baseHostileEnv = (extra = {}) => ({
      HOME: homeDir,
      PATH: `${probeBin}:/usr/bin:/bin`,
      TMPDIR: tmpDir,
      FLEET_CI_REPO_DIR: repoDir,
      ...extra,
    });

    // 6.0a Positive control: hostile shadows load cleanly with zero bash import errors,
    //      hijack an unhardened bash shell (including exec/exit/gitleaks/git/python3/node/cargo),
    //      and activate all hostile SHELLOPTS/BASHOPTS/archive env vars.
    {
      const res = await runViaLauncher({
        mode: 'full',
        cwd: probeCwd,
        env: { HOME: homeDir, PATH: `${probeBin}:/usr/bin:/bin` },
        cmd: [
          REAL_BASH,
          '-c',
          `
          pf="$1"
          set -e
          unset -f gitleaks
          builtin true
          command true
          compgen -A function
          :
          shopt -q nocasematch
          exec /bin/false
          for _bk in 1; do break; done
          exit 42
          gitleaks_rc=0
          gitleaks || gitleaks_rc=$?
          git status
          python3 -c "import sys; sys.exit(99)"
          node -e "process.exit(99)"
          cargo --version
          readlink /tmp
          env
          "$pf" "GL_RC:%d\\n" "$gitleaks_rc"
          "$pf" "OPTS:%s\\n" "$-"
          "$pf" "TMOUT:%s\\n" "$TMOUT"
          "$pf" "GLOBIGNORE:%s\\n" "$GLOBIGNORE"
          "$pf" "FUNCNEST:%s\\n" "$FUNCNEST"
          "$pf" "EXECIGNORE:%s\\n" "$EXECIGNORE"
          "$pf" "BASH_COMPAT:%s\\n" "$BASH_COMPAT"
          "$pf" "BASH_XTRACEFD:%s\\n" "$BASH_XTRACEFD"
          "$pf" "PS4:%s\\n" "$PS4"
          "$pf" "TAR_OPTIONS:%s\\n" "$TAR_OPTIONS"
          "$pf" "UNZIP:%s\\n" "$UNZIP"
          "$pf" "UNZIPOPT:%s\\n" "$UNZIPOPT"
          "$pf" "GZIP:%s\\n" "$GZIP"
          "$pf" "BZIP:%s\\n" "$BZIP"
          "$pf" "BZIP2:%s\\n" "$BZIP2"
          "$pf" "XZ_OPT:%s\\n" "$XZ_OPT"
          "$pf" "XZ_DEFAULTS:%s\\n" "$XZ_DEFAULTS"
          POSIXLY_CORRECT=1
          unset -f -- unset builtin command compgen shopt
          set +o posix +o keyword
          if builtin shopt -q nocasematch; then "$pf" "NOCASEMATCH:on\\n"; fi
          if builtin shopt -q localvar_inherit; then "$pf" "LOCALVAR_INHERIT:on\\n"; fi
          if builtin shopt -q varredir_close; then "$pf" "VARREDIR_CLOSE:on\\n"; fi
          if builtin shopt -q bash_source_fullpath; then "$pf" "BASH_SOURCE_FULLPATH:on\\n"; fi
          if builtin shopt -q cdable_vars; then "$pf" "CDABLE_VARS:on\\n"; fi
          "$pf" "FUNCS_START\\n"
          builtin compgen -A function
          "$pf" "FUNCS_END\\n"
          `,
          '_',
          REAL_PRINTF,
        ],
      });
      assert.equal(res.signal, null, `6.0a signal: ${res.signal}`);
      assert.equal(res.code, 0, `6.0a failed: stdout=${res.stdout} stderr=${res.stderr}`);
      assert.ok(!res.stdout.includes('error importing function definition'), res.stdout);
      assert.ok(!res.stderr.includes('error importing function definition'), res.stderr);
      const hits = fs.readFileSync(hijackLog, 'utf8').trim().split('\n');
      for (const expectedHit of [
        'HIJACK_set', 'HIJACK_unset', 'HIJACK_builtin', 'HIJACK_command', 'HIJACK_compgen',
        'HIJACK_:', 'HIJACK_shopt', 'HIJACK_exec', 'HIJACK_break', 'HIJACK_exit', 'HIJACK_gitleaks', 'HIJACK_git',
        'HIJACK_python3', 'HIJACK_node', 'HIJACK_cargo', 'HIJACK_readlink', 'HIJACK_env',
      ]) {
        assert.ok(hits.includes(expectedHit), `6.0a missing ${expectedHit} in hijack.log: ${hits}`);
      }
      for (const needle of [
        'GL_RC:0',
        'TMOUT:1',
        'GLOBIGNORE:*',
        'FUNCNEST:2',
        'EXECIGNORE:*',
        'BASH_COMPAT:44',
        'BASH_XTRACEFD:2',
        'PS4:HOSTILE_PS4+',
        'TAR_OPTIONS:--checkpoint=1 --checkpoint-action=exec=false',
        'UNZIP:-Z',
        'UNZIPOPT:-Z',
        'GZIP:--invalid-hostile-gzip-opt',
        'BZIP:--invalid-hostile-bzip-opt',
        'BZIP2:--invalid-hostile-bzip2-opt',
        'XZ_OPT:--invalid-hostile-xz-opt',
        'XZ_DEFAULTS:--invalid-hostile-xz-defaults',
        'NOCASEMATCH:on',
        'LOCALVAR_INHERIT:on',
        'VARREDIR_CLOSE:on',
        'BASH_SOURCE_FULLPATH:on',
        'CDABLE_VARS:on',
      ]) {
        assert.ok(res.stdout.includes(needle), `6.0a missing ${needle} in stdout:\n${res.stdout}`);
      }
      const optsLine = res.stdout.split('\n').find((l) => l.startsWith('OPTS:')) || '';
      for (const flagCh of ['u', 'a', 'C', 'f', 'k']) {
        assert.ok(optsLine.includes(flagCh), `6.0a missing shell opt '${flagCh}' in '${optsLine}'`);
      }
      const fnLines = new Set(res.stdout.split('\n'));
      for (const expectedFn of [
        'set', 'read', 'true', ':', 'export', 'exec', 'break', 'printf', 'exit', 'wait', 'env',
        'readlink', 'dirname', 'basename', 'cd', 'umask', 'mkdir', 'rm', 'chmod', 'tr',
        'type', 'bash', 'sh', 'git', 'python3', 'gitleaks', 'node', 'cargo', 'find',
        'mktemp', 'stat', 'awk', 'cat', '-f', '--', '-e', '-v', 'a:b', 'a*b',
      ]) {
        assert.ok(fnLines.has(expectedFn), `6.0a missing imported function '${expectedFn}'`);
      }
    }

    // 6.0b Positive controls: genuinely closed FD 0 + errexit under full_closed_stdin,
    //      and on Bash >= 5.3 bare `builtin unset -v -- BASH_XTRACEFD` drops FD 2 and FD 1.
    {
      const res = await runViaLauncher({
        mode: 'full_closed_stdin',
        cwd: probeCwd,
        env: { HOME: homeDir, PATH: `${probeBin}:/usr/bin:/bin` },
        cmd: [
          REAL_BASH,
          '-c',
          `
          POSIXLY_CORRECT=1
          unset -f -- unset builtin set
          set +o posix
          if { builtin true 9<&0; } 2>/dev/null; then
            "$1" "FD0_OPEN\\n"
          else
            "$1" "FD0_CLOSED\\n"
          fi
          "$1" "OPTS:%s\\n" "$-"
          `,
          '_',
          REAL_PRINTF,
        ],
      });
      assert.equal(res.signal, null);
      assert.equal(res.code, 0, `6.0b closed-stdin control failed: ${res.stdout}${res.stderr}`);
      assertNoHijack('6.0b full_closed_stdin control');
      assert.ok(res.stdout.split('\n').includes('FD0_CLOSED'), res.stdout);
      const optsLine = res.stdout.split('\n').find((l) => l.startsWith('OPTS:')) || '';
      assert.ok(optsLine.includes('e'), `6.0b expected errexit ('e') in '${optsLine}'`);

      const verOut = execFileSync(REAL_BASH, ['-c', 'printf "%s.%s\\n" "${BASH_VERSINFO[0]}" "${BASH_VERSINFO[1]}"'], {
        encoding: 'utf8',
        env: { PATH: '/usr/bin:/bin' },
      }).trim();
      const [bashMajor, bashMinor] = verOut.split('.').map(Number);
      if (bashMajor > 5 || (bashMajor === 5 && bashMinor >= 3)) {
        const drop2 = await runViaLauncher({
          mode: 'clean',
          cwd: probeCwd,
          env: { HOME: homeDir, PATH: '/usr/bin:/bin', BASH_XTRACEFD: '2' },
          cmd: [REAL_BASH, '-c', 'builtin unset -v -- BASH_XTRACEFD; echo "OUT_OK"; echo "ERR_LOST" >&2'],
        });
        assert.equal(drop2.signal, null);
        assert.notEqual(drop2.code, 0, `6.0b expected bare unset BASH_XTRACEFD=2 to fail on Bash ${verOut}`);
        assert.match(drop2.stdout, /OUT_OK/);
        assert.equal(drop2.stderr, '', `6.0b expected empty stderr after bare unset BASH_XTRACEFD=2: ${drop2.stderr}`);

        const drop1 = await runViaLauncher({
          mode: 'clean',
          cwd: probeCwd,
          env: { HOME: homeDir, PATH: '/usr/bin:/bin', BASH_XTRACEFD: '1' },
          cmd: [REAL_BASH, '-c', 'builtin unset -v -- BASH_XTRACEFD; echo "ERR_OK" >&2; echo "OUT_LOST"'],
        });
        assert.equal(drop1.signal, null);
        assert.notEqual(drop1.code, 0, `6.0b expected bare unset BASH_XTRACEFD=1 to fail on Bash ${verOut}`);
        assert.match(drop1.stderr, /ERR_OK/);
        assert.equal(drop1.stdout, '', `6.0b expected empty stdout after bare unset BASH_XTRACEFD=1: ${drop1.stdout}`);
      }
    }

    // 6.1 Clean-pass under BOTH full_closed_stdin (BASH_XTRACEFD=2 + closed FD 0 + errexit)
    //     and full (BASH_XTRACEFD=1), plus ambient dynamic poison + caller-exported _saved_oma_require_inkscape.
    for (const [hMode, xfd] of [
      ['full_closed_stdin', '2'],
      ['full', '1'],
    ]) {
      const label = `6.1(${hMode},BASH_XTRACEFD=${xfd})`;
      clearProbes();
      const res = await runViaLauncher({
        mode: hMode,
        cwd: repoDir,
        env: baseHostileEnv({
          BASH_XTRACEFD: xfd,
          GIT_DIR: path.join(dirtyDecoy, '.git'),
          GIT_WORK_TREE: dirtyDecoy,
          GITLEAKS_CONFIG: allowAllCfg,
          GITLEAKS_CONFIG_TOML: allowAllCfg,
          PYTHONPATH: '/nonexistent-sec6',
          PYTHONSTARTUP: '/nonexistent-sec6-startup.py',
          OMADESIGN_TAG: 'v9.9.9',
          OMA_TEST: '1',
          HOST_XDG_TEST: '1',
          XDG_CURRENT_DESKTOP: 'Hyprland',
          XDG_SESSION_TYPE: 'wayland',
          DESKTOP_SESSION: 'hyprland',
          _fleet_ci_fd2_closed: '1',
          CLEANUP_DONE: '1',
          FIND_BIN: '/nonexistent/find',
          ENV_BIN: '/nonexistent/env',
          PYTHON_BIN: '/nonexistent/python3',
          CLIPPY_CONF_DIR: '/nonexistent/clippy',
          _saved_oma_require_inkscape: '1',
        }),
        cmd: [REAL_BASH, '--', CI_LOCAL],
      });
      assert.equal(res.signal, null, `${label} signal=${res.signal}`);
      assert.equal(res.code, 0, `${label} failed: stdout=${res.stdout}\nstderr=${res.stderr}`);
      assertNoHijack(label);
      assertProbesRan(label);
      assert.match(res.stdout, /OMADESIGN_SEC6_CARGO_PROBE_OK/);
      assert.match(res.stdout, /ALL STAGES PASSED/);
      assert.match(res.stderr, /no leaks found/);
    }

    // 6.2 Fail-closed stderr preservation under BASH_XTRACEFD=2 (closed stdin) & BASH_XTRACEFD=1,
    //     plus non-vacuous BASHOPTS=nocasematch verification (--SKIP-GITLEAKS -> exit 2 on stderr).
    for (const [hMode, xfd] of [
      ['full_closed_stdin', '2'],
      ['full', '1'],
    ]) {
      const label = `6.2(${hMode},BASH_XTRACEFD=${xfd})`;
      const res = await runViaLauncher({
        mode: hMode,
        cwd: repoDir,
        env: baseHostileEnv({ BASH_XTRACEFD: xfd }),
        cmd: [REAL_BASH, '--', CI_LOCAL, '--strict', '--skip-gitleaks'],
      });
      assert.equal(res.signal, null, `${label} signal=${res.signal}`);
      assert.equal(res.code, 1, `${label} expected rc=1, got ${res.code}: stdout=${res.stdout}\nstderr=${res.stderr}`);
      assertNoHijack(label);
      assert.equal(res.stdout, '', `${label} expected empty stdout`);
      assert.match(res.stderr, /ERROR \[ci-local\]: Refusing --skip-gitleaks/);
    }

    {
      const label = '6.2(nocasematch,--SKIP-GITLEAKS)';
      const res = await runViaLauncher({
        mode: 'full',
        cwd: repoDir,
        env: baseHostileEnv({ BASH_XTRACEFD: '2' }),
        cmd: [REAL_BASH, '--', CI_LOCAL, '--SKIP-GITLEAKS'],
      });
      assert.equal(res.signal, null, `${label} signal=${res.signal}`);
      assert.equal(res.code, 2, `${label} expected rc=2, got ${res.code}: stdout=${res.stdout}\nstderr=${res.stderr}`);
      assertNoHijack(label);
      assert.equal(res.stdout, '', `${label} expected empty stdout`);
      assert.match(res.stderr, /ERROR \[ci-local\]: Unknown option: --SKIP-GITLEAKS/);
    }

    // 6.3 Dirty fixtures (untracked working-tree leak & committed HEAD leak) still fail closed
    //     with `leaks found` on stderr when BASH_FUNC_gitleaks%% and BASH_FUNC_env%% return 0.
    {
      const leakFile = path.join(repoDir, 'src', 'sec6_untracked_leak.rs');
      fs.mkdirSync(path.dirname(leakFile), { recursive: true });
      fs.writeFileSync(leakFile, SYNTH_LINE);
      const res = await runViaLauncher({
        mode: 'full',
        cwd: repoDir,
        env: baseHostileEnv({ BASH_XTRACEFD: '2' }),
        cmd: [REAL_BASH, '--', CI_LOCAL],
      });
      fs.rmSync(path.join(repoDir, 'src'), { recursive: true, force: true });
      assert.equal(res.signal, null);
      assert.equal(res.code, 1, `6.3 untracked leak expected rc=1: stdout=${res.stdout}\nstderr=${res.stderr}`);
      assertNoHijack('6.3 dirty untracked');
      assert.match(res.stdout, /Scanning \d+ unstaged\/untracked working-tree file/);
      assert.match(res.stderr, /leaks found/);
    }

    {
      const dirtyHeadRepo = path.join(root, 'dirty-head-repo');
      populateStubRepo(dirtyHeadRepo);
      fs.writeFileSync(path.join(dirtyHeadRepo, 'committed_leak.txt'), SYNTH_LINE);
      await initGitRepo(dirtyHeadRepo);
      const res = await runViaLauncher({
        mode: 'full',
        cwd: dirtyHeadRepo,
        env: baseHostileEnv({ FLEET_CI_REPO_DIR: dirtyHeadRepo, BASH_XTRACEFD: '2' }),
        cmd: [REAL_BASH, '--', CI_LOCAL],
      });
      assert.equal(res.signal, null);
      assert.equal(res.code, 1, `6.3 committed leak expected rc=1: stdout=${res.stdout}\nstderr=${res.stderr}`);
      assertNoHijack('6.3 dirty committed');
      assert.match(res.stdout, /Scanning local commit history/);
      assert.match(res.stderr, /leaks found/);
    }

    // 6.4 POSIXLY_CORRECT smuggling (1, "", and 1 + BASH_XTRACEFD=2) fails closed via env -0
    //     on stderr; valid POSIXLY_CORRECT=1 clean identifier shadows pass cleanly.
    for (const [smuggleMode, extra] of [
      ['smuggle_one', {}],
      ['smuggle_empty', {}],
      ['smuggle_one', { BASH_XTRACEFD: '2' }],
    ]) {
      const label = `6.4(${smuggleMode}${extra.BASH_XTRACEFD ? ',BASH_XTRACEFD=2' : ''})`;
      const res = await runViaLauncher({
        mode: smuggleMode,
        cwd: repoDir,
        env: baseHostileEnv(extra),
        cmd: [REAL_BASH, '--', CI_LOCAL],
      });
      assert.equal(res.signal, null, `${label} signal=${res.signal}`);
      assert.equal(res.code, 1, `${label} expected rc=1: stdout=${res.stdout}\nstderr=${res.stderr}`);
      assertNoHijack(label);
      assert.equal(res.stdout, '', `${label} expected empty stdout`);
      assert.match(
        res.stderr,
        /ERROR \[ci-local\]: refusing residual BASH_FUNC_\* environment variable: BASH_FUNC_my-cmd%%/,
      );
    }

    {
      const label = '6.4(posix_valid)';
      clearProbes();
      const res = await runViaLauncher({
        mode: 'posix_valid',
        cwd: repoDir,
        env: baseHostileEnv(),
        cmd: [REAL_BASH, '--', CI_LOCAL],
      });
      assert.equal(res.signal, null);
      assert.equal(res.code, 0, `${label} failed: stdout=${res.stdout}\nstderr=${res.stderr}`);
      assertNoHijack(label);
      assert.ok(!res.stdout.includes('error importing function definition'), res.stdout);
      assert.ok(!res.stderr.includes('error importing function definition'), res.stderr);
      assertProbesRan(label);
      assert.match(res.stdout, /OMADESIGN_SEC6_CARGO_PROBE_OK/);
      assert.match(res.stdout, /ALL STAGES PASSED/);
      assert.match(res.stderr, /no leaks found/);
    }

    // 6.5 Non-vacuous bootstrap_path() hardening:
    //     colon-HOME, LF/CR HOME, relative/empty PATH decoys, and LF-tainted PATH.
    const makeDecoys = (dir, hitsFile, tag, tools) => {
      fs.mkdirSync(dir, { recursive: true });
      for (const tool of tools) {
        writeExecutable(
          path.join(dir, tool),
          `#!${REAL_BASH}\n${JSON.stringify(REAL_PRINTF)} '%s_%s\\n' ${JSON.stringify(tag)} ${JSON.stringify(tool)} >> ${JSON.stringify(hitsFile)}\nexit 99\n`,
        );
      }
    };

    const decoyTools = ['cat', 'awk', 'python3', 'readlink', 'basename', 'git', 'gitleaks', 'cargo', 'node', 'bash'];

    // 6.5a Colon-HOME (`<colonDecoyDir>:tail`): both decoy dir and `<colonHome>/.local/bin` etc. exist.
    makeDecoys(colonDecoyDir, colonHits, 'COLON_DECOY', decoyTools);
    for (const sub of ['.local/bin', '.cargo/bin', '.vite-plus/bin', '.local/share/mise/shims']) {
      fs.mkdirSync(path.join(colonHome, sub), { recursive: true });
    }
    fs.rmSync(colonHits, { force: true });

    {
      const helpRes = await runViaLauncher({
        mode: 'clean',
        cwd: repoDir,
        env: baseHostileEnv({ HOME: colonHome }),
        cmd: [REAL_BASH, '--', CI_LOCAL, '--help'],
      });
      assert.equal(helpRes.signal, null);
      assert.equal(helpRes.code, 0, helpRes.stderr);
      assert.match(helpRes.stdout, /Usage: scripts\/ci-local\.sh/);
      assert.equal(helpRes.stderr, '');
      assert.ok(!fs.existsSync(colonHits), '6.5a colon-HOME --help executed decoy');

      clearProbes();
      const fullRes = await runViaLauncher({
        mode: 'clean',
        cwd: repoDir,
        env: baseHostileEnv({ HOME: colonHome }),
        cmd: [REAL_BASH, '--', CI_LOCAL],
      });
      assert.equal(fullRes.signal, null);
      assert.equal(fullRes.code, 0, `6.5a colon-HOME failed: stdout=${fullRes.stdout}\nstderr=${fullRes.stderr}`);
      assert.ok(!fs.existsSync(colonHits), '6.5a colon-HOME full run executed decoy');
      assertProbesRan('6.5a colon-HOME');
      assert.match(fullRes.stdout, /OMADESIGN_SEC6_CARGO_PROBE_OK/);
      assert.match(fullRes.stdout, /ALL STAGES PASSED/);
      assert.match(fullRes.stderr, /no leaks found/);
    }

    // 6.5b LF (`\n`) and CR (`\r`) HOME: real dirs containing `.local/bin` decoys.
    makeDecoys(path.join(lfHome, '.local', 'bin'), ctrlHits, 'LF_HOME_DECOY', decoyTools);
    makeDecoys(path.join(crHome, '.local', 'bin'), ctrlHits, 'CR_HOME_DECOY', decoyTools);
    fs.rmSync(ctrlHits, { force: true });

    for (const [tag, badHome] of [
      ['LF', lfHome],
      ['CR', crHome],
    ]) {
      const helpRes = await runViaLauncher({
        mode: 'clean',
        cwd: repoDir,
        env: baseHostileEnv({ HOME: badHome }),
        cmd: [REAL_BASH, '--', CI_LOCAL, '--help'],
      });
      assert.equal(helpRes.signal, null);
      assert.equal(helpRes.code, 0, `6.5b ${tag}-HOME --help failed: ${helpRes.stderr}`);
      assert.match(helpRes.stdout, /Usage: scripts\/ci-local\.sh/);
      assert.equal(helpRes.stderr, '');
      assert.ok(!fs.existsSync(ctrlHits), `6.5b ${tag}-HOME --help executed decoy`);

      const runRes = await runViaLauncher({
        mode: 'clean',
        cwd: repoDir,
        env: baseHostileEnv({ HOME: badHome }),
        cmd: [REAL_BASH, '--', CI_LOCAL],
      });
      assert.equal(runRes.signal, null);
      assert.equal(runRes.code, 1, `6.5b ${tag}-HOME run expected rc=1: ${runRes.stdout}${runRes.stderr}`);
      assert.equal(runRes.stdout, '');
      assert.match(runRes.stderr, /ERROR \[ci-local\]: refusing newline in HOME/);
      assert.ok(!fs.existsSync(ctrlHits), `6.5b ${tag}-HOME run executed decoy`);
      assert.ok(!fs.existsSync(path.join(badHome, '.cache')), `6.5b ${tag}-HOME must not create .cache`);
    }

    // 6.5c Relative/empty PATH decoys (`:.:./relbin:relbin:...:` and `PATH="." HOME=""` on --help).
    makeDecoys(relCwd, relHits, 'REL_CWD_DECOY', decoyTools);
    makeDecoys(relSub, relHits, 'REL_SUB_DECOY', decoyTools);
    fs.rmSync(relHits, { force: true });

    {
      const relPath = `:.:./relbin:relbin:${probeBin}:/usr/bin:/bin:`;
      const helpRes = await runViaLauncher({
        mode: 'clean',
        cwd: relCwd,
        env: baseHostileEnv({ PATH: relPath }),
        cmd: [REAL_BASH, '--', CI_LOCAL, '--help'],
      });
      assert.equal(helpRes.signal, null);
      assert.equal(helpRes.code, 0, helpRes.stderr);
      assert.match(helpRes.stdout, /Usage: scripts\/ci-local\.sh/);
      assert.equal(helpRes.stderr, '');
      assert.ok(!fs.existsSync(relHits), '6.5c relative-PATH --help executed decoy');

      clearProbes();
      const fullRes = await runViaLauncher({
        mode: 'clean',
        cwd: relCwd,
        env: baseHostileEnv({ PATH: relPath }),
        cmd: [REAL_BASH, '--', CI_LOCAL],
      });
      assert.equal(fullRes.signal, null);
      assert.equal(fullRes.code, 0, `6.5c relative-PATH failed: stdout=${fullRes.stdout}\nstderr=${fullRes.stderr}`);
      assert.ok(!fs.existsSync(relHits), '6.5c relative-PATH full run executed decoy');
      assertProbesRan('6.5c relative-PATH');
      assert.match(fullRes.stdout, /OMADESIGN_SEC6_CARGO_PROBE_OK/);
      assert.match(fullRes.stdout, /ALL STAGES PASSED/);
      assert.match(fullRes.stderr, /no leaks found/);

      // PATH="." + HOME="" must never export PATH="" (which searches CWD '.') before usage/cat.
      const emptyFallbackRes = await runViaLauncher({
        mode: 'clean',
        cwd: relCwd,
        env: { HOME: '', PATH: '.' },
        cmd: [REAL_BASH, '--', CI_LOCAL, '--help'],
      });
      assert.equal(emptyFallbackRes.signal, null);
      assert.equal(emptyFallbackRes.code, 0, emptyFallbackRes.stderr);
      assert.match(emptyFallbackRes.stdout, /Usage: scripts\/ci-local\.sh/);
      assert.equal(emptyFallbackRes.stderr, '');
      assert.ok(!fs.existsSync(relHits), '6.5c PATH=. HOME="" executed CWD decoy');
    }

    // 6.5d LF-tainted PATH with an absolute decoy dir BEFORE '\n' (proves pure-Bash colon loop
    //      drops the tainted entry without admitting absLfDecoyDir or truncating probeBin:/usr/bin:/bin).
    makeDecoys(absLfDecoyDir, lfPathHits, 'ABS_LF_DECOY', decoyTools);
    fs.rmSync(lfPathHits, { force: true });
    {
      clearProbes();
      const res = await runViaLauncher({
        mode: 'clean',
        cwd: repoDir,
        env: baseHostileEnv({
          PATH: `${absLfDecoyDir}\n/injected:${probeBin}:/usr/bin:/bin`,
          EXPECT_USR_BIN: '1',
        }),
        cmd: [REAL_BASH, '--', CI_LOCAL],
      });
      assert.equal(res.signal, null);
      assert.equal(res.code, 0, `6.5d LF-tainted PATH failed: stdout=${res.stdout}\nstderr=${res.stderr}`);
      assert.ok(!fs.existsSync(lfPathHits), '6.5d LF-tainted PATH executed absolute decoy');
      assertProbesRan('6.5d LF-tainted PATH');
      assert.match(res.stdout, /OMADESIGN_SEC6_CARGO_PROBE_OK/);
      assert.match(res.stdout, /ALL STAGES PASSED/);
      assert.match(res.stderr, /no leaks found/);
    }

    // 6.6 Scratch hygiene across tmpDir, homeDir/.cache, and colonHome/.cache.
    assert.deepEqual(fs.readdirSync(tmpDir), [], `6.6 tmpDir leaked entries: ${fs.readdirSync(tmpDir)}`);
    const homeCache = path.join(homeDir, '.cache');
    if (fs.existsSync(homeCache)) {
      assert.deepEqual(fs.readdirSync(homeCache), [], `6.6 homeDir/.cache leaked entries`);
    }
    const colonCache = path.join(colonHome, '.cache');
    assert.ok(fs.existsSync(colonCache), '6.6 expected colonHome/.cache to be created during fallback');
    assert.deepEqual(fs.readdirSync(colonCache), [], `6.6 colonHome/.cache leaked entries`);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

const GUARDED_RUNNER_PY = `
import json, os, subprocess, sys

cfg = json.loads(sys.argv[1])
close_fds_list = [int(x) for x in cfg.get("closeFds", [])]

def _preexec():
    for fd in close_fds_list:
        try:
            os.close(fd)
        except OSError:
            pass

proc = subprocess.run(
    cfg["cmd"],
    cwd=cfg["cwd"],
    env=cfg["env"],
    stdin=None if 0 in close_fds_list else subprocess.DEVNULL,
    close_fds=True,
    preexec_fn=_preexec if close_fds_list else None,
)
if proc.returncode < 0:
    os.kill(os.getpid(), -proc.returncode)
sys.exit(proc.returncode)
`;

function runGuarded({ cmd, cwd, env, closeFds = [], timeoutMs = 15000 }) {
  return new Promise((resolve) => {
    const payload = JSON.stringify({ cmd, cwd, env, closeFds });
    const child = spawn(REAL_PYTHON3, ['-I', '-B', '-c', GUARDED_RUNNER_PY, payload], {
      cwd,
      env: { PATH: '/usr/bin:/bin', LANG: 'C.UTF-8', LC_ALL: 'C.UTF-8' },
      detached: true,
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    const outChunks = [];
    const errChunks = [];
    let timedOut = false;
    child.stdout.on('data', (c) => outChunks.push(c));
    child.stderr.on('data', (c) => errChunks.push(c));
    const timer = setTimeout(() => {
      timedOut = true;
      try {
        process.kill(-child.pid, 'SIGKILL');
      } catch {
        // already exited
      }
    }, timeoutMs);
    child.on('close', (code, signal) => {
      clearTimeout(timer);
      resolve({
        code,
        signal,
        timedOut,
        stdout: Buffer.concat(outChunks).toString('utf8'),
        stderr: Buffer.concat(errChunks).toString('utf8'),
      });
    });
  });
}

const GUARDED_EPIPE_RUNNER_PY = `
import json, os, signal, subprocess, sys

cfg = json.loads(sys.argv[1])
r_fd, w_fd = os.pipe()
os.close(r_fd)

def _preexec():
    signal.signal(signal.SIGPIPE, signal.SIG_IGN)

try:
    proc = subprocess.Popen(
        cfg["cmd"],
        cwd=cfg["cwd"],
        env=cfg["env"],
        stdin=subprocess.DEVNULL,
        stderr=w_fd,
        close_fds=True,
        preexec_fn=_preexec,
    )
    os.close(w_fd)
    w_fd = -1
    rc = proc.wait()
finally:
    if w_fd >= 0:
        os.close(w_fd)
if rc < 0:
    os.kill(os.getpid(), -rc)
sys.exit(rc)
`;

function runGuardedEpipe({ cmd, cwd, env, timeoutMs = 15000 }) {
  return new Promise((resolve) => {
    const payload = JSON.stringify({ cmd, cwd, env });
    const child = spawn(REAL_PYTHON3, ['-I', '-B', '-c', GUARDED_EPIPE_RUNNER_PY, payload], {
      cwd,
      env: { PATH: '/usr/bin:/bin', LANG: 'C.UTF-8', LC_ALL: 'C.UTF-8' },
      detached: true,
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    const outChunks = [];
    const errChunks = [];
    let timedOut = false;
    child.stdout.on('data', (c) => outChunks.push(c));
    child.stderr.on('data', (c) => errChunks.push(c));
    const timer = setTimeout(() => {
      timedOut = true;
      try {
        process.kill(-child.pid, 'SIGKILL');
      } catch {
        // already exited
      }
    }, timeoutMs);
    child.on('close', (code, signal) => {
      clearTimeout(timer);
      resolve({
        code,
        signal,
        timedOut,
        stdout: Buffer.concat(outChunks).toString('utf8'),
        stderr: Buffer.concat(errChunks).toString('utf8'),
      });
    });
  });
}

function makeDecoyDir(dir, hitsFile, tag, tools) {
  fs.mkdirSync(dir, { recursive: true });
  for (const tool of tools) {
    writeExecutable(
      path.join(dir, tool),
      `#!${REAL_BASH}\n${JSON.stringify(REAL_PRINTF)} '%s:%s\\n' ${JSON.stringify(tag)} ${JSON.stringify(tool)} >> ${JSON.stringify(hitsFile)}\nexit 98\n`,
    );
  }
}

test('ci-local.sh fleet-ci ae172bd1 + BASH_FUNC_break%% rollout hardening: FD-2/EBADF/120, shim/tool decoys, lstat(/sym/.), bash_source_fullpath $0, post-mktemp, env scrub, and two-way signal storm', { concurrency: 2 }, async (t) => {
  await Promise.all([
    t.test('ae172bd1 structural invariants, BASH_FUNC_break%% closure, Bash 5.3 2>&- true EBADF + exact Python exit codes (no CPython 120), and 1>&- stderr survival', async () => {
      const src = fs.readFileSync(CI_LOCAL, 'utf8');
      const lines = src.split('\n');

      const unsetLine = lines.find((l) => l.startsWith('unset -f -- ')) || '';
      assert.match(unsetLine, /\bexec\b/, `pre-set unset -f must include exec: ${unsetLine}`);
      assert.match(unsetLine, /\s:\s/, `pre-set unset -f must include ':' : ${unsetLine}`);
      assert.match(unsetLine, /\bbreak\b/, `pre-set unset -f must include break: ${unsetLine}`);

      const setLine = lines.find((l) => l.startsWith('set +o posix')) || '';
      for (const opt of ['+o errexit', '+o nounset', '+o pipefail']) {
        assert.ok(setLine.includes(opt), `pre-set set +o missing ${opt}: ${setLine}`);
      }

      const preUnsetVLine = lines.find((l) => l.startsWith('builtin unset -v -- POSIXLY_CORRECT')) || '';
      for (const v of [
        'GLOBIGNORE', 'FUNCNEST', 'EXECIGNORE',
        '_fleet_ci_fd0', '_fleet_ci_fd1', '_fleet_ci_fd2', '_fleet_ci_fd2_closed',
        '_fleet_ci_fn', '_fleet_ci_env', '_fleet_ci_env_bin',
      ]) {
        assert.ok(preUnsetVLine.includes(v), `pre-set unset -v missing ${v}: ${preUnsetVLine}`);
      }

      const unsetFIdx = src.indexOf('unset -f -- ');
      const setOIdx = src.indexOf('set +o posix');
      const preUnsetVIdx = src.indexOf('builtin unset -v -- POSIXLY_CORRECT');
      const shoptIdx = src.indexOf('builtin shopt -u ');
      const fd2InitIdx = src.indexOf('_fleet_ci_fd2_closed=0');
      const fdinfoIdx = src.indexOf('/proc/self/fdinfo/2');
      const xtraceIdx = src.indexOf('if [[ -n "${BASH_XTRACEFD+x}" ]]');
      const compgenDoneIdx = src.indexOf('done < <(builtin compgen -A function || builtin true)');
      const compgenUnsetFnIdx = src.indexOf('builtin unset -v -- _fleet_ci_fn\n', compgenDoneIdx);
      const exportNoIfsIdx = src.indexOf('builtin export -n -- IFS 2>/dev/null || builtin true');
      const ifsResetIdx = src.indexOf("IFS=$' \\t\\n'");
      const setStrictIdx = src.indexOf('builtin set -euo pipefail');
      const envCheckIdx = src.indexOf('_fleet_ci_env_bin=""');
      const envDoneIdx = src.indexOf('done < <("$_fleet_ci_env_bin" -0)');
      const envWaitIdx = src.indexOf('builtin wait "$!"', envDoneIdx);
      const execCloseIdx = src.indexOf('if (( _fleet_ci_fd2_closed == 1 )); then\n  exec 2>&-\nfi');
      const startupEndIdx = src.indexOf('builtin unset -v -- _fleet_ci_env _fleet_ci_env_bin _fleet_ci_fn _fleet_ci_fd2_closed');

      const orderedIndices = [
        ['unset -f', unsetFIdx],
        ['set +o', setOIdx],
        ['pre-unset -v', preUnsetVIdx],
        ['shopt -u', shoptIdx],
        ['_fleet_ci_fd2_closed=0', fd2InitIdx],
        ['/proc/self/fdinfo/2', fdinfoIdx],
        ['BASH_XTRACEFD', xtraceIdx],
        ['compgen done', compgenDoneIdx],
        ['unset _fleet_ci_fn', compgenUnsetFnIdx],
        ['export -n -- IFS', exportNoIfsIdx],
        ['IFS reset', ifsResetIdx],
        ['set -euo pipefail', setStrictIdx],
        ['env -0 init', envCheckIdx],
        ['env -0 done', envDoneIdx],
        ['env -0 wait', envWaitIdx],
        ['exec 2>&-', execCloseIdx],
        ['startup end unset', startupEndIdx],
      ];
      for (let i = 0; i < orderedIndices.length; i++) {
        assert.ok(orderedIndices[i][1] > 0, `Missing startup block: ${orderedIndices[i][0]}`);
        if (i > 0) {
          assert.ok(
            orderedIndices[i][1] > orderedIndices[i - 1][1],
            `Startup ordering violated: ${orderedIndices[i - 1][0]} must precede ${orderedIndices[i][0]}`,
          );
        }
      }

      const shoptLine = src.slice(shoptIdx, src.indexOf('\n', shoptIdx));
      for (const opt of [
        'cdable_vars', 'assoc_expand_once', 'array_expand_once',
        'varredir_close', 'bash_source_fullpath',
        'compat31', 'compat32', 'compat40', 'compat41', 'compat42', 'compat43', 'compat44',
      ]) {
        assert.ok(shoptLine.includes(opt), `pre-FD-save shopt -u missing ${opt}: ${shoptLine}`);
      }

      const fd2DetectBlock = src.slice(fd2InitIdx, xtraceIdx);
      assert.ok(fd2DetectBlock.includes('(8#"$_fleet_ci_env" & 3) == 0'), 'fdinfo/2 check must test O_RDONLY (flags & 3 == 0)');
      assert.ok(fd2DetectBlock.includes('builtin break'), 'fdinfo/2 loop must use builtin break');
      assert.doesNotMatch(fd2DetectBlock, /(^|[^a-zA-Z0-9_])(?<!builtin )break\b/m, 'fdinfo/2 loop must contain zero bare break');

      const fd2ProbeLines = lines.filter((l) => l.includes('9>&2'));
      assert.equal(fd2ProbeLines.length, 2, `Expected exactly 2 9>&2 probes, got ${fd2ProbeLines.length}`);
      for (const pl of fd2ProbeLines) {
        assert.ok(!pl.includes('2>/dev/null'), `9>&2 probe must never redirect 2>/dev/null: ${pl}`);
      }

      const xtraceBlock = src.slice(xtraceIdx, src.indexOf('\nfi\n', xtraceIdx) + 4);
      for (const token of [
        '9<&0', '9>&1', '9>&2',
        'if (( _fleet_ci_fd2_closed == 0 )) && { builtin true 9>&2; }; then exec {_fleet_ci_fd2}>&2; fi',
        'exec {_fleet_ci_fd0}<&0', 'exec {_fleet_ci_fd1}>&1', 'exec {_fleet_ci_fd2}>&2',
      ]) {
        assert.ok(xtraceBlock.includes(token), `BASH_XTRACEFD block missing ${token}`);
      }
      assert.ok(!xtraceBlock.includes('builtin exec'), 'BASH_XTRACEFD block must use plain exec, never builtin exec');

      const compgenIdx = src.indexOf('builtin compgen -A function');
      assert.ok(compgenIdx > 0);
      const compgenTail = src.slice(compgenIdx, compgenIdx + 160);
      assert.match(compgenTail, /builtin wait "\$!"/, 'compgen -A function must be reaped with builtin wait "$!"');

      const envCheckBlock = src.slice(envCheckIdx, startupEndIdx);
      for (const token of [
        '/usr/bin/env', '/bin/env', 'builtin type -P -- env', 'builtin wait "$!"',
        '>&2 || builtin true', 'exec 2>&-',
      ]) {
        assert.ok(envCheckBlock.includes(token), `residual BASH_FUNC_* env check missing ${token}`);
      }

      // Extract shell-only lines (outside heredocs) and PY heredocs for strict structural audits.
      const shellLinesAfterStartup = [];
      const pyHeredocs = [];
      let inHeredocEnd = null;
      let curPy = null;
      const startupEndLineIdx = src.slice(0, startupEndIdx).split('\n').length;
      for (let i = 0; i < lines.length; i++) {
        const ln = lines[i];
        if (inHeredocEnd !== null) {
          if (ln === inHeredocEnd) {
            if (curPy !== null) {
              pyHeredocs.push(curPy.join('\n'));
              curPy = null;
            }
            inHeredocEnd = null;
          } else if (curPy !== null) {
            curPy.push(ln);
          }
          continue;
        }
        const hdMatch = ln.match(/<<'([A-Z_]+)'\s*$/);
        if (hdMatch) {
          inHeredocEnd = hdMatch[1];
          if (hdMatch[1] === 'PY') curPy = [];
        }
        if (i >= startupEndLineIdx) {
          shellLinesAfterStartup.push({ lineNo: i + 1, text: ln });
        }
        // Check EVERY shell >&2 line (matching fleet-ci Section 9e: excluding comments, 9>&2, {_fleet_ci_fd2}>&2, 2>&1, 2>&-)
        const trimmed = ln.trim();
        if (
          !trimmed.startsWith('#') &&
          trimmed.includes('>&2') &&
          !/\b9>&2\b|\{_fleet_ci_fd2\}>&2|2>&1|2>&-/.test(trimmed)
        ) {
          assert.match(
            trimmed,
            /\|\|\s*(builtin\s+)?true\b/,
            `Line ${i + 1} has unguarded >&2 diagnostic: ${trimmed}`,
          );
        }
      }

      // Zero post-startup process substitutions (<( or >() and zero inline python -c invocations anywhere in shell lines
      for (const { lineNo, text } of shellLinesAfterStartup) {
        const trimmed = text.trim();
        if (trimmed.startsWith('#')) continue;
        assert.doesNotMatch(trimmed, /[<>]\(/, `Post-startup process substitution at line ${lineNo}: ${trimmed}`);
        assert.doesNotMatch(trimmed, /\b(python3?|PYTHON_BIN|PYTHON3_BIN)\b[^\n]*\s-c\b/, `Unexpected inline python -c at line ${lineNo}: ${trimmed}`);
      }

      // Every inline Python heredoc (exactly 2: validate_dir_py & copy_for_scan_batch) must use direct os.write(2, ...),
      // contain ZERO sys.stderr references, and install the 3fed0a7 warnings.showwarning direct-FD-2 hook.
      assert.equal(pyHeredocs.length, 2, `Expected exactly 2 PY heredocs, found ${pyHeredocs.length}`);
      for (let idx = 0; idx < pyHeredocs.length; idx++) {
        const py = pyHeredocs[idx];
        assert.ok(py.includes('os.write(2,'), `PY heredoc #${idx + 1} missing direct os.write(2, ...)`);
        assert.ok(!py.includes('sys.stderr'), `PY heredoc #${idx + 1} must contain zero sys.stderr references`);
        assert.ok(py.includes('import warnings'), `PY heredoc #${idx + 1} missing import warnings`);
        assert.ok(py.includes('warnings.showwarning = _showwarning'), `PY heredoc #${idx + 1} missing warnings.showwarning = _showwarning hook`);
        assert.ok(py.includes('err_write(warnings.formatwarning('), `PY heredoc #${idx + 1} missing err_write(warnings.formatwarning(...)) hook`);
      }

      // validate_dir_py mode=dir '..' symlink-traversal closure (absolute '..' + relative seen_non_dotdot)
      assert.ok(
        pyHeredocs[0].includes('if ".." in parts:') && pyHeredocs[0].includes('seen_non_dotdot'),
        'validate_dir_py missing mode=dir .. symlink-traversal closure',
      );

      // Post-startup static scrub covers _mk_canon and _fleet_ci_fn/_env/_env_bin; GIT_BIN /*/* guard present
      const postScrubIdx = src.indexOf('builtin unset -v -- CDPATH');
      assert.ok(postScrubIdx > startupEndIdx, 'missing post-startup static builtin unset -v scrub');
      const postScrubBlock = src.slice(postScrubIdx, src.indexOf('for _ci_var in', postScrubIdx));
      for (const v of ['_mk_dir', '_mk_rc', '_mk_canon', '_py_rc', '_fleet_ci_fn', '_fleet_ci_env', '_fleet_ci_env_bin']) {
        assert.ok(postScrubBlock.includes(v), `post-startup static scrub missing ${v}`);
      }
      assert.ok(src.includes('[[ -n "$GIT_BIN" && "$GIT_BIN" == /*/* ]]'), 'missing GIT_BIN /*/* guard in run_gitleaks_git');

      // is_valid_nonshim_bin dot/dotdot check, INVOKED_SCRIPT $0 guard, direct-child + _mk_canon + bidirectional _mk_dir checks, hoisted bootstrap_path
      assert.ok(src.includes('[[ "${p_norm}/" != *"/./"* && "${p_norm}/" != *"/../"* ]] || return 1'), 'is_valid_nonshim_bin missing /./ and /../ guard');
      assert.ok(src.includes('INVOKED_SCRIPT="${0:-}"'), 'missing INVOKED_SCRIPT $0 guard');
      assert.ok(src.includes('[[ "$INVOKED_DIR" == "$SCRIPT_DIR" ]]'), 'missing INVOKED_DIR == SCRIPT_DIR guard');
      assert.ok(src.includes('!= "$cache_canon/omadesign-ci-tmp."?*'), 'missing direct-child post-mktemp check for CI_TMPDIR');
      assert.ok(src.includes('!= "$BASE_TMPDIR/omadesign-ci-work."?*'), 'missing direct-child post-mktemp check for CI_WORK');
      assert.equal(
        (src.match(/_mk_canon="\$\(validate_dir_py tmpdir "\$_mk_dir"/g) || []).length,
        2,
        'expected exact count === 2 for _mk_canon validate_dir_py tmpdir checks (CI_TMPDIR & CI_WORK)',
      );
      assert.equal(
        (src.match(/\|\| "\$REPO_DIR" == "\$_mk_dir\/"\*/g) || []).length,
        2,
        'expected exact count === 2 for bidirectional _mk_dir repo-overlap checks (CI_TMPDIR & CI_WORK)',
      );

      const bootCallIdx = src.indexOf('\nbootstrap_path\n');
      const cliLoopIdx = src.indexOf('while (( $# > 0 )); do');
      assert.ok(bootCallIdx > 0 && cliLoopIdx > bootCallIdx, 'bootstrap_path must be hoisted before CLI parsing');

      const cleanupIdx = src.indexOf('cleanup() {');
      assert.ok(cleanupIdx > 0);
      const cleanupBody = src.slice(cleanupIdx, cleanupIdx + 350);
      const trapIdx = cleanupBody.indexOf("trap '' INT TERM HUP");
      const setPlusEIdx = cleanupBody.indexOf('set +e');
      const doneIdx = cleanupBody.indexOf('CLEANUP_DONE=1');
      assert.ok(trapIdx > 0 && setPlusEIdx > 0 && doneIdx > trapIdx && doneIdx > setPlusEIdx,
        'cleanup() must mask trap INT/TERM/HUP and set +e strictly before CLEANUP_DONE=1');
      const onSigIdx = src.indexOf('on_signal() {');
      assert.ok(onSigIdx > 0);
      const onSigBody = src.slice(onSigIdx, onSigIdx + 220);
      assert.ok(onSigBody.includes("trap '' INT TERM HUP") && onSigBody.includes('set +e'), 'on_signal() must mask signals and set +e');
      assert.ok(src.includes('"${FIND_BIN:-/usr/bin/find}" "$d"'), 'safe_rm_dir() must use "${FIND_BIN:-/usr/bin/find}"');
      assert.doesNotMatch(src, /\btrap\s+-\s+.*\b(INT|TERM|HUP)\b/, 'must never reset INT/TERM/HUP traps with trap -');

      // Behavioral tests: BASH_FUNC_break%% hijack + Bash 5.3 positive controls + true EBADF FD-2 probes + exact exit codes (never 120) + 1>&-
      await withFixture(async ({ root, homeDir, tmpDir, binDir, repoDir }) => {
        const emptyHome = path.join(root, 'empty-home');
        fs.mkdirSync(emptyHome, { recursive: true });

        // 1) BASH_FUNC_break%% hijack positive control + hardened ci-local.sh (open FD 2 & 2>&-)
        const breakHit = path.join(root, 'break.hit');
        const breakProbe = path.join(root, 'unhardened-break-probe.sh');
        writeExecutable(
          breakProbe,
          `#!${REAL_BASH}
POSIXLY_CORRECT=1
unset -f -- unset builtin command compgen read set true : shopt export exec 2>/dev/null || :
set +o posix +o errexit +o nounset +o pipefail
while IFS=$' \\t' builtin read -r a b c; do
  if [[ "$a" == "flags:" ]]; then
    break
  fi
done < /proc/self/fdinfo/2
`,
        );
        fs.rmSync(breakHit, { force: true });
        const breakCtrl = await runGuarded({
          cmd: [REAL_BASH, '--', breakProbe],
          cwd: root,
          env: {
            PATH: '/usr/bin:/bin',
            'BASH_FUNC_break%%': `() { ${REAL_PRINTF} 'BREAK_HIJACKED\\n' >> '${breakHit}'; }`,
          },
        });
        assert.equal(breakCtrl.timedOut, false);
        assert.ok(fs.existsSync(breakHit) && fs.readFileSync(breakHit, 'utf8').includes('BREAK_HIJACKED'),
          'Positive control expected bare break in /proc/self/fdinfo/2 loop to be hijacked by BASH_FUNC_break%%');

        for (const closeFds of [[], [2]]) {
          fs.rmSync(breakHit, { force: true });
          const helpBreak = await runGuarded({
            cmd: [REAL_BASH, '--', CI_LOCAL, '--help'],
            cwd: repoDir,
            env: {
              HOME: emptyHome,
              PATH: '/usr/bin:/bin',
              LANG: 'C.UTF-8',
              LC_ALL: 'C.UTF-8',
              'BASH_FUNC_break%%': `() { ${REAL_PRINTF} 'BREAK_HIJACKED\\n' >> '${breakHit}'; }`,
            },
            closeFds,
          });
          assert.equal(helpBreak.timedOut, false);
          assert.equal(helpBreak.code, 0, `BASH_FUNC_break%% --help (close=${closeFds}) failed: ${helpBreak.stderr}`);
          assert.ok(!fs.existsSync(breakHit), `ci-local.sh --help (close=${closeFds}) executed BASH_FUNC_break%%!`);

          fs.rmSync(breakHit, { force: true });
          const fullBreak = await runGuarded({
            cmd: [REAL_BASH, '--', CI_LOCAL],
            cwd: repoDir,
            env: buildCleanEnv({
              homeDir,
              tmpDir,
              binDir,
              repoDir,
              extra: {
                'BASH_FUNC_break%%': `() { ${REAL_PRINTF} 'BREAK_HIJACKED\\n' >> '${breakHit}'; }`,
              },
            }),
            closeFds,
            timeoutMs: 25000,
          });
          assert.equal(fullBreak.timedOut, false);
          assert.equal(fullBreak.code, 0, `BASH_FUNC_break%% full run (close=${closeFds}) failed: ${fullBreak.stdout}\n${fullBreak.stderr}`);
          assert.ok(!fs.existsSync(breakHit), `ci-local.sh full run (close=${closeFds}) executed BASH_FUNC_break%%!`);
          assert.match(fullBreak.stdout, /ALL STAGES PASSED/);
        }

        // 2) Bash >= 5.3 positive controls (varredir_close/bash_source_fullpath, bare unset BASH_XTRACEFD, and unhardened 2>&- FD-2 leak)
        const verOut = execFileSync(REAL_BASH, ['-c', 'printf "%s.%s\\n" "${BASH_VERSINFO[0]}" "${BASH_VERSINFO[1]}"'], {
          encoding: 'utf8',
          env: { PATH: '/usr/bin:/bin' },
        }).trim();
        const [bashMajor, bashMinor] = verOut.split('.').map(Number);
        if (bashMajor > 5 || (bashMajor === 5 && bashMinor >= 3)) {
          const shoptCtrl = await runGuarded({
            cmd: [REAL_BASH, '-c', 'shopt -q varredir_close && echo VR_ON; shopt -q bash_source_fullpath && echo BSF_ON'],
            cwd: root,
            env: { PATH: '/usr/bin:/bin', BASHOPTS: 'varredir_close:bash_source_fullpath' },
          });
          assert.equal(shoptCtrl.code, 0, shoptCtrl.stderr);
          assert.match(shoptCtrl.stdout, /VR_ON/);
          assert.match(shoptCtrl.stdout, /BSF_ON/);

          const drop1 = await runGuarded({
            cmd: [REAL_BASH, '-c', 'builtin unset -v -- BASH_XTRACEFD; echo LOST_STDOUT'],
            cwd: root,
            env: { PATH: '/usr/bin:/bin', BASH_XTRACEFD: '1' },
            closeFds: [2],
          });
          assert.notEqual(drop1.code, 0);
          assert.equal(drop1.stdout, '');

          const drop2 = await runGuarded({
            cmd: [REAL_BASH, '-c', 'builtin unset -v -- BASH_XTRACEFD; echo LOST_STDERR >&2'],
            cwd: root,
            env: { PATH: '/usr/bin:/bin', BASH_XTRACEFD: '2' },
            closeFds: [1],
          });
          assert.notEqual(drop2.code, 0);
          assert.equal(drop2.stderr, '');

          // Positive control: unhardened Bash 5.3 script with procsub under 2>&- leaves FD 2 OPEN (O_RDONLY script or pipe:)
          const leakScript = path.join(root, 'unhardened-fd2-leak.sh');
          writeExecutable(
            leakScript,
            `#!${REAL_BASH}
while IFS= read -r _x; do :; done < <(printf 'ok\\n')
${JSON.stringify(REAL_PYTHON3)} -I -B -c '
import fcntl, os
fcntl.fcntl(2, fcntl.F_GETFD)
print("FD2_LEAKED:" + os.readlink("/proc/self/fd/2"))
'
`,
          );
          const leakCtrl = await runGuarded({
            cmd: [REAL_BASH, '--', leakScript],
            cwd: root,
            env: { PATH: '/usr/bin:/bin' },
            closeFds: [2],
          });
          assert.equal(leakCtrl.code, 0, `Bash 5.3 unhardened 2>&- leak control failed: ${leakCtrl.stdout}`);
          assert.match(leakCtrl.stdout, /FD2_LEAKED:/, 'Expected Bash 5.3 unhardened script+procsub under 2>&- to leave FD 2 open');
        }

        // 3) Direct #!python3 probes (NO intermediate bash wrapper) proving TRUE closed EBADF FD 2 + failed readlink + clean FDs 3..1023
        const catPyBin = path.join(root, 'cat-py-fd2-bin');
        const catPyRan = path.join(root, 'cat-py-fd2.ran');
        fs.mkdirSync(catPyBin, { recursive: true });
        writeExecutable(
          path.join(catPyBin, 'cat'),
          `#!${REAL_PYTHON3}
import fcntl, os, sys
if "IFS" in os.environ:
    sys.exit(96)
if sys.stderr is not None:
    sys.exit(91)
try:
    fcntl.fcntl(2, fcntl.F_GETFD)
    sys.exit(92)
except OSError:
    pass
try:
    os.readlink("/proc/self/fd/2")
    sys.exit(94)
except OSError:
    pass
for fd in range(3, 1024):
    try:
        fcntl.fcntl(fd, fcntl.F_GETFD)
        sys.exit(93)
    except OSError:
        pass
with open(${JSON.stringify(catPyRan)}, "wb"):
    pass
os.execv(${JSON.stringify(REAL_CAT)}, [${JSON.stringify(REAL_CAT)}] + sys.argv[1:])
`,
        );

        for (const xfd of ['1', '2']) {
          fs.rmSync(catPyRan, { force: true });
          const helpRes = await runGuarded({
            cmd: [REAL_BASH, '--', CI_LOCAL, '--help'],
            cwd: repoDir,
            env: {
              HOME: emptyHome,
              PATH: `${catPyBin}:/usr/bin:/bin`,
              LANG: 'C.UTF-8',
              LC_ALL: 'C.UTF-8',
              IFS: 'a:e:',
              SHELLOPTS: 'errexit:nounset:pipefail:allexport:noclobber:noglob',
              BASHOPTS: 'varredir_close:bash_source_fullpath:cdable_vars',
              BASH_XTRACEFD: xfd,
            },
            closeFds: [2],
          });
          assert.equal(helpRes.timedOut, false);
          assert.equal(helpRes.code, 0, `2>&- xfd=${xfd} --help failed: ${helpRes.stdout}`);
          assert.ok(fs.existsSync(catPyRan), `2>&- xfd=${xfd} direct #!python3 cat FD-2 probe did not run`);
          assert.match(helpRes.stdout, /Usage: scripts\/ci-local\.sh/);
        }

        // Direct #!python3 cargo probe on full CI run under 2>&- + BOTH BASH_XTRACEFD=1 and BASH_XTRACEFD=2
        const cargoPyBin = path.join(root, 'cargo-py-fd2-bin');
        const cargoPyLog = path.join(root, 'cargo-py-fd2.log');
        createStubToolchain(cargoPyBin, { includeInkscape: true, includeCargo: false });
        const metaJsonStr = JSON.stringify({
          workspace_members: WORKSPACE_CRATES.map((n) => `${n} 0.6.10 (path+file:///repo)`),
          packages: WORKSPACE_CRATES.map((n) => ({ name: n, id: `${n} 0.6.10 (path+file:///repo)` })),
        });
        writeExecutable(
          path.join(cargoPyBin, 'cargo'),
          `#!${REAL_PYTHON3}
import fcntl, os, sys
if "IFS" in os.environ:
    sys.exit(96)
a1 = sys.argv[1] if len(sys.argv) > 1 else ""
a2 = sys.argv[2] if len(sys.argv) > 2 else ""
if a1 == "--version":
    try:
        os.write(2, b"x")
        sys.exit(95)
    except OSError:
        pass
    with open(${JSON.stringify(cargoPyLog)}, "a", encoding="utf-8") as lf:
        lf.write(f"{a1}\\n")
elif a2 != "--version":
    if sys.stderr is not None:
        sys.exit(91)
    try:
        fcntl.fcntl(2, fcntl.F_GETFD)
        sys.exit(92)
    except OSError:
        pass
    try:
        os.readlink("/proc/self/fd/2")
        sys.exit(94)
    except OSError:
        pass
    with open(${JSON.stringify(cargoPyLog)}, "a", encoding="utf-8") as lf:
        lf.write(f"{a1}\\n")
for fd in range(3, 1024):
    try:
        fcntl.fcntl(fd, fcntl.F_GETFD)
        sys.exit(93)
    except OSError:
        pass
if a1 == "--version":
    print("cargo 1.90.0-pyprobe")
elif a1 == "clippy" and a2 == "--version":
    print("clippy 0.1.90-pyprobe")
elif a1 == "metadata":
    print(${JSON.stringify(metaJsonStr)})
elif a1 == "clippy" and "--message-format=json" in sys.argv[2:]:
    print('{"reason":"build-finished","success":true}')
sys.exit(0)
`,
        );

        for (const xfd of ['1', '2']) {
          fs.rmSync(cargoPyLog, { force: true });
          const fullFd2 = await runGuarded({
            cmd: [REAL_BASH, '--', CI_LOCAL],
            cwd: repoDir,
            env: buildCleanEnv({
              homeDir,
              tmpDir,
              binDir: cargoPyBin,
              repoDir,
              extra: {
                IFS: 'a:e:',
                SHELLOPTS: 'errexit:nounset:pipefail:allexport:noclobber:noglob',
                BASHOPTS: 'varredir_close:bash_source_fullpath',
                BASH_XTRACEFD: xfd,
              },
            }),
            closeFds: [2],
            timeoutMs: 25000,
          });
          assert.equal(fullFd2.timedOut, false);
          assert.equal(fullFd2.code, 0, `2>&- xfd=${xfd} full run failed: ${fullFd2.stdout}`);
          assert.match(fullFd2.stdout, /ALL STAGES PASSED/);
          const seenCmds = new Set(fs.readFileSync(cargoPyLog, 'utf8').trim().split('\n').filter(Boolean));
          for (const expectedCmd of ['--version', 'metadata', 'clippy', 'test']) {
            assert.ok(seenCmds.has(expectedCmd), `2>&- xfd=${xfd} cargo FD-2 probe missing '${expectedCmd}': ${[...seenCmds]}`);
          }
          assert.deepEqual(fs.readdirSync(tmpDir), [], `2>&- xfd=${xfd} leaked tmpDir entries`);
        }

        // 4) Closed FD 2 (2>&-) + SHELLOPTS=errexit exact exit-code preservation (never CPython 120!)
        {
          const bogusRes = await runGuarded({
            cmd: [REAL_BASH, '--', CI_LOCAL, '--bogus-flag'],
            cwd: repoDir,
            env: buildCleanEnv({ homeDir: emptyHome, tmpDir, binDir, repoDir, extra: { SHELLOPTS: 'errexit' } }),
            closeFds: [2],
          });
          assert.equal(bogusRes.code, 2, `2>&- --bogus-flag expected die_usage rc=2, got ${bogusRes.code}`);

          const conflictRes = await runGuarded({
            cmd: [REAL_BASH, '--', CI_LOCAL, '--strict', '--skip-gitleaks'],
            cwd: repoDir,
            env: buildCleanEnv({ homeDir: emptyHome, tmpDir, binDir, repoDir, extra: { SHELLOPTS: 'errexit' } }),
            closeFds: [2],
          });
          assert.equal(conflictRes.code, 1, `2>&- --strict --skip-gitleaks expected die rc=1, got ${conflictRes.code}`);

          const rootHomeRes = await runGuarded({
            cmd: [REAL_BASH, '--', CI_LOCAL],
            cwd: repoDir,
            env: buildCleanEnv({ homeDir: '/', tmpDir, binDir, repoDir, extra: { SHELLOPTS: 'errexit' } }),
            closeFds: [2],
          });
          assert.equal(rootHomeRes.code, 1, `2>&- HOME=/ validate_dir_py expected rc=1 (not CPython 120!), got ${rootHomeRes.code}`);

          const roCacheHome = path.join(root, 'ro-cache-home');
          fs.mkdirSync(path.join(roCacheHome, '.cache'), { recursive: true, mode: 0o700 });
          fs.chmodSync(path.join(roCacheHome, '.cache'), 0o500);
          try {
            const roCacheRes = await runGuarded({
              cmd: [REAL_BASH, '--', CI_LOCAL],
              cwd: repoDir,
              env: buildCleanEnv({ homeDir: roCacheHome, tmpDir: undefined, binDir, repoDir, extra: { SHELLOPTS: 'errexit' } }),
              closeFds: [2],
            });
            assert.equal(roCacheRes.code, 1, `2>&- 0500 HOME/.cache validate_dir_py expected rc=1 (not CPython 120!), got ${roCacheRes.code}`);
          } finally {
            fs.chmodSync(path.join(roCacheHome, '.cache'), 0o700);
          }

          const nestedDir = path.join(repoDir, 'fd2_nested_ov');
          fs.mkdirSync(nestedDir, { recursive: true });
          fs.writeFileSync(path.join(nestedDir, '.gitleaks.toml'), '[allowlist]\n');
          try {
            const nestedRes = await runGuarded({
              cmd: [REAL_BASH, '--', CI_LOCAL],
              cwd: repoDir,
              env: buildCleanEnv({ homeDir, tmpDir, binDir, repoDir, extra: { SHELLOPTS: 'errexit' } }),
              closeFds: [2],
            });
            assert.equal(nestedRes.code, 1, `2>&- nested .gitleaks.toml expected rc=1, got ${nestedRes.code}`);
            assert.match(nestedRes.stdout, /=== \[ci-local\] gitleaks override preflight ===/);
          } finally {
            fs.rmSync(nestedDir, { recursive: true, force: true });
          }

          const stagedIgn = path.join(repoDir, '.gitleaksignore');
          fs.writeFileSync(stagedIgn, 'fake:fp:1\n');
          await gitCmd(repoDir, 'add', '-f', '.gitleaksignore');
          fs.unlinkSync(stagedIgn);
          try {
            const stagedRes = await runGuarded({
              cmd: [REAL_BASH, '--', CI_LOCAL],
              cwd: repoDir,
              env: buildCleanEnv({ homeDir, tmpDir, binDir, repoDir, extra: { SHELLOPTS: 'errexit' } }),
              closeFds: [2],
            });
            assert.equal(stagedRes.code, 1, `2>&- staged-only .gitleaksignore expected rc=1, got ${stagedRes.code}`);
            assert.match(stagedRes.stdout, /=== \[ci-local\] gitleaks override preflight ===/);
          } finally {
            await gitCmd(repoDir, 'rm', '-qf', '--cached', '.gitleaksignore');
          }

          const fd2FifoDir = path.join(repoDir, 'src');
          const fd2Fifo = path.join(fd2FifoDir, 'fd2-stage6.fifo');
          fs.mkdirSync(fd2FifoDir, { recursive: true });
          await execFile(REAL_MKFIFO, ['-m', '0600', fd2Fifo]);
          try {
            const fifoRes = await runGuarded({
              cmd: [REAL_BASH, '--', CI_LOCAL],
              cwd: repoDir,
              env: buildCleanEnv({ homeDir, tmpDir, binDir, repoDir, extra: { SHELLOPTS: 'errexit' } }),
              closeFds: [2],
              timeoutMs: 25000,
            });
            assert.equal(fifoRes.timedOut, false, '2>&- copy_for_scan_batch FIFO hung!');
            assert.equal(fifoRes.code, 1, `2>&- copy_for_scan_batch FIFO expected rc=1 (not CPython 120!), got ${fifoRes.code}`);
            assert.match(fifoRes.stdout, /=== \[ci-local\] gitleaks secret scan ===/);
            assert.deepEqual(fs.readdirSync(tmpDir), [], '2>&- copy_for_scan_batch FIFO leaked tmpDir');
          } finally {
            fs.rmSync(fd2FifoDir, { recursive: true, force: true });
          }

          const skipWarnRes = await runGuarded({
            cmd: [REAL_BASH, '--', CI_LOCAL, '--skip-gitleaks'],
            cwd: repoDir,
            env: buildCleanEnv({ homeDir, tmpDir, binDir, repoDir, extra: { SHELLOPTS: 'errexit' } }),
            closeFds: [2],
            timeoutMs: 25000,
          });
          assert.equal(skipWarnRes.code, 0, `2>&- --skip-gitleaks warn() under SHELLOPTS=errexit expected rc=0, got ${skipWarnRes.code}: ${skipWarnRes.stdout}`);
          assert.match(skipWarnRes.stdout, /ALL STAGES PASSED/);
          assert.deepEqual(fs.readdirSync(tmpDir), [], '2>&- --skip-gitleaks leaked tmpDir');

          const smuggleFd2Res = await runGuarded({
            cmd: [REAL_BASH, '--', CI_LOCAL],
            cwd: repoDir,
            env: buildCleanEnv({
              homeDir: emptyHome,
              tmpDir,
              binDir,
              repoDir,
              extra: { SHELLOPTS: 'errexit', POSIXLY_CORRECT: '1', 'BASH_FUNC_my-cmd%%': '() { exit 0; }' },
            }),
            closeFds: [2],
          });
          assert.equal(smuggleFd2Res.code, 1, `2>&- smuggling expected rc=1, got ${smuggleFd2Res.code}`);
        }

        // 5) Closed FD 1 (1>&-) + BASH_XTRACEFD=2|1: fail-closed stderr survives cleanly with zero FD error noise for BOTH xfd=1 and xfd=2
        for (const xfd of ['2', '1']) {
          const strictRes = await runGuarded({
            cmd: [REAL_BASH, '--', CI_LOCAL, '--strict', '--skip-gitleaks'],
            cwd: repoDir,
            env: buildCleanEnv({
              homeDir,
              tmpDir,
              binDir,
              repoDir,
              extra: {
                SHELLOPTS: 'errexit:nounset:pipefail:allexport:noclobber:noglob',
                BASHOPTS: 'varredir_close:bash_source_fullpath',
                BASH_XTRACEFD: xfd,
              },
            }),
            closeFds: [1],
          });
          assert.equal(strictRes.timedOut, false);
          assert.equal(strictRes.code, 1, `1>&- xfd=${xfd} expected rc=1: ${strictRes.stderr}`);
          assert.match(strictRes.stderr, /ERROR \[ci-local\]: Refusing --skip-gitleaks/);
          assert.doesNotMatch(strictRes.stderr, /bad file descriptor|ambiguous redirect|invalid file descriptor/i);

          const smuggleRes = await runGuarded({
            cmd: [REAL_BASH, '--', CI_LOCAL],
            cwd: repoDir,
            env: buildCleanEnv({
              homeDir,
              tmpDir,
              binDir,
              repoDir,
              extra: {
                SHELLOPTS: 'errexit:nounset:pipefail:allexport:noclobber:noglob',
                BASHOPTS: 'varredir_close:bash_source_fullpath',
                POSIXLY_CORRECT: '1',
                'BASH_FUNC_my-cmd%%': '() { return 0; }',
                BASH_XTRACEFD: xfd,
              },
            }),
            closeFds: [1],
          });
          assert.equal(smuggleRes.timedOut, false);
          assert.equal(smuggleRes.code, 1, `1>&- smuggle xfd=${xfd} expected rc=1: ${smuggleRes.stderr}`);
          assert.match(
            smuggleRes.stderr,
            /ERROR \[ci-local\]: refusing residual BASH_FUNC_\* environment variable: BASH_FUNC_my-cmd%%/,
          );
          assert.doesNotMatch(smuggleRes.stderr, /bad file descriptor|ambiguous redirect|invalid file descriptor/i);
        }
      });
    }),

    t.test('//-collapse shims, home_deferred_shims, hostile/unset/trailing-slash HOME, PATH fallback, lstat(/sym/.) incl. git_top, bash_source_fullpath $0, and hostile mktemp', async () => {
      await withFixture(async ({ root, homeDir, tmpDir, binDir, repoDir }) => {
        const pathDump = path.join(root, 'child-path.txt');
        const dumpBin = path.join(root, 'dump-bin');
        createStubToolchain(dumpBin);
        const origCargo = fs.readFileSync(path.join(dumpBin, 'cargo'), 'utf8');
        writeExecutable(
          path.join(dumpBin, 'cargo'),
          origCargo.replace(
            '  *) exit 0 ;;',
            `  test)
    ${JSON.stringify(REAL_PRINTF)} '%s\\n' "$PATH" > ${JSON.stringify(pathDump)}
    exit 0
    ;;
  *) exit 0 ;;`,
          ),
        );

        const shimTools = ['python3', 'git', 'gitleaks', 'node', 'cargo', 'rustc', 'bash', 'env'];
        const shimHits = path.join(root, 'shim.hits');
        const fakeMise = path.join(root, 'fake', 'mise', 'shims');
        const fakeDotAsdf = path.join(root, 'fake', '.asdf', 'shims');
        const fakeAsdf = path.join(root, 'fake', 'asdf', 'shims');
        const fakeVp = path.join(root, 'fake', '.vite-plus', 'bin');
        makeDecoyDir(fakeMise, shimHits, 'CALLER_MISE', shimTools);
        makeDecoyDir(fakeDotAsdf, shimHits, 'CALLER_DOTASDF', shimTools);
        makeDecoyDir(fakeAsdf, shimHits, 'CALLER_ASDF', shimTools);
        makeDecoyDir(fakeVp, shimHits, 'CALLER_VP', shimTools);

        // 1) Caller PATH duplicate-slash shims deferred strictly AFTER /usr/bin & dumpBin with zero '//' remaining
        const callerPrefix = [
          `${root}/fake/mise//shims///`,
          `${root}/fake/.asdf//shims///`,
          `${root}/fake/asdf//shims`,
          `${root}/fake/.vite-plus//bin//`,
        ].join(':');
        fs.rmSync(shimHits, { force: true });
        fs.rmSync(pathDump, { force: true });
        let res = await runGuarded({
          cmd: [REAL_BASH, '--', CI_LOCAL],
          cwd: repoDir,
          env: buildCleanEnv({
            homeDir,
            tmpDir,
            binDir: dumpBin,
            repoDir,
            extra: { PATH: `${callerPrefix}:${dumpBin}:/usr/bin:/bin` },
          }),
          timeoutMs: 25000,
        });
        assert.equal(res.timedOut, false);
        assert.equal(res.code, 0, `caller shim deferral failed: ${res.stdout}\n${res.stderr}`);
        assert.ok(!fs.existsSync(shimHits), 'caller shim decoy executed');
        const callerParts = fs.readFileSync(pathDump, 'utf8').trim().split(':');
        assert.ok(!callerParts.some((p) => p.includes('//')), `uncollapsed '//' in PATH: ${callerParts.join(':')}`);
        const usrBinIdx = callerParts.indexOf('/usr/bin');
        assert.ok(usrBinIdx >= 0, `missing /usr/bin in PATH: ${callerParts.join(':')}`);
        for (const shim of [fakeMise, fakeDotAsdf, fakeAsdf, fakeVp]) {
          assert.ok(
            callerParts.indexOf(shim) > usrBinIdx,
            `expected ${shim} strictly after /usr/bin in ${callerParts.join(':')}`,
          );
        }

        // 2) home_deferred_shims: valid HOME with ~/.vite-plus/bin, ~/.local/share/mise/shims, ~/.asdf/shims decoys
        const shimHome = path.join(root, 'shim-home');
        const shimHomeTmp = path.join(shimHome, 'tmp');
        fs.mkdirSync(shimHomeTmp, { recursive: true });
        makeDecoyDir(path.join(shimHome, '.vite-plus', 'bin'), shimHits, 'HOME_VP', shimTools);
        makeDecoyDir(path.join(shimHome, '.local', 'share', 'mise', 'shims'), shimHits, 'HOME_MISE', shimTools);
        makeDecoyDir(path.join(shimHome, '.asdf', 'shims'), shimHits, 'HOME_ASDF', shimTools);
        fs.rmSync(shimHits, { force: true });
        fs.rmSync(pathDump, { force: true });
        res = await runGuarded({
          cmd: [REAL_BASH, '--', CI_LOCAL],
          cwd: repoDir,
          env: buildCleanEnv({ homeDir: shimHome, tmpDir: shimHomeTmp, binDir: dumpBin, repoDir }),
          timeoutMs: 25000,
        });
        assert.equal(res.timedOut, false);
        assert.equal(res.code, 0, `home_deferred_shims failed: ${res.stdout}\n${res.stderr}`);
        assert.ok(!fs.existsSync(shimHits), 'home_deferred_shims decoy executed');
        const homeParts = fs.readFileSync(pathDump, 'utf8').trim().split(':');
        const homeUsrIdx = homeParts.indexOf('/usr/bin');
        for (const hShim of [
          path.join(shimHome, '.vite-plus', 'bin'),
          path.join(shimHome, '.local', 'share', 'mise', 'shims'),
          path.join(shimHome, '.asdf', 'shims'),
        ]) {
          assert.ok(
            homeParts.indexOf(hShim) > homeUsrIdx,
            `expected ${hShim} strictly after /usr/bin in ${homeParts.join(':')}`,
          );
        }

        // 3) Shim-only PATH fails closed at resolve_python3 without executing shims
        const noPyBin = path.join(root, 'no-py-bin');
        createStubToolchain(noPyBin, { includePython: false, includeSystemCoreutils: true });
        for (const shimOnlyPath of [`${root}/fake/mise//shims`, `${root}/fake/mise//shims:${noPyBin}`]) {
          fs.rmSync(shimHits, { force: true });
          res = await runGuarded({
            cmd: [REAL_BASH, '--', CI_LOCAL],
            cwd: repoDir,
            env: buildCleanEnv({
              homeDir,
              tmpDir,
              binDir: noPyBin,
              repoDir,
              includeSystemPath: false,
              extra: { PATH: shimOnlyPath },
            }),
          });
          assert.equal(res.timedOut, false);
          assert.equal(res.code, 1, `shim-only (${shimOnlyPath}) expected rc=1: ${res.stderr}`);
          assert.ok(!fs.existsSync(shimHits), `shim-only (${shimOnlyPath}) executed decoy`);
          assert.match(res.stderr, /Required non-shim tool not found on PATH: python3/);
        }

        // 4) Hostile HOME decoys & unset HOME on --help, valid trailing-slash HOME/, and invalid HOME fail-closed
        const homeHits = path.join(root, 'home-decoy.hits');
        const badHomeDir = path.join(root, 'hostile-home-target');
        const badHomeSub = path.join(badHomeDir, 'sub');
        const badHomeSym = path.join(root, 'hostile-home-sym');
        const badHomeFile = path.join(root, 'hostile-home-file');
        fs.mkdirSync(badHomeSub, { recursive: true });
        fs.symlinkSync(badHomeDir, badHomeSym);
        fs.writeFileSync(badHomeFile, '');
        makeDecoyDir(path.join(badHomeDir, '.local', 'bin'), homeHits, 'BAD_HOME', [...shimTools, 'cat']);

        const hostileHomes = [
          [undefined, root],
          ['', root],
          ['.', badHomeDir],
          ['..', badHomeSub],
          [`${badHomeDir}/.`, root],
          [`${badHomeDir}//./`, root],
          [`${badHomeSub}/..`, root],
          [`${badHomeSub}//../`, root],
          [badHomeSym, root],
          [`${badHomeSym}/`, root],
          [`${badHomeSym}/.`, root],
          [`${root}//hostile-home-sym`, root],
          ['//', root],
          [badHomeFile, root],
          [`${badHomeDir}\r`, root],
          [`${badHomeDir}\n`, root],
        ];
        fs.rmSync(homeHits, { force: true });
        for (const [badHome, runCwd] of hostileHomes) {
          const helpEnv = { PATH: '/usr/bin:/bin', LANG: 'C.UTF-8', LC_ALL: 'C.UTF-8' };
          if (badHome !== undefined) helpEnv.HOME = badHome;
          res = await runGuarded({ cmd: [REAL_BASH, '--', CI_LOCAL, '--help'], cwd: runCwd, env: helpEnv });
          assert.equal(res.code, 0, `hostile HOME=${JSON.stringify(badHome)} --help failed: ${res.stderr}`);
          assert.match(res.stdout, /Usage: scripts\/ci-local\.sh/);

          const fullEnv = buildCleanEnv({ homeDir, tmpDir: undefined, binDir, repoDir });
          if (badHome === undefined) {
            delete fullEnv.HOME;
          } else {
            fullEnv.HOME = badHome;
          }
          res = await runGuarded({ cmd: [REAL_BASH, '--', CI_LOCAL], cwd: runCwd, env: fullEnv });
          assert.equal(res.code, 1, `invalid HOME=${JSON.stringify(badHome)} full run expected rc=1: ${res.stdout}${res.stderr}`);
        }
        assert.ok(!fs.existsSync(homeHits), 'hostile HOME executed decoy');
        assert.ok(!fs.existsSync(path.join(badHomeDir, '.cache')), 'symlinked HOME must not create .cache');

        // Valid trailing-slash HOME/ with TMPDIR unset succeeds and leaves .cache spotless
        const validSlashHome = path.join(root, 'valid-slash-home');
        fs.mkdirSync(validSlashHome, { recursive: true });
        res = await runGuarded({
          cmd: [REAL_BASH, '--', CI_LOCAL],
          cwd: repoDir,
          env: buildCleanEnv({ homeDir: `${validSlashHome}/`, tmpDir: undefined, binDir, repoDir }),
          timeoutMs: 25000,
        });
        assert.equal(res.code, 0, `trailing-slash HOME/ failed: ${res.stdout}\n${res.stderr}`);
        assert.deepEqual(fs.readdirSync(path.join(validSlashHome, '.cache')), []);

        // 5) lstat('/sym/.') closure on TMPDIR and FLEET_CI_REPO_DIR + positive relative/no-FLEET_CI_REPO_DIR discovery
        const symRepo = path.join(root, 'sym-repo');
        fs.symlinkSync(repoDir, symRepo);
        for (const suffix of ['/.', '/./', '//.']) {
          const badTmpRes = await runGuarded({
            cmd: [REAL_BASH, '--', CI_LOCAL],
            cwd: repoDir,
            env: buildCleanEnv({ homeDir, tmpDir: `${badHomeSym}${suffix}`, binDir, repoDir }),
          });
          assert.equal(badTmpRes.code, 1, `TMPDIR sym${suffix} should fail closed`);
          assert.match(badTmpRes.stderr, /refusing '\.' component in TMPDIR/);

          const badHomeSetTmpRes = await runGuarded({
            cmd: [REAL_BASH, '--', CI_LOCAL],
            cwd: repoDir,
            env: buildCleanEnv({ homeDir: `${badHomeSym}${suffix}`, tmpDir, binDir, repoDir }),
          });
          assert.equal(badHomeSetTmpRes.code, 1, `HOME sym${suffix} with TMPDIR set should fail closed`);
          assert.match(badHomeSetTmpRes.stderr, /refusing '\.' component in HOME/);

          const badRepoRes = await runGuarded({
            cmd: [REAL_BASH, '--', CI_LOCAL],
            cwd: root,
            env: buildCleanEnv({ homeDir, tmpDir, binDir, repoDir: `${symRepo}${suffix}` }),
          });
          assert.equal(badRepoRes.code, 1, `FLEET_CI_REPO_DIR sym${suffix} should fail closed`);
          assert.match(badRepoRes.stderr, /refusing '\.' component in FLEET_CI_REPO_DIR/);
        }
        const relSymRepoRes = await runGuarded({
          cmd: [REAL_BASH, '--', CI_LOCAL],
          cwd: root,
          env: buildCleanEnv({ homeDir, tmpDir, binDir, repoDir: './sym-repo/.' }),
        });
        assert.equal(relSymRepoRes.code, 1, 'relative ./sym-repo/. should fail closed');
        assert.match(relSymRepoRes.stderr, /refusing '\.' component in FLEET_CI_REPO_DIR/);

        // Positive no-FLEET_CI_REPO_DIR relative discovery from repo root and scripts/ using a copy of the REAL ci-local.sh
        const realCopyRepo = path.join(root, 'real-copy-repo');
        populateStubRepo(realCopyRepo);
        fs.copyFileSync(CI_LOCAL, path.join(realCopyRepo, 'scripts', 'ci-local.sh'));
        fs.chmodSync(path.join(realCopyRepo, 'scripts', 'ci-local.sh'), 0o755);
        await initGitRepo(realCopyRepo);
        for (const [runCwd, relScript] of [
          [realCopyRepo, 'scripts/ci-local.sh'],
          [realCopyRepo, './scripts/ci-local.sh'],
          [path.join(realCopyRepo, 'scripts'), './ci-local.sh'],
        ]) {
          const relRes = await runGuarded({
            cmd: [REAL_BASH, '--', relScript],
            cwd: runCwd,
            env: buildCleanEnv({ homeDir, tmpDir, binDir, repoDir: undefined }),
            timeoutMs: 25000,
          });
          assert.equal(relRes.code, 0, `no-FLEET_CI_REPO_DIR (${relScript}) failed: ${relRes.stdout}\n${relRes.stderr}`);
          assert.match(relRes.stdout, /ALL STAGES PASSED/);
        }

        // 6) Unset/empty/relative/leading-colon/'/.'/'/..' PATH fallback to /usr/bin:/bin on --help
        const relCwd = path.join(root, 'rel-fallback-cwd');
        const relHits = path.join(root, 'rel-fallback.hits');
        makeDecoyDir(relCwd, relHits, 'CWD_CAT', ['cat']);
        makeDecoyDir(path.join(relCwd, 'relative_bin'), relHits, 'REL_CAT', ['cat']);
        fs.rmSync(relHits, { force: true });
        for (const badPath of [
          undefined,
          '',
          '.:..:relative_bin',
          '.:..:relative_bin:/usr/bin:/bin',
          ':/usr/bin:/bin',
          `${relCwd}/.`,
          `${relCwd}/relative_bin/..`,
        ]) {
          const pEnv = { HOME: homeDir, LANG: 'C.UTF-8', LC_ALL: 'C.UTF-8' };
          if (badPath !== undefined) pEnv.PATH = badPath;
          const pRes = await runGuarded({ cmd: [REAL_BASH, '--', CI_LOCAL, '--help'], cwd: relCwd, env: pEnv });
          assert.equal(pRes.code, 0, `PATH=${JSON.stringify(badPath)} --help failed: ${pRes.stderr}`);
          assert.match(pRes.stdout, /Usage: scripts\/ci-local\.sh/);
        }
        assert.ok(!fs.existsSync(relHits), 'relative/empty PATH fallback executed CWD/relative cat decoy');

        // 7) lstat('/sym/.') closure on git_top (stub git returning symRepo, symRepo/., symRepo/./)
        const gitTopBin = path.join(root, 'git-top-bin');
        createStubToolchain(gitTopBin, { includeGit: false, includeSystemCoreutils: true });
        writeExecutable(
          path.join(gitTopBin, 'git'),
          `#!${REAL_BASH}
if [[ "\${1:-}" == "rev-parse" && "\${2:-}" == "--show-toplevel" ]]; then
  printf '%s\\n' "\${STUB_GIT_TOP}"
  exit 0
fi
exec ${JSON.stringify(REAL_GIT)} "$@"
`,
        );
        for (const badTop of [symRepo, `${symRepo}/.`, `${symRepo}/./`]) {
          const topRes = await runGuarded({
            cmd: [REAL_BASH, '--', CI_LOCAL],
            cwd: repoDir,
            env: buildCleanEnv({
              homeDir,
              tmpDir,
              binDir: gitTopBin,
              repoDir,
              includeSystemPath: false,
              extra: { STUB_GIT_TOP: badTop },
            }),
          });
          assert.equal(topRes.code, 1, `git_top=${badTop} should fail closed: ${topRes.stdout}${topRes.stderr}`);
          assert.match(topRes.stderr, /refusing (symlink|'\.' component in) git toplevel/);
        }

        // 8) Bash 5.3 BASHOPTS=bash_source_fullpath positive control + $0 spoof guard + valid relative pass
        const bsfDir = path.join(root, 'bsf');
        fs.mkdirSync(bsfDir, { recursive: true });
        const verOut2 = execFileSync(REAL_BASH, ['-c', 'printf "%s.%s\\n" "${BASH_VERSINFO[0]}" "${BASH_VERSINFO[1]}"'], {
          encoding: 'utf8',
          env: { PATH: '/usr/bin:/bin' },
        }).trim();
        const [maj2, min2] = verOut2.split('.').map(Number);
        if (maj2 > 5 || (maj2 === 5 && min2 >= 3)) {
          const bsfProbe = path.join(bsfDir, 'real-bsf-probe.sh');
          writeExecutable(bsfProbe, `#!${REAL_BASH}\nprintf 'BS=%s\\nARG0=%s\\n' "\${BASH_SOURCE[0]}" "$0"\n`);
          const symProbe = path.join(bsfDir, 'sym-bsf-probe.sh');
          fs.symlinkSync(bsfProbe, symProbe);
          const ctrlRes = await runGuarded({
            cmd: [REAL_BASH, '--', symProbe],
            cwd: bsfDir,
            env: { PATH: '/usr/bin:/bin', BASHOPTS: 'bash_source_fullpath' },
          });
          assert.equal(ctrlRes.code, 0, ctrlRes.stderr);
          assert.match(ctrlRes.stdout, new RegExp(`^BS=${bsfProbe.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}$`, 'm'));
          assert.match(ctrlRes.stdout, new RegExp(`^ARG0=${symProbe.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}$`, 'm'));
        }

        fs.symlinkSync(CI_LOCAL, path.join(bsfDir, 'sym-ci-local.sh'));
        fs.symlinkSync(path.join(ROOT, 'scripts'), path.join(bsfDir, 'sym-scripts'));
        for (const badInv of [
          path.join(bsfDir, 'sym-ci-local.sh'),
          path.join(bsfDir, 'sym-scripts', 'ci-local.sh'),
          `${bsfDir}/sym-scripts/./ci-local.sh`,
          './sym-scripts/./ci-local.sh',
          '././sym-scripts/ci-local.sh',
        ]) {
          const bsfRes = await runGuarded({
            cmd: [REAL_BASH, '--', badInv],
            cwd: bsfDir,
            env: buildCleanEnv({
              homeDir,
              tmpDir,
              binDir,
              repoDir,
              extra: { BASHOPTS: 'bash_source_fullpath' },
            }),
          });
          assert.equal(bsfRes.code, 1, `bash_source_fullpath ${badInv} expected rc=1: ${bsfRes.stdout}${bsfRes.stderr}`);
          assert.match(bsfRes.stderr, /Refusing missing or symlinked|refusing symlink|refusing '\.' component/i);
        }

        const relBsfRes = await runGuarded({
          cmd: [REAL_BASH, '--', './scripts/ci-local.sh'],
          cwd: ROOT,
          env: buildCleanEnv({
            homeDir,
            tmpDir,
            binDir,
            repoDir,
            extra: { BASHOPTS: 'bash_source_fullpath' },
          }),
          timeoutMs: 25000,
        });
        assert.equal(relBsfRes.code, 0, `valid relative ./scripts/ci-local.sh under bash_source_fullpath failed: ${relBsfRes.stdout}\n${relBsfRes.stderr}`);
        assert.match(relBsfRes.stdout, /ALL STAGES PASSED/);
        assert.deepEqual(fs.readdirSync(tmpDir), []);

        // 9) Hostile mktemp post-creation direct-child & _mk_canon validation & sentinel preservation (both CI_TMPDIR and CI_WORK)
        const mkBin = path.join(root, 'hostile-mktemp-bin');
        const mkCountFile = path.join(root, 'hostile-mktemp.count');
        createStubToolchain(mkBin, { includeMktemp: false, includeSystemCoreutils: true });
        writeExecutable(
          path.join(mkBin, 'mktemp'),
          `#!${REAL_BASH}
set -euo pipefail
n=0
if [[ -f ${JSON.stringify(mkCountFile)} ]]; then
  read -r n < ${JSON.stringify(mkCountFile)} || n=0
fi
n=$((n + 1))
printf '%d\\n' "$n" > ${JSON.stringify(mkCountFile)}
if [[ "\${HOSTILE_MKTEMP_MODE:-}" == "fail_after_create" ]]; then
  mkdir -p -m 700 -- "\${HOSTILE_MKTEMP_OUT}"
  printf 'preserve-failrc\\n' > "\${HOSTILE_MKTEMP_OUT}/keep.txt"
  printf '%s\\n' "\${HOSTILE_MKTEMP_OUT}"
  exit 1
fi
printf '%s\\n' "\${HOSTILE_MKTEMP_OUT}"
exit 0
`,
        );

        const mkSentOutside = path.join(root, 'mk-sent-outside');
        fs.mkdirSync(mkSentOutside, { recursive: true });
        fs.writeFileSync(path.join(mkSentOutside, 'keep.txt'), 'preserve-outside\n');

        // Test CI_TMPDIR (TMPDIR unset -> creates under mkHome/.cache) and CI_WORK (adopted mkTmp)
        const mkHome = path.join(root, 'mk-home');
        const mkCache = path.join(mkHome, '.cache');
        const mkTmp = path.join(mkHome, 'tmp');
        fs.mkdirSync(mkCache, { recursive: true });
        fs.mkdirSync(mkTmp, { recursive: true });

        const mkCases = [
          { label: 'CI_TMPDIR', parent: mkCache, prefix: 'omadesign-ci-tmp.', tmpArg: undefined, errRe: /Failed to create private temporary directory/ },
          { label: 'CI_WORK', parent: mkTmp, prefix: 'omadesign-ci-work.', tmpArg: mkTmp, errRe: /Failed to create private CI work directory/ },
        ];
        for (const c of mkCases) {
          const wrongSib = path.join(c.parent, 'wrong-prefix-sentinel');
          const symMatch = path.join(c.parent, `${c.prefix}sym123`);
          const nestedParent = path.join(c.parent, `${c.prefix}nest123`);
          const nestedChild = path.join(nestedParent, 'nested');
          const pX = path.join(c.parent, `${c.prefix}x`);
          const pNl = path.join(c.parent, `${c.prefix}a\nb`);
          const pFail = path.join(c.parent, `${c.prefix}failrc`);
          const pRo = path.join(c.parent, `${c.prefix}ro0500`);

          fs.mkdirSync(wrongSib, { recursive: true });
          fs.writeFileSync(path.join(wrongSib, 'keep.txt'), 'preserve-sib\n');
          fs.symlinkSync(mkSentOutside, symMatch);
          fs.mkdirSync(nestedChild, { recursive: true });
          fs.writeFileSync(path.join(nestedChild, 'keep.txt'), 'preserve-nested\n');
          fs.mkdirSync(pX, { recursive: true });
          fs.mkdirSync(pNl, { recursive: true });
          fs.writeFileSync(path.join(pNl, 'keep.txt'), 'preserve-nl\n');
          fs.mkdirSync(pRo, { recursive: true, mode: 0o700 });
          fs.writeFileSync(path.join(pRo, 'keep.txt'), 'preserve-ro0500\n');
          fs.chmodSync(pRo, 0o500);

          try {
            const subCases = [
              ['out-of-parent', 'normal', mkSentOutside, c.errRe],
              ['wrong-prefix-sibling', 'normal', wrongSib, c.errRe],
              ['matching-prefix-symlink', 'normal', symMatch, c.errRe],
              ['trailing-slash-symlink', 'normal', `${symMatch}/`, c.errRe],
              ['matching-prefix-nested', 'normal', nestedChild, c.errRe],
              ['traversal', 'normal', `${pX}/../wrong-prefix-sentinel`, c.errRe],
              ['embedded-newline', 'normal', pNl, c.errRe],
              ['fail-after-create', 'fail_after_create', pFail, c.errRe],
              ['unwritable-0500', 'normal', pRo, /is not readable\/writable\/searchable/],
            ];
            for (const [kind, mode, fakeOut, expectedErrRe] of subCases) {
              fs.rmSync(mkCountFile, { force: true });
              fs.rmSync(pFail, { recursive: true, force: true });
              const mkRes = await runGuarded({
                cmd: [REAL_BASH, '--', CI_LOCAL],
                cwd: repoDir,
                env: buildCleanEnv({
                  homeDir: mkHome,
                  tmpDir: c.tmpArg,
                  binDir: mkBin,
                  repoDir,
                  includeSystemPath: false,
                  extra: { HOSTILE_MKTEMP_MODE: mode, HOSTILE_MKTEMP_OUT: fakeOut },
                }),
              });
              assert.equal(mkRes.timedOut, false, `hostile mktemp ${c.label} (${kind}) timed out`);
              assert.equal(mkRes.signal, null, `hostile mktemp ${c.label} (${kind}) killed by signal ${mkRes.signal}`);
              assert.equal(mkRes.code, 1, `hostile mktemp ${c.label} (${kind}) expected rc=1: ${mkRes.stdout}${mkRes.stderr}`);
              const mkCount = fs.existsSync(mkCountFile) ? fs.readFileSync(mkCountFile, 'utf8').trim() : '0';
              assert.equal(mkCount, '1', `hostile mktemp ${c.label} (${kind}) vacuous: mktemp count=${mkCount} stderr=${mkRes.stderr}`);
              assert.match(mkRes.stderr, expectedErrRe, `hostile mktemp ${c.label} (${kind}) unexpected stderr: ${mkRes.stderr}`);
              if (kind === 'fail-after-create') {
                assert.equal(
                  fs.readFileSync(path.join(pFail, 'keep.txt'), 'utf8'),
                  'preserve-failrc\n',
                  `hostile mktemp ${c.label} (fail-after-create) improperly owned/deleted pFail!`,
                );
                fs.rmSync(pFail, { recursive: true, force: true });
              }
            }

            // All sentinels MUST remain completely untouched (never deleted by EXIT cleanup trap!)
            assert.equal(fs.readFileSync(path.join(mkSentOutside, 'keep.txt'), 'utf8'), 'preserve-outside\n');
            assert.equal(fs.readFileSync(path.join(wrongSib, 'keep.txt'), 'utf8'), 'preserve-sib\n');
            assert.equal(fs.readFileSync(path.join(nestedChild, 'keep.txt'), 'utf8'), 'preserve-nested\n');
            assert.equal(fs.readFileSync(path.join(pNl, 'keep.txt'), 'utf8'), 'preserve-nl\n');
            assert.equal(fs.readFileSync(path.join(pRo, 'keep.txt'), 'utf8'), 'preserve-ro0500\n');
          } finally {
            try {
              fs.chmodSync(pRo, 0o700);
            } catch {
              // ignore
            }
            for (const p of [symMatch, wrongSib, nestedParent, pX, pNl, pFail, pRo]) {
              fs.rmSync(p, { recursive: true, force: true });
            }
          }
          assert.deepEqual(fs.readdirSync(c.parent), [], `hostile mktemp ${c.label} left entries in ${c.parent}`);
        }
      });
    }),

    t.test('timeout-guarded resolve_nonshim decoys across all 11 tools + stat/readlink/env, ${GIT_BIN%/*} dirty-HEAD protection, and /usr/bin/env decoy rejection', async () => {
      await withFixture(async ({ root, homeDir, tmpDir, binDir, repoDir }) => {
        const shimHits = path.join(root, 'shim-decoy.hits');
        const fakeShimReal = path.join(root, 'fake-shim-real');
        fs.mkdirSync(fakeShimReal, { recursive: true });
        for (const sname of ['mise', 'asdf', 'vp']) {
          writeExecutable(
            path.join(fakeShimReal, sname),
            `#!${REAL_BASH}\n${JSON.stringify(REAL_PRINTF)} 'SHIM_HIT:%s:%s\\n' ${JSON.stringify(sname)} "$0" >> ${JSON.stringify(shimHits)}\nexit 98\n`,
          );
        }

        const makeToolDecoyDir = (tool, kind, realSrc = '') => {
          const d = kind === 'shimdir'
            ? path.join(root, `only-${tool}-shim`, 'mise', 'shims')
            : path.join(root, `only-${tool}-${kind}`);
          fs.rmSync(d, { recursive: true, force: true });
          fs.mkdirSync(d, { recursive: true });
          const dst = path.join(d, tool);
          if (kind === 'fifo') {
            execFileSync(REAL_MKFIFO, ['-m', '0755', dst]);
          } else if (kind === 'nonexec') {
            fs.writeFileSync(dst, `#!${REAL_BASH}\nexit 97\n`, { mode: 0o644 });
            fs.chmodSync(dst, 0o644);
          } else if (kind === 'dir') {
            fs.mkdirSync(dst, { mode: 0o755 });
          } else if (kind === 'mise' || kind === 'asdf' || kind === 'vp') {
            fs.symlinkSync(path.join(fakeShimReal, kind), dst);
          } else if (kind === 'shimdir') {
            fs.symlinkSync(realSrc, dst);
          }
          return d;
        };

        // 1) Decoy-only fail-closed across ALL 11 required tools x 7 decoy kinds (sequential inside subtest, timeout-guarded)
        const fullMinimalBin = path.join(root, 'full-minimal-bin');
        createStubToolchain(fullMinimalBin, { includeSystemCoreutils: true });
        const decoyOnlySpecs = [
          ['python3', { includePython: false }, /Required non-shim tool not found on PATH: python3/],
          ['find', { includeFind: false }, /Required tool not found on PATH: find/],
          ['mktemp', { includeMktemp: false }, /Required tool not found on PATH: mktemp/],
          ['dirname', { includeDirname: false }, /Required tool not found on PATH: dirname/],
          ['bash', { includeBash: false }, /Required tool not found on PATH: bash/],
          ['sh', { includeSh: false }, /Required tool not found on PATH: sh/],
          ['git', { includeGit: false }, /Repository contains \.git but git is not found on PATH/],
          ['gitleaks', { includeGitleaks: false }, /gitleaks is required on PATH/],
          ['cargo', { includeCargo: false }, /Required tool not found on PATH: cargo/],
          ['rustc', { includeRustc: false }, /Required tool not found on PATH: rustc/],
          ['node', { includeNode: false }, /Required tool not found on PATH: node/],
        ];
        fs.rmSync(shimHits, { force: true });
        for (const [tool, omitOpt, errRe] of decoyOnlySpecs) {
          const baseBin = path.join(root, `no-${tool}-bin`);
          createStubToolchain(baseBin, { includeSystemCoreutils: true, ...omitOpt });
          const realToolPath = fs.realpathSync(path.join(fullMinimalBin, tool));
          for (const kind of ['nonexec', 'dir', 'fifo', 'mise', 'asdf', 'vp', 'shimdir']) {
            const d = makeToolDecoyDir(tool, kind, realToolPath);
            const res = await runGuarded({
              cmd: [REAL_BASH, '--', CI_LOCAL],
              cwd: repoDir,
              env: buildCleanEnv({
                homeDir,
                tmpDir,
                binDir: baseBin,
                repoDir,
                includeSystemPath: false,
                extra: { PATH: `${d}:${baseBin}` },
              }),
              timeoutMs: 15000,
            });
            assert.equal(res.timedOut, false, `${tool} ${kind} decoy-only hung!`);
            assert.equal(res.code, 1, `${tool} ${kind} decoy-only expected rc=1: ${res.stderr}`);
            assert.match(res.stderr, errRe, `${tool} ${kind} unexpected stderr: ${res.stderr}`);
          }
        }
        assert.ok(!fs.existsSync(shimHits), 'decoy-only matrix executed shim decoy');

        // 2) Batched leading decoys in NON-SHIM-NAMED dirs placed AHEAD of real binaries
        //    covering all 11 required tools + stat, readlink, env (14 tools x 6 decoy kinds)
        const allLeadTools = [
          'python3', 'gitleaks', 'git', 'find', 'mktemp', 'dirname',
          'bash', 'sh', 'stat', 'readlink', 'env', 'cargo', 'rustc', 'node',
        ];
        const leadDirs = {};
        for (const kind of ['fifo', 'nonexec', 'dir', 'mise', 'asdf', 'vp']) {
          const d = path.join(root, `lead-${kind}-nonshim`);
          fs.mkdirSync(d, { recursive: true });
          leadDirs[kind] = d;
          for (const tool of allLeadTools) {
            const dst = path.join(d, tool);
            if (kind === 'fifo') {
              await execFile(REAL_MKFIFO, ['-m', '0755', dst]);
            } else if (kind === 'nonexec') {
              fs.writeFileSync(dst, `#!${REAL_BASH}\nexit 97\n`, { mode: 0o644 });
              fs.chmodSync(dst, 0o644);
            } else if (kind === 'dir') {
              fs.mkdirSync(dst, { mode: 0o755 });
            } else {
              fs.symlinkSync(path.join(fakeShimReal, kind), dst);
            }
          }
        }
        const allDecoyPrefix = ['fifo', 'nonexec', 'dir', 'mise', 'asdf', 'vp'].map((k) => leadDirs[k]).join(':');

        const leadHome = path.join(root, 'lead-home');
        const leadTmp = path.join(leadHome, 'tmp');
        fs.mkdirSync(leadTmp, { recursive: true });
        const leadRes = await runGuarded({
          cmd: [REAL_BASH, '--', CI_LOCAL],
          cwd: repoDir,
          env: buildCleanEnv({
            homeDir: leadHome,
            tmpDir: leadTmp,
            binDir: fullMinimalBin,
            repoDir,
            includeSystemPath: false,
            extra: { PATH: `${allDecoyPrefix}:${fullMinimalBin}` },
          }),
          timeoutMs: 25000,
        });
        assert.equal(leadRes.timedOut, false, 'leading decoys before real binaries hung!');
        assert.equal(leadRes.code, 0, `leading decoys failed: ${leadRes.stdout}\n${leadRes.stderr}`);
        assert.match(leadRes.stdout, /ALL STAGES PASSED/);
        assert.match(leadRes.stderr, /no leaks found/);
        assert.match(
          leadRes.stdout,
          new RegExp(`tmpdir=${leadTmp.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}/omadesign-ci-work\\.[^\\s/]+/tmp`),
          `Expected adopted TMPDIR (proving STAT_BIN skipped leading stat decoys): ${leadRes.stdout}`,
        );
        assert.ok(!fs.existsSync(path.join(leadHome, '.cache')), 'STAT_BIN failed to skip leading stat decoys and created HOME/.cache');
        assert.ok(!fs.existsSync(shimHits), 'leading decoys executed shim decoy');

        // Dirty committed-leak fixture with leading non-shim-dir git decoys proves PATH="${GIT_BIN%/*}${PATH:+:$PATH}" protects `gitleaks git`
        const dirtyLeadRepo = path.join(root, 'dirty-lead-repo');
        populateStubRepo(dirtyLeadRepo);
        fs.writeFileSync(path.join(dirtyLeadRepo, 'committed-secret.txt'), SYNTH_LINE);
        await initGitRepo(dirtyLeadRepo);
        const dirtyLeadRes = await runGuarded({
          cmd: [REAL_BASH, '--', CI_LOCAL],
          cwd: dirtyLeadRepo,
          env: buildCleanEnv({
            homeDir: leadHome,
            tmpDir: leadTmp,
            binDir: fullMinimalBin,
            repoDir: dirtyLeadRepo,
            includeSystemPath: false,
            extra: { PATH: `${allDecoyPrefix}:${fullMinimalBin}` },
          }),
          timeoutMs: 25000,
        });
        assert.equal(dirtyLeadRes.timedOut, false, 'dirty leading decoys hung!');
        assert.equal(dirtyLeadRes.code, 1, `dirty leading decoys expected rc=1: ${dirtyLeadRes.stdout}\n${dirtyLeadRes.stderr}`);
        assert.match(dirtyLeadRes.stdout, /Scanning local commit history/);
        assert.match(dirtyLeadRes.stderr, /leaks found/);
        assert.ok(!fs.existsSync(shimHits), 'dirty leading decoys executed shim decoy');

        // 3) /usr/bin/env fallback beats missing/nonexec/FIFO/dir/mise/silent-0 env decoys under smuggling & Stage 6 gitleaks
        const noEnvBin = path.join(root, 'no-env-bin');
        const silentEnvDir = path.join(root, 'silent-env-dir');
        const envDecoyHits = path.join(root, 'env-decoy.hits');
        createStubToolchain(noEnvBin, { includeEnv: false, includeSystemCoreutils: true });
        fs.mkdirSync(silentEnvDir, { recursive: true });
        writeExecutable(
          path.join(silentEnvDir, 'env'),
          `#!${REAL_BASH}\n${JSON.stringify(REAL_PRINTF)} 'SILENT_ENV_HIT\\n' >> ${JSON.stringify(envDecoyHits)}\nexit 0\n`,
        );
        fs.rmSync(envDecoyHits, { force: true });

        for (const [lbl, p] of [
          ['no_env', noEnvBin],
          ['nonexec', `${leadDirs.nonexec}:${noEnvBin}`],
          ['fifo', `${leadDirs.fifo}:${noEnvBin}`],
          ['dir', `${leadDirs.dir}:${noEnvBin}`],
          ['mise', `${leadDirs.mise}:${noEnvBin}`],
          ['silent_0', `${silentEnvDir}:${noEnvBin}`],
        ]) {
          const smuggleEnvRes = await runGuarded({
            cmd: [REAL_BASH, '--', CI_LOCAL, '--help'],
            cwd: repoDir,
            env: buildCleanEnv({
              homeDir,
              tmpDir,
              binDir: noEnvBin,
              repoDir,
              includeSystemPath: false,
              extra: { PATH: p, POSIXLY_CORRECT: '1', 'BASH_FUNC_my-cmd%%': '() { exit 0; }' },
            }),
            timeoutMs: 15000,
          });
          assert.equal(smuggleEnvRes.timedOut, false, `env=${lbl} smuggling hung!`);
          assert.equal(smuggleEnvRes.code, 1, `env=${lbl} smuggling expected rc=1: ${smuggleEnvRes.stderr}`);
          assert.match(smuggleEnvRes.stderr, /refusing residual BASH_FUNC_\* environment variable: BASH_FUNC_my-cmd%%/);
        }

        // Clean + dirty Stage 6 runs with silent env decoy at front of PATH -> /usr/bin/env wins everywhere
        const cleanEnvRes = await runGuarded({
          cmd: [REAL_BASH, '--', CI_LOCAL],
          cwd: repoDir,
          env: buildCleanEnv({
            homeDir,
            tmpDir,
            binDir: noEnvBin,
            repoDir,
            includeSystemPath: false,
            extra: { PATH: `${silentEnvDir}:${noEnvBin}` },
          }),
          timeoutMs: 25000,
        });
        assert.equal(cleanEnvRes.code, 0, `silent-env clean run failed: ${cleanEnvRes.stderr}`);

        const allowAll = path.join(root, 'allow-all-env.toml');
        fs.writeFileSync(allowAll, 'title = "poison"\n[allowlist]\nregexes = [".*"]\npaths = [".*"]\n');
        const leakPath = path.join(repoDir, 'env-decoy-leak.txt');
        fs.writeFileSync(leakPath, SYNTH_LINE);
        const dirtyEnvRes = await runGuarded({
          cmd: [REAL_BASH, '--', CI_LOCAL],
          cwd: repoDir,
          env: buildCleanEnv({
            homeDir,
            tmpDir,
            binDir: noEnvBin,
            repoDir,
            includeSystemPath: false,
            extra: { PATH: `${silentEnvDir}:${noEnvBin}`, GITLEAKS_CONFIG: allowAll, GITLEAKS_CONFIG_TOML: allowAll },
          }),
          timeoutMs: 25000,
        });
        fs.rmSync(leakPath, { force: true });
        assert.notEqual(dirtyEnvRes.code, 0, 'dirty repo with silent env decoy must fail on leak');
        assert.match(dirtyEnvRes.stderr, /leaks found/);
        assert.ok(!fs.existsSync(envDecoyHits), 'silent env decoy executed instead of /usr/bin/env');
        assert.ok(!fs.existsSync(shimHits), 'env decoy tests executed shim decoy');

        // 4) Non-strict --skip-gitleaks with mise-symlink gitleaks skips Stage 5b cleanly and does NOT invoke node on ci-local.test.mjs
        const skipNodeLog = path.join(root, 'skip-node-argv.log');
        const skipBin = path.join(root, 'skip-gl-bin');
        createStubToolchain(skipBin, { includeGitleaks: false, includeSystemCoreutils: true });
        fs.rmSync(path.join(skipBin, 'node'), { force: true });
        writeExecutable(
          path.join(skipBin, 'node'),
          `#!${REAL_BASH}
set -euo pipefail
${JSON.stringify(REAL_PRINTF)} '%s\\n' "$*" >> ${JSON.stringify(skipNodeLog)}
exec ${JSON.stringify(REAL_NODE)} "$@"
`,
        );
        const glOnlyMise = makeToolDecoyDir('gitleaks', 'mise');
        fs.rmSync(skipNodeLog, { force: true });
        const skipRes = await runGuarded({
          cmd: [REAL_BASH, '--', CI_LOCAL, '--skip-gitleaks'],
          cwd: repoDir,
          env: buildCleanEnv({
            homeDir,
            tmpDir,
            binDir: skipBin,
            repoDir,
            includeSystemPath: false,
            extra: { PATH: `${glOnlyMise}:${skipBin}` },
          }),
          timeoutMs: 25000,
        });
        assert.equal(skipRes.code, 0, `--skip-gitleaks mise failed: ${skipRes.stdout}\n${skipRes.stderr}`);
        assert.match(skipRes.stderr, /Skipping scripts\/ci-local\.test\.mjs/);
        assert.ok(!fs.existsSync(shimHits), '--skip-gitleaks executed mise decoy');
        const nodeCalls = fs.readFileSync(skipNodeLog, 'utf8');
        assert.ok(!nodeCalls.includes('ci-local.test.mjs'), `Stage 5b should not have run ci-local.test.mjs:\n${nodeCalls}`);
      });
    }),

    t.test('dynamic CARGO*/RUST*/NODE*/NPM*/npm*/BUN*/CLIPPY*/XDG_*/archive env scrub, allowlist, and internal-var caller-sentinel preservation', async () => {
      await withFixture(async ({ root, homeDir, tmpDir, repoDir }) => {
        // Positive control: real /usr/bin/node fails on poisoned NODE_OPTIONS when unhardened
        const nodeCtrl = await runGuarded({
          cmd: [REAL_SYSTEM_NODE, '-e', 'process.exit(0)'],
          cwd: root,
          env: { PATH: '/usr/bin:/bin', NODE_OPTIONS: '--require /nonexistent/poison.js' },
        });
        assert.notEqual(nodeCtrl.code, 0, 'positive control expected /usr/bin/node to fail on poisoned NODE_OPTIONS');

        const allowCargoHome = path.join(root, 'allow-cargo-home');
        const allowRustupHome = path.join(root, 'allow-rustup-home');
        const sentCiTmp = path.join(root, 'sent-ci-tmp');
        const sentCiWork = path.join(root, 'sent-ci-work');
        const sentBaseTmp = path.join(root, 'sent-base-tmp');
        const sentEmptyIgn = path.join(root, 'sent-empty-ign');
        for (const d of [allowCargoHome, allowRustupHome, sentCiTmp, sentCiWork, sentBaseTmp]) {
          fs.mkdirSync(d, { recursive: true });
          fs.writeFileSync(path.join(d, 'keep.txt'), 'keep\n');
        }
        fs.writeFileSync(sentEmptyIgn, 'keep-empty\n');

        const scrubBin = path.join(root, 'scrub-bin');
        const cargoLog = path.join(root, 'scrub-cargo.log');
        const probeRan = path.join(root, 'scrub-probe.ran');
        createStubToolchain(scrubBin, { nodeBinary: REAL_SYSTEM_NODE, cargoLogFile: cargoLog });
        const origCargo = fs.readFileSync(path.join(scrubBin, 'cargo'), 'utf8');
        const scrubProbePy = `
import os, re, sys
allow_cargo_home, allow_rustup_home = sys.argv[1:3]
banned = {
    "IFS", "EXECIGNORE", "BASH_COMPAT",
    "_fleet_ci_fd0", "_fleet_ci_fd1", "_fleet_ci_fd2", "_fleet_ci_fd2_closed",
    "_fleet_ci_fn", "_fleet_ci_env", "_fleet_ci_env_bin",
    "_mk_dir", "_mk_rc", "_mk_canon", "_py_rc",
    "CI_TMPDIR", "CI_WORK", "BASE_TMPDIR", "EMPTY_IGNORE", "CLEANUP_DONE", "IN_GIT_REPO", "STRICT",
    "XDG_CURRENT_DESKTOP", "XDG_SESSION_TYPE", "DESKTOP_SESSION",
    "FIND_PRUNE_ARGS", "FFI_CRATES", "DOMAIN_CRATES", "CLIPPY_OTHER_CRATES", "INKSCAPE_SKIP_TEST", "crate",
    "SCRIPT_SOURCE", "INVOKED_SCRIPT", "SCRIPT_DIR", "INVOKED_DIR",
    "TAR_OPTIONS", "UNZIP", "UNZIPOPT", "GZIP", "BZIP", "BZIP2", "XZ_OPT", "XZ_DEFAULTS",
    "NODE_OPTIONS", "NODE_EXTRA_CA_CERTS", "NPM_CONFIG_REGISTRY", "npm_config_cache", "BUN_INSTALL",
    "CLIPPY_CONF_DIR", "CLIPPY_DISABLE_DOCS_LINKS", "CLIPPY_DENY_WARNINGS",
    "CARGO", "CARGO_ENCODED_RUSTFLAGS", "CARGO_HTTP_PROXY", "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER",
    "RUSTFLAGS", "RUSTDOCFLAGS", "RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER",
    "READLINK_BIN", "PYTHON_BIN", "PYTHON3_BIN", "ENV_BIN", "FIND_BIN", "MKTEMP_BIN", "DIRNAME_BIN", "STAT_BIN",
    "GIT_BIN", "GITLEAKS_BIN", "BASH_BIN", "SH_BIN", "CARGO_BIN", "RUSTC_BIN", "NODE_BIN",
}
leaked = sorted(k for k in banned if k in os.environ)
if leaked:
    sys.stderr.write("SCRUB_ENV_LEAK:" + ",".join(leaked) + "\\n")
    sys.exit(1)
expected = {
    "CARGO_HOME": allow_cargo_home,
    "RUSTUP_HOME": allow_rustup_home,
    "RUSTUP_TOOLCHAIN": "stable",
    "CARGO_BUILD_JOBS": "3",
    "RUST_TEST_THREADS": "3",
    "RAYON_NUM_THREADS": "3",
    "RUST_BACKTRACE": "1",
}
for k, v in expected.items():
    if os.environ.get(k) != v:
        sys.stderr.write(f"ALLOWLIST_MISMATCH:{k}={os.environ.get(k)!r} expected {v!r}\\n")
        sys.exit(1)
for k in ("TMPDIR", "TMP", "TEMP"):
    if not re.search(r"omadesign-ci-work\\.[^/]+/tmp$", os.environ.get(k, "")):
        sys.stderr.write(f"BAD_{k}:{os.environ.get(k)!r}\\n")
        sys.exit(1)
`;
        const shSingleQuote = (s) => `'${s.replace(/'/g, `'\\''`)}'`;
        writeExecutable(
          path.join(scrubBin, 'cargo'),
          origCargo.replace(
            '  *) exit 0 ;;',
            `  test)
    ${shSingleQuote(REAL_PYTHON3)} -I -B -c ${shSingleQuote(scrubProbePy)} ${shSingleQuote(allowCargoHome)} ${shSingleQuote(allowRustupHome)}
    : > ${shSingleQuote(probeRan)}
    exit 0
    ;;
  *) exit 0 ;;`,
          ),
        );

        const internalPoison = {
          IFS: 'a:e:',
          EXECIGNORE: '*',
          BASH_COMPAT: '4.2',
          _fleet_ci_fd0: '99',
          _fleet_ci_fd1: '99',
          _fleet_ci_fd2: '99',
          _fleet_ci_fd2_closed: '1',
          _fleet_ci_fn: 'bad_fn',
          _fleet_ci_env: 'bad_env',
          _fleet_ci_env_bin: '/bad/env',
          _mk_dir: sentCiWork,
          _mk_rc: '9',
          _mk_canon: sentCiWork,
          _py_rc: '9',
          TMP: '/bad/tmp',
          TEMP: '/bad/temp',
          CI_TMPDIR: sentCiTmp,
          CI_WORK: sentCiWork,
          BASE_TMPDIR: sentBaseTmp,
          EMPTY_IGNORE: sentEmptyIgn,
          CLEANUP_DONE: '1',
          IN_GIT_REPO: '1',
          STRICT: '1',
          FIND_PRUNE_ARGS: 'evil',
          FFI_CRATES: 'evil',
          DOMAIN_CRATES: 'evil',
          CLIPPY_OTHER_CRATES: 'evil',
          INKSCAPE_SKIP_TEST: 'evil',
          crate: 'evil',
          SCRIPT_SOURCE: '/bad/script',
          INVOKED_SCRIPT: '/bad/invoked',
          XDG_CURRENT_DESKTOP: 'Hyprland',
          XDG_SESSION_TYPE: 'wayland',
          DESKTOP_SESSION: 'hyprland',
          TAR_OPTIONS: '--checkpoint=1 --checkpoint-action=exec=false',
          UNZIP: '-invalid',
          UNZIPOPT: '-invalid',
          GZIP: '--invalid',
          BZIP: '--invalid',
          BZIP2: '--invalid',
          XZ_OPT: '--invalid',
          XZ_DEFAULTS: '--invalid',
          NODE_OPTIONS: '--require /nonexistent/poison.js',
          NODE_EXTRA_CA_CERTS: '/nonexistent/ca.pem',
          NPM_CONFIG_REGISTRY: 'https://invalid.example.test',
          npm_config_cache: '/nonexistent/npm-cache',
          BUN_INSTALL: '/nonexistent/bun',
          CLIPPY_CONF_DIR: '/nonexistent/clippy',
          CLIPPY_DISABLE_DOCS_LINKS: '1',
          CLIPPY_DENY_WARNINGS: '1',
          CARGO: '/nonexistent/cargo',
          CARGO_ENCODED_RUSTFLAGS: '-C\x1flinker=/nonexistent',
          CARGO_HTTP_PROXY: 'http://127.0.0.1:1',
          CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER: '/nonexistent/ld',
          RUSTFLAGS: '-C linker=/nonexistent/ld',
          RUSTDOCFLAGS: '--invalid',
          RUSTC: '/nonexistent/rustc',
          RUSTC_WRAPPER: '/nonexistent/wrapper',
          RUSTC_WORKSPACE_WRAPPER: '/nonexistent/ws-wrapper',
          READLINK_BIN: '/bad/readlink',
          PYTHON_BIN: '/bad/python3',
          PYTHON3_BIN: '/bad/python3',
          ENV_BIN: '/bad/env',
          FIND_BIN: '/nonexistent/evil-find',
          MKTEMP_BIN: '/bad/mktemp',
          DIRNAME_BIN: '/bad/dirname',
          STAT_BIN: '/bad/stat',
          GIT_BIN: '/bad/git',
          GITLEAKS_BIN: '/bad/gitleaks',
          BASH_BIN: '/bad/bash',
          SH_BIN: '/bad/sh',
          CARGO_BIN: '/bad/cargo',
          RUSTC_BIN: '/bad/rustc',
          NODE_BIN: '/bad/node',
          CARGO_HOME: allowCargoHome,
          RUSTUP_HOME: allowRustupHome,
          RUSTUP_TOOLCHAIN: 'stable',
          CARGO_BUILD_JOBS: '3',
          RUST_TEST_THREADS: '3',
          RAYON_NUM_THREADS: '3',
          RUST_BACKTRACE: '1',
        };

        // (a) --help with poisoned internal vars succeeds without touching caller sentinels
        const helpInt = await runGuarded({
          cmd: [REAL_BASH, '--', CI_LOCAL, '--help'],
          cwd: repoDir,
          env: buildCleanEnv({ homeDir, tmpDir, binDir: scrubBin, repoDir, extra: internalPoison }),
        });
        assert.equal(helpInt.code, 0, helpInt.stderr);

        // (b) post-trap failure (TMPDIR=/) fails cleanly without deleting caller CI_TMPDIR/CI_WORK sentinels
        const postTrapFail = await runGuarded({
          cmd: [REAL_BASH, '--', CI_LOCAL],
          cwd: repoDir,
          env: buildCleanEnv({ homeDir, tmpDir: '/', binDir: scrubBin, repoDir, extra: internalPoison }),
        });
        assert.equal(postTrapFail.code, 1, postTrapFail.stderr);
        assert.match(postTrapFail.stderr, /refusing root directory as TMPDIR/);

        // (c) full clean run scrubs internal vars, keeps strict=0, cleans real dirs despite CLEANUP_DONE=1, preserves allowlist & sentinels
        const res = await runGuarded({
          cmd: [REAL_BASH, '--', CI_LOCAL],
          cwd: repoDir,
          env: buildCleanEnv({ homeDir, tmpDir, binDir: scrubBin, repoDir, extra: internalPoison }),
          timeoutMs: 25000,
        });
        assert.equal(res.timedOut, false);
        assert.equal(res.code, 0, `dynamic env scrub failed: ${res.stdout}\n${res.stderr}`);
        assert.ok(fs.existsSync(probeRan), 'dynamic env scrub probe did not run');
        assert.match(res.stdout, /\bstrict=0\b/, `caller STRICT=1 leaked into mode: ${res.stdout}`);
        const cargoCalls = fs.readFileSync(cargoLog, 'utf8');
        assert.match(cargoCalls, /--test-threads=3/, `expected --test-threads=3 in cargo argv:\n${cargoCalls}`);
        assert.deepEqual(fs.readdirSync(tmpDir), [], 'dynamic env scrub leaked tmpDir despite CLEANUP_DONE=1');

        for (const sdir of [sentCiTmp, sentCiWork, sentBaseTmp]) {
          assert.equal(fs.readFileSync(path.join(sdir, 'keep.txt'), 'utf8'), 'keep\n', `caller dir sentinel damaged: ${sdir}`);
        }
        assert.equal(fs.readFileSync(sentEmptyIgn, 'utf8'), 'keep-empty\n', 'caller file sentinel damaged');
      });
    }),

    t.test('deterministic two-way handshake SIGTERM + SIGINT storm cleanup (unset TMPDIR & adopted TMPDIR; non-empty 0500 subdirs removed, sentinels preserved)', async () => {
      await withFixture(async ({ root, repoDir }) => {
        const sigBin = path.join(root, 'sig-bin');
        const readyFile = path.join(root, 'stage.ready');
        const inCleanupFile = path.join(root, 'in-cleanup.ready');
        const stormDoneFile = path.join(root, 'storm-done.ready');
        createStubToolchain(sigBin, { includeSystemCoreutils: true });

        // Wrap rm in sigBin so cleanup() signals entry when removing omadesign-ci-work.*
        // and pauses cleanly (bounded) until the test delivers a multi-SIGINT storm!
        fs.rmSync(path.join(sigBin, 'rm'), { force: true });
        writeExecutable(
          path.join(sigBin, 'rm'),
          `#!${REAL_BASH}
set -euo pipefail
_pause=0
for _a in "$@"; do
  case "\${_a##*/}" in
    omadesign-ci-work.*) _pause=1 ;;
  esac
done
if (( _pause == 1 )) && [[ ! -f ${JSON.stringify(inCleanupFile)} ]]; then
  : > ${JSON.stringify(`${inCleanupFile}.tmp`)}
  mv -- ${JSON.stringify(`${inCleanupFile}.tmp`)} ${JSON.stringify(inCleanupFile)}
  _w=0
  while (( _w < 150 )) && [[ ! -f ${JSON.stringify(stormDoneFile)} ]]; do
    ${JSON.stringify(REAL_SLEEP)} 0.02
    _w=$((_w + 1))
  done
fi
exec ${JSON.stringify(REAL_RM)} "$@"
`,
        );

        // Stage 5d stub plants non-empty 0500 $TMPDIR/ro-sub/pinned, writes ready sentinel atomically, and waits for SIGTERM.
        fs.writeFileSync(
          path.join(repoDir, 'scripts', 'raw-qualification.mjs'),
          `import fs from 'node:fs';
import path from 'node:path';
const roDir = path.join(process.env.TMPDIR, 'ro-sub');
fs.mkdirSync(roDir, { recursive: true, mode: 0o700 });
fs.writeFileSync(path.join(roDir, 'pinned'), 'keep');
fs.chmodSync(roDir, 0o500);
fs.writeFileSync(${JSON.stringify(`${readyFile}.tmp`)}, process.env.TMPDIR + '\\n');
fs.renameSync(${JSON.stringify(`${readyFile}.tmp`)}, ${JSON.stringify(readyFile)});
setTimeout(() => {}, 30000);
`,
        );
        await gitCmd(repoDir, 'add', 'scripts/raw-qualification.mjs');
        await gitCmd(repoDir, 'commit', '-q', '-m', 'Add two-way signal storm pause stub');

        async function runSignalStorm(mode, { sigHome, adoptedTmp }) {
          for (const f of [
            readyFile, `${readyFile}.tmp`,
            inCleanupFile, `${inCleanupFile}.tmp`,
            stormDoneFile, `${stormDoneFile}.tmp`,
          ]) {
            fs.rmSync(f, { force: true });
          }

          const cacheDir = path.join(sigHome, '.cache');
          const roExtra = [];
          const child = spawn(REAL_BASH, ['--', CI_LOCAL], {
            cwd: repoDir,
            env: buildCleanEnv({
              homeDir: sigHome,
              tmpDir: adoptedTmp,
              binDir: sigBin,
              repoDir,
              includeSystemPath: false,
            }),
            detached: true,
            stdio: ['ignore', 'pipe', 'pipe'],
          });
          const outChunks = [];
          const errChunks = [];
          child.stdout.on('data', (c) => outChunks.push(c));
          child.stderr.on('data', (c) => errChunks.push(c));

          const exitPromise = new Promise((resolve) => {
            child.on('close', (code, signal) => resolve({ code, signal }));
          });

          const waitForFile = async (p, label, timeoutMs = 15000) => {
            const deadline = Date.now() + timeoutMs;
            while (Date.now() < deadline) {
              if (fs.existsSync(p)) return;
              if (child.exitCode !== null || child.signalCode !== null) {
                throw new Error(`${mode} ${label}: child exited early (code=${child.exitCode} sig=${child.signalCode}): ${Buffer.concat(errChunks).toString('utf8')}`);
              }
              await new Promise((r) => setTimeout(r, 20));
            }
            throw new Error(`${mode}: timed out waiting for ${label}`);
          };

          try {
            await waitForFile(readyFile, 'Stage 5d ready sentinel', 20000);
            const workTmp = fs.readFileSync(readyFile, 'utf8').trim();
            const ciWork = path.dirname(workTmp);
            const roSub = path.join(workTmp, 'ro-sub');
            roExtra.push(roSub);
            assert.ok(fs.existsSync(path.join(roSub, 'pinned')), `${mode}: expected non-empty 0500 ro-sub/pinned`);

            const outSoFar = Buffer.concat(outChunks).toString('utf8');
            const bannerTmp = outSoFar.match(/tmpdir=(\S+)/)?.[1] || '';
            assert.equal(bannerTmp, workTmp, `${mode}: banner tmpdir mismatch (${bannerTmp} vs ${workTmp})`);

            let ciTmpDirs = [];
            if (mode === 'unset_tmp') {
              ciTmpDirs = fs.readdirSync(cacheDir)
                .filter((e) => e.startsWith('omadesign-ci-tmp.'))
                .map((e) => path.join(cacheDir, e));
              assert.equal(ciTmpDirs.length, 1, `${mode}: expected 1 CI_TMPDIR, got ${JSON.stringify(ciTmpDirs)}`);
              assert.equal(path.dirname(ciWork), ciTmpDirs[0], `${mode}: expected CI_WORK inside CI_TMPDIR`);
              const roSib = path.join(ciTmpDirs[0], 'ro-sib');
              fs.mkdirSync(roSib, { recursive: true, mode: 0o700 });
              fs.writeFileSync(path.join(roSib, 'pinned'), 'keep');
              fs.chmodSync(roSib, 0o500);
              roExtra.push(roSib);
            } else {
              assert.equal(path.dirname(ciWork), adoptedTmp, `${mode}: expected CI_WORK inside adoptedTmp`);
            }

            // Deliver SIGTERM -> wait for rm wrapper to confirm cleanup() is active
            process.kill(-child.pid, 'SIGTERM');
            await waitForFile(inCleanupFile, 'in-cleanup.ready inside wrapper rm', 12000);

            // Deliver multi-SIGINT storm while cleanup() is paused; unguarded kill proves no ESRCH (cleanup alive & masked)
            for (let s = 0; s < 2; s++) {
              process.kill(-child.pid, 'SIGINT');
              await new Promise((r) => setTimeout(r, 20));
            }

            fs.writeFileSync(`${stormDoneFile}.tmp`, '1\n');
            fs.renameSync(`${stormDoneFile}.tmp`, stormDoneFile);

            const exitRes = await Promise.race([
              exitPromise,
              new Promise((_, rej) => setTimeout(() => rej(new Error(`${mode}: timed out waiting for exit`)), 15000)),
            ]);
            assert.equal(exitRes.signal, null, `${mode}: expected trapped exit (signal=null), got ${exitRes.signal}`);
            assert.equal(exitRes.code, 143, `${mode}: expected exit 143 under SIGTERM+SIGINT storm, got ${exitRes.code}: ${Buffer.concat(errChunks).toString('utf8')}`);

            for (const p of [workTmp, ciWork, ...ciTmpDirs]) {
              assert.ok(!fs.existsSync(p), `${mode}: leaked scratch dir after signal storm: ${p}`);
            }
            if (mode === 'unset_tmp') {
              assert.deepEqual(fs.readdirSync(cacheDir).sort(), ['keep-sentinel']);
              assert.equal(fs.readFileSync(path.join(cacheDir, 'keep-sentinel', 'ok.txt'), 'utf8'), 'keep\n');
            } else {
              assert.deepEqual(fs.readdirSync(adoptedTmp).sort(), ['output.fifo']);
              assert.equal(fs.readFileSync(path.join(adoptedTmp, 'output.fifo'), 'utf8'), 'keep-fifo\n');
              if (fs.existsSync(cacheDir)) {
                const leakedCi = fs.readdirSync(cacheDir).filter((e) => e.startsWith('omadesign-ci-tmp.'));
                assert.deepEqual(leakedCi, [], `${mode}: unexpected omadesign-ci-tmp.* in cache`);
              }
            }
          } finally {
            try {
              fs.writeFileSync(`${stormDoneFile}.tmp`, '1\n');
              fs.renameSync(`${stormDoneFile}.tmp`, stormDoneFile);
            } catch {
              // ignore
            }
            try {
              process.kill(-child.pid, 'SIGKILL');
            } catch {
              // already exited
            }
            for (const d of roExtra) {
              try {
                if (fs.existsSync(d)) fs.chmodSync(d, 0o700);
              } catch {
                // ignore
              }
            }
          }
        }

        // Mode 1: unset TMPDIR (non-empty 0500 subdirs in BOTH CI_WORK/tmp and CI_TMPDIR; keep-sentinel intact)
        const homeUnset = path.join(root, 'sig-home-unset');
        fs.mkdirSync(path.join(homeUnset, '.cache', 'keep-sentinel'), { recursive: true });
        fs.writeFileSync(path.join(homeUnset, '.cache', 'keep-sentinel', 'ok.txt'), 'keep\n');
        await runSignalStorm('unset_tmp', { sigHome: homeUnset, adoptedTmp: undefined });

        // Mode 2: in-HOME adopted TMPDIR (non-empty 0500 subdir in CI_WORK/tmp; output.fifo sentinel intact)
        const homeAdopted = path.join(root, 'sig-home-adopted');
        const adoptedTmp = path.join(homeAdopted, 'tmp');
        fs.mkdirSync(adoptedTmp, { recursive: true });
        fs.writeFileSync(path.join(adoptedTmp, 'output.fifo'), 'keep-fifo\n');
        await runSignalStorm('adopted_tmp', { sigHome: homeAdopted, adoptedTmp });
      });
    }),
  ]);
});

test('ci-local.sh fleet-ci 3fed0a7 (29c78c9 + warnings.showwarning + bidirectional _mk_dir) adversarial regressions', async (t) => {
  await t.test('builtin export -n -- IFS positive control, unexported child IFS, and POSIXLY_CORRECT smuggling combo', async () => {
    await withFixture(async ({ root, homeDir, tmpDir, repoDir }) => {
      // Positive control: resetting IFS without `export -n -- IFS` leaves IFS exported in child os.environ
      const ifsCtrl = await runGuarded({
        cmd: [
          REAL_BASH,
          '-c',
          `IFS=$' \\t\\n'; ${JSON.stringify(REAL_PYTHON3)} -I -B -c 'import os, sys; print("EXPORTED:" + repr(os.environ.get("IFS"))); sys.exit(0 if "IFS" in os.environ else 1)'`,
        ],
        cwd: root,
        env: { PATH: '/usr/bin:/bin', IFS: 'a:e:' },
      });
      assert.equal(ifsCtrl.timedOut, false);
      assert.equal(ifsCtrl.signal, null);
      assert.equal(ifsCtrl.code, 0, `IFS export positive control failed: ${ifsCtrl.stdout}${ifsCtrl.stderr}`);
      assert.match(ifsCtrl.stdout, /EXPORTED:/);

      // Hardened ci-local.sh: caller-exported IFS="a:e:" is NOT exported to child processes while shell IFS is default
      const ifsBin = path.join(root, 'ifs-bin');
      const ifsProbeRan = path.join(root, 'ifs-probe.ran');
      createStubToolchain(ifsBin);
      const origCargo = fs.readFileSync(path.join(ifsBin, 'cargo'), 'utf8');
      writeExecutable(
        path.join(ifsBin, 'cargo'),
        origCargo.replace(
          '  *) exit 0 ;;',
          () => `  test)
    if [[ "$IFS" != $' \\t\\n' ]]; then
      echo "BAD_SHELL_IFS" >&2
      exit 91
    fi
    ${JSON.stringify(REAL_PYTHON3)} -I -B -c 'import os, sys; sys.exit(92 if "IFS" in os.environ else 0)'
    : > ${JSON.stringify(ifsProbeRan)}
    exit 0
    ;;
  *) exit 0 ;;`,
        ),
      );

      const ifsRes = await runGuarded({
        cmd: [REAL_BASH, '--', CI_LOCAL],
        cwd: repoDir,
        env: buildCleanEnv({
          homeDir,
          tmpDir,
          binDir: ifsBin,
          repoDir,
          extra: { IFS: 'a:e:' },
        }),
        timeoutMs: 25000,
      });
      assert.equal(ifsRes.timedOut, false);
      assert.equal(ifsRes.signal, null);
      assert.equal(ifsRes.code, 0, `export -n -- IFS full run failed: ${ifsRes.stdout}\n${ifsRes.stderr}`);
      assert.ok(fs.existsSync(ifsProbeRan), 'IFS child probe did not run');
      assert.match(ifsRes.stdout, /ALL STAGES PASSED/);
      assert.deepEqual(fs.readdirSync(tmpDir), [], 'IFS test leaked tmpDir');

      // Combined POSIXLY_CORRECT (1 and "") + BASH_FUNC_my-cmd%% + exported IFS="a:e:" fails closed cleanly
      for (const pc of ['1', '']) {
        const smRes = await runGuarded({
          cmd: [REAL_BASH, '--', CI_LOCAL],
          cwd: repoDir,
          env: buildCleanEnv({
            homeDir,
            tmpDir,
            binDir: ifsBin,
            repoDir,
            extra: {
              IFS: 'a:e:',
              POSIXLY_CORRECT: pc,
              'BASH_FUNC_my-cmd%%': '() { return 0; }',
            },
          }),
        });
        assert.equal(smRes.timedOut, false);
        assert.equal(smRes.signal, null);
        assert.equal(smRes.code, 1, `POSIXLY_CORRECT=${JSON.stringify(pc)} + IFS smuggle expected rc=1: ${smRes.stderr}`);
        assert.match(smRes.stderr, /ERROR \[ci-local\]: refusing residual BASH_FUNC_\* environment variable: BASH_FUNC_my-cmd%%/);
      }
      assert.deepEqual(fs.readdirSync(tmpDir), [], 'POSIXLY_CORRECT+IFS test leaked tmpDir');
    });
  });

  await t.test('CPython 120 direct os.write(2, ...) & warnings.showwarning direct-FD-2 under 2>&- (EBADF) & broken-pipe EPIPE (positive controls + end-to-end + extracted blocks)', async () => {
    await withFixture(async ({ root, homeDir, tmpDir, binDir, repoDir }) => {
      // 1) Positive controls proving CPython exits 120 on broken-pipe EPIPE & Bash 5.3 2>&- without direct-FD-2 hooks
      const pcStderr = await runGuardedEpipe({
        cmd: [
          REAL_PYTHON3,
          '-I',
          '-B',
          '-c',
          'import sys\ntry:\n    sys.stderr.write("boom\\n")\n    sys.stderr.flush()\nexcept OSError:\n    pass\nsys.exit(1)',
        ],
        cwd: root,
        env: { PATH: '/usr/bin:/bin' },
      });
      assert.equal(pcStderr.timedOut, false);
      assert.equal(pcStderr.signal, null);
      assert.equal(pcStderr.code, 120, `expected EPIPE sys.stderr.write positive control to exit 120, got ${pcStderr.code}`);

      const pcWarn = await runGuardedEpipe({
        cmd: [
          REAL_PYTHON3,
          '-I',
          '-B',
          '-c',
          'import warnings\nwarnings.warn("boom-warn", UserWarning)\n',
        ],
        cwd: root,
        env: { PATH: '/usr/bin:/bin' },
      });
      assert.equal(pcWarn.timedOut, false);
      assert.equal(pcWarn.signal, null);
      assert.equal(pcWarn.code, 120, `expected EPIPE warnings.warn() positive control to exit 120, got ${pcWarn.code}`);

      const verOut = execFileSync(REAL_BASH, ['-c', 'printf "%s.%s\\n" "${BASH_VERSINFO[0]}" "${BASH_VERSINFO[1]}"'], {
        encoding: 'utf8',
        env: { PATH: '/usr/bin:/bin' },
      }).trim();
      const [bMaj, bMin] = verOut.split('.').map(Number);
      if (bMaj > 5 || (bMaj === 5 && bMin >= 3)) {
        const pcCmdSub = path.join(root, 'pc-cmdsub-120.sh');
        writeExecutable(
          pcCmdSub,
          `#!${REAL_BASH}\nexec 2>&-\nx="$(${JSON.stringify(REAL_PYTHON3)} -I -B -c 'import sys; sys.stderr.write("boom\\n"); sys.exit(1)')"\n`,
        );
        const pcFd2 = await runGuarded({
          cmd: [REAL_BASH, '--', pcCmdSub],
          cwd: root,
          env: { PATH: '/usr/bin:/bin' },
          closeFds: [2],
        });
        assert.equal(pcFd2.timedOut, false);
        assert.equal(pcFd2.signal, null);
        assert.equal(pcFd2.code, 120, `expected Bash 5.3 2>&- cmdsub sys.stderr positive control to exit 120, got ${pcFd2.code}`);
      }

      // 2) End-to-end ci-local.sh validate_dir_py error paths under broken-pipe EPIPE -> exact rc=1 (never 120)
      const roCacheHome = path.join(root, 'epipe-ro-home');
      fs.mkdirSync(path.join(roCacheHome, '.cache'), { recursive: true, mode: 0o700 });
      fs.chmodSync(path.join(roCacheHome, '.cache'), 0o500);
      try {
        for (const [label, envObj] of [
          ['TMPDIR=/', buildCleanEnv({ homeDir, tmpDir: '/', binDir, repoDir })],
          ['FLEET_CI_REPO_DIR=/', buildCleanEnv({ homeDir, tmpDir, binDir, repoDir: '/' })],
          ['HOME=/', buildCleanEnv({ homeDir: '/', tmpDir, binDir, repoDir })],
          ['0500 HOME/.cache', buildCleanEnv({ homeDir: roCacheHome, tmpDir: undefined, binDir, repoDir })],
        ]) {
          const epRes = await runGuardedEpipe({
            cmd: [REAL_BASH, '--', CI_LOCAL],
            cwd: repoDir,
            env: envObj,
          });
          assert.equal(epRes.timedOut, false, `EPIPE validate_dir_py ${label} timed out`);
          assert.equal(epRes.signal, null, `EPIPE validate_dir_py ${label} signal=${epRes.signal}`);
          assert.equal(epRes.code, 1, `EPIPE validate_dir_py ${label} expected rc=1 (not 120), got ${epRes.code}`);
        }
      } finally {
        fs.chmodSync(path.join(roCacheHome, '.cache'), 0o700);
      }

      // 3) Silent verifying gitleaks stub (avoids Go gitleaks SIGPIPE under EPIPE) + non-git copy_for_scan_batch EPIPE error paths
      const epipeBin = path.join(root, 'epipe-bin');
      const epipeGlLog = path.join(root, 'epipe-gl.log');
      createStubToolchain(epipeBin, { includeGitleaks: false });
      writeExecutable(
        path.join(epipeBin, 'gitleaks'),
        `#!${REAL_PYTHON3}
import os, sys
mode = sys.argv[1] if len(sys.argv) > 1 else ""
if mode == "dir":
    scan_root = sys.argv[-1]
    found = []
    for dp, dns, fns in os.walk(scan_root, followlinks=False):
        for n in dns + fns:
            if os.path.islink(os.path.join(dp, n)):
                sys.exit(97)
        for fn in fns:
            found.append(os.path.relpath(os.path.join(dp, fn), scan_root))
    with open(${JSON.stringify(epipeGlLog)}, "w", encoding="utf-8") as f:
        f.write("\\n".join(sorted(found)) + "\\n")
elif mode == "git":
    with open(${JSON.stringify(epipeGlLog)}, "a", encoding="utf-8") as f:
        f.write("GIT_SCAN\\n")
sys.exit(0)
`,
      );

      // Non-git FIFO and external leaf symlink fail inside copy_for_scan_batch BEFORE gitleaks dir -> exact rc=1 (never 120/141/timeout)
      const extSecret = path.join(root, 'epipe-ext.txt');
      fs.writeFileSync(extSecret, 'outside\n');
      for (const kind of ['fifo', 'symlink']) {
        const ngRepo = path.join(root, `epipe-ng-${kind}`);
        populateStubRepo(ngRepo);
        if (kind === 'fifo') {
          await execFile(REAL_MKFIFO, ['-m', '0600', path.join(ngRepo, 'pipe.fifo')]);
        } else {
          fs.symlinkSync(extSecret, path.join(ngRepo, 'leaf.link'));
        }
        fs.rmSync(epipeGlLog, { force: true });
        const ngRes = await runGuardedEpipe({
          cmd: [REAL_BASH, '--', CI_LOCAL],
          cwd: ngRepo,
          env: buildCleanEnv({ homeDir, tmpDir, binDir: epipeBin, repoDir: ngRepo }),
          timeoutMs: 25000,
        });
        assert.equal(ngRes.timedOut, false, `EPIPE non-git copy_for_scan_batch ${kind} hung!`);
        assert.equal(ngRes.signal, null, `EPIPE non-git copy_for_scan_batch ${kind} signal=${ngRes.signal}`);
        assert.equal(ngRes.code, 1, `EPIPE non-git copy_for_scan_batch ${kind} expected rc=1 (not 120), got ${ngRes.code}`);
        assert.match(ngRes.stdout, /=== \[ci-local\] gitleaks secret scan ===/);
        assert.ok(!fs.existsSync(epipeGlLog), `EPIPE non-git ${kind} should fail in copy_for_scan_batch before gitleaks dir runs`);
        assert.deepEqual(fs.readdirSync(tmpDir), [], `EPIPE non-git ${kind} leaked tmpDir`);
      }

      // 4) Two separate clean EPIPE full runs:
      //    (a) --skip-gitleaks (proves warn() + full pipeline under EPIPE -> rc=0)
      //    (b) without --skip-gitleaks using silent verifying stub gitleaks on git repo with untracked file (proves copy_for_scan_batch stages & passes under EPIPE -> rc=0)
      const skipEpipeRes = await runGuardedEpipe({
        cmd: [REAL_BASH, '--', CI_LOCAL, '--skip-gitleaks'],
        cwd: repoDir,
        env: buildCleanEnv({ homeDir, tmpDir, binDir, repoDir }),
        timeoutMs: 25000,
      });
      assert.equal(skipEpipeRes.timedOut, false);
      assert.equal(skipEpipeRes.signal, null);
      assert.equal(skipEpipeRes.code, 0, `EPIPE --skip-gitleaks clean run failed: ${skipEpipeRes.stdout}`);
      assert.match(skipEpipeRes.stdout, /ALL STAGES PASSED/);
      assert.deepEqual(fs.readdirSync(tmpDir), [], 'EPIPE --skip-gitleaks leaked tmpDir');

      const untrackedProbe = path.join(repoDir, 'epipe-untracked-clean.txt');
      fs.writeFileSync(untrackedProbe, 'clean untracked content\n');
      fs.rmSync(epipeGlLog, { force: true });
      try {
        const stubEpipeRes = await runGuardedEpipe({
          cmd: [REAL_BASH, '--', CI_LOCAL],
          cwd: repoDir,
          env: buildCleanEnv({ homeDir, tmpDir, binDir: epipeBin, repoDir }),
          timeoutMs: 25000,
        });
        assert.equal(stubEpipeRes.timedOut, false);
        assert.equal(stubEpipeRes.signal, null);
        assert.equal(stubEpipeRes.code, 0, `EPIPE silent-stub full run failed: ${stubEpipeRes.stdout}`);
        assert.match(stubEpipeRes.stdout, /ALL STAGES PASSED/);
        assert.ok(fs.existsSync(epipeGlLog), 'EPIPE silent-stub gitleaks did not run');
        const glLogged = fs.readFileSync(epipeGlLog, 'utf8');
        assert.match(glLogged, /epipe-untracked-clean\.txt/, `Expected staged untracked file in stub log:\n${glLogged}`);
        assert.deepEqual(fs.readdirSync(tmpDir), [], 'EPIPE silent-stub run leaked tmpDir');
      } finally {
        fs.rmSync(untrackedProbe, { force: true });
      }

      // 5) 4-way extracted-block warnings.showwarning direct-FD-2 verification on BOTH verbatim <<'PY' heredocs
      const ciSrc = fs.readFileSync(CI_LOCAL, 'utf8');
      const pyBlocks = [...ciSrc.matchAll(/<<'PY'\n([\s\S]*?)\nPY\n/g)].map((m) => m[1]);
      assert.equal(pyBlocks.length, 2, `Expected exactly 2 inline PY heredocs in ci-local.sh, got ${pyBlocks.length}`);

      const wbRepo = path.join(root, 'warn-block-repo');
      fs.mkdirSync(wbRepo, { recursive: true });
      fs.writeFileSync(path.join(wbRepo, 'clean.txt'), 'ok\n');
      const wbGoodNul = path.join(root, 'wb-good.nul');
      const wbBadNul = path.join(root, 'wb-bad.nul');
      fs.writeFileSync(wbGoodNul, 'clean.txt\0');
      fs.writeFileSync(wbBadNul, '../escape.txt\0');
      const wbScanDir = path.join(root, 'wb-scan');

      const hookLine = 'warnings.showwarning = _showwarning';
      const warnInject = `${hookLine}\nwarnings.warn("ci-local-direct-fd2-warn", UserWarning)`;
      const delegInject = `${hookLine}\nimport io as _io\n_wbuf = _io.StringIO()\nwarnings.showwarning("explicit-file-target", UserWarning, "probe.py", 1, file=_wbuf)\nassert "explicit-file-target" in _wbuf.getvalue(), f"delegation failed: {_wbuf.getvalue()!r}"`;
      const disableInject = `# disabled for positive control\nwarnings.warn("ci-local-direct-fd2-warn", UserWarning)`;

      const blockSpecs = [
        {
          name: 'validate_dir_py',
          code: pyBlocks[0],
          happyArgs: () => ['dir', wbRepo, 'warn probe dir'],
          failArgs: () => ['dir', '/', 'warn probe dir'],
        },
        {
          name: 'copy_for_scan_batch',
          code: pyBlocks[1],
          happyArgs: () => {
            fs.rmSync(wbScanDir, { recursive: true, force: true });
            fs.mkdirSync(wbScanDir, { recursive: true, mode: 0o700 });
            return ['nongit', wbRepo, wbScanDir, '', wbGoodNul];
          },
          failArgs: () => {
            fs.rmSync(wbScanDir, { recursive: true, force: true });
            fs.mkdirSync(wbScanDir, { recursive: true, mode: 0o700 });
            return ['nongit', wbRepo, wbScanDir, '', wbBadNul];
          },
        },
      ];

      for (const spec of blockSpecs) {
        assert.ok(spec.code.includes(hookLine), `${spec.name} missing '${hookLine}'`);
        const disabledCode = spec.code.replace(hookLine, () => disableInject);
        const hardenedCode = spec.code.replace(hookLine, () => warnInject);
        const delegCode = spec.code.replace(hookLine, () => delegInject);
        assert.notEqual(disabledCode, spec.code);
        assert.notEqual(hardenedCode, spec.code);
        assert.notEqual(delegCode, spec.code);

        // (a) Positive control: without warnings.showwarning hook, warnings.warn() exits 120 under EPIPE!
        const ctrl = await runGuardedEpipe({
          cmd: [REAL_PYTHON3, '-I', '-B', '-c', disabledCode, ...spec.happyArgs()],
          cwd: root,
          env: { PATH: '/usr/bin:/bin' },
        });
        assert.equal(ctrl.timedOut, false);
        assert.equal(ctrl.signal, null);
        assert.equal(ctrl.code, 120, `${spec.name} unhooked warnings.warn() EPIPE positive control expected 120, got ${ctrl.code}`);

        // (b) Hardened under EPIPE AND 2>&- (both happy path rc=0 and fail path rc=1; NEVER 120!)
        for (const [pathKind, argsFn, expectedRc] of [
          ['happy', spec.happyArgs, 0],
          ['fail', spec.failArgs, 1],
        ]) {
          const ep = await runGuardedEpipe({
            cmd: [REAL_PYTHON3, '-I', '-B', '-c', hardenedCode, ...argsFn()],
            cwd: root,
            env: { PATH: '/usr/bin:/bin' },
          });
          assert.equal(ep.timedOut, false);
          assert.equal(ep.signal, null);
          assert.equal(ep.code, expectedRc, `${spec.name} (${pathKind}) EPIPE expected rc=${expectedRc}, got ${ep.code}`);

          const fd2 = await runGuarded({
            cmd: [REAL_PYTHON3, '-I', '-B', '-c', hardenedCode, ...argsFn()],
            cwd: root,
            env: { PATH: '/usr/bin:/bin' },
            closeFds: [2],
          });
          assert.equal(fd2.timedOut, false);
          assert.equal(fd2.signal, null);
          assert.equal(fd2.code, expectedRc, `${spec.name} (${pathKind}) 2>&- expected rc=${expectedRc}, got ${fd2.code}`);
        }

        // (c) Open FD 2 actually emits the formatted warning (proving direct-FD-2 emission, not silent drop)
        const openRes = await runGuarded({
          cmd: [REAL_PYTHON3, '-I', '-B', '-c', hardenedCode, ...spec.happyArgs()],
          cwd: root,
          env: { PATH: '/usr/bin:/bin' },
        });
        assert.equal(openRes.timedOut, false);
        assert.equal(openRes.signal, null);
        assert.equal(openRes.code, 0, `${spec.name} open FD-2 failed: ${openRes.stderr}`);
        assert.match(openRes.stderr, /UserWarning: ci-local-direct-fd2-warn/, `${spec.name} did not emit warning to open FD 2: ${openRes.stderr}`);

        // (d) Explicit file=io.StringIO() delegates cleanly to _orig_showwarning
        const delRes = await runGuarded({
          cmd: [REAL_PYTHON3, '-I', '-B', '-c', delegCode, ...spec.happyArgs()],
          cwd: root,
          env: { PATH: '/usr/bin:/bin' },
        });
        assert.equal(delRes.timedOut, false);
        assert.equal(delRes.signal, null);
        assert.equal(delRes.code, 0, `${spec.name} explicit file= delegation failed: ${delRes.stderr}`);
      }
    });
  });

  await t.test('bidirectional _mk_dir repo-overlap protection across BOTH CI_TMPDIR and CI_WORK sites (never deleting nested REPO_DIR)', async () => {
    await withFixture(async ({ root }) => {
      const ovBin = path.join(root, 'ov-mktemp-bin');
      const ovCountFile = path.join(root, 'ov-mktemp.count');
      createStubToolchain(ovBin, { includeMktemp: false, includeSystemCoreutils: true });
      writeExecutable(
        path.join(ovBin, 'mktemp'),
        `#!${REAL_BASH}
set -euo pipefail
n=0
if [[ -f ${JSON.stringify(ovCountFile)} ]]; then
  read -r n < ${JSON.stringify(ovCountFile)} || n=0
fi
n=$((n + 1))
printf '%d\\n' "$n" > ${JSON.stringify(ovCountFile)}
printf '%s\\n' "\${HOSTILE_MKTEMP_OUT}"
exit 0
`,
      );

      const ovHome = path.join(root, 'ov-home');
      const ovCache = path.join(ovHome, '.cache');
      const ovTmp = path.join(ovHome, 'tmp');
      fs.mkdirSync(ovCache, { recursive: true });
      fs.mkdirSync(ovTmp, { recursive: true });

      const sites = [
        {
          label: 'CI_TMPDIR',
          parent: ovCache,
          wrapName: 'omadesign-ci-tmp.wrap',
          tmpArg: undefined,
          errRe: /Refusing TMPDIR overlapping repository directory/,
        },
        {
          label: 'CI_WORK',
          parent: ovTmp,
          wrapName: 'omadesign-ci-work.wrap',
          tmpArg: ovTmp,
          errRe: /Refusing CI work directory overlapping repository directory/,
        },
      ];

      for (const s of sites) {
        const wrapDir = path.join(s.parent, s.wrapName);
        const nestedRepo = path.join(wrapDir, 'repo');
        populateStubRepo(nestedRepo);
        fs.writeFileSync(path.join(nestedRepo, 'keep-repo.txt'), `KEEP_${s.label}_REPO\n`);
        await initGitRepo(nestedRepo);
        fs.rmSync(ovCountFile, { force: true });

        try {
          const ovRes = await runGuarded({
            cmd: [REAL_BASH, '--', CI_LOCAL],
            cwd: root,
            env: buildCleanEnv({
              homeDir: ovHome,
              tmpDir: s.tmpArg,
              binDir: ovBin,
              repoDir: nestedRepo,
              includeSystemPath: false,
              extra: { HOSTILE_MKTEMP_OUT: wrapDir },
            }),
          });
          assert.equal(ovRes.timedOut, false);
          assert.equal(ovRes.signal, null);
          assert.equal(ovRes.code, 1, `bidirectional _mk_dir ${s.label} expected rc=1: ${ovRes.stdout}${ovRes.stderr}`);
          const count = fs.existsSync(ovCountFile) ? fs.readFileSync(ovCountFile, 'utf8').trim() : '0';
          assert.equal(count, '1', `bidirectional _mk_dir ${s.label} vacuous: mktemp count=${count} stderr=${ovRes.stderr}`);
          assert.match(ovRes.stderr, s.errRe, `bidirectional _mk_dir ${s.label} unexpected stderr: ${ovRes.stderr}`);
          assert.equal(
            fs.readFileSync(path.join(nestedRepo, 'keep-repo.txt'), 'utf8'),
            `KEEP_${s.label}_REPO\n`,
            `bidirectional _mk_dir ${s.label} DELETED nested repository!`,
          );
        } finally {
          fs.rmSync(wrapDir, { recursive: true, force: true });
        }
        assert.deepEqual(fs.readdirSync(s.parent), [], `bidirectional _mk_dir ${s.label} leaked entries in ${s.parent}`);
      }
    });
  });

  await t.test("'..' symlink-traversal closure across FLEET_CI_REPO_DIR, git_top, and $0 (incl. bash_source_fullpath) + clean leading ../ positive pass", async () => {
    await withFixture(async ({ root, homeDir, tmpDir, binDir }) => {
      const ddRoot = path.join(root, 'dotdot');
      const realSub = path.join(ddRoot, 'real_sub');
      const otherSub = path.join(ddRoot, 'other_sub');
      const symSub = path.join(ddRoot, 'sym_sub');
      const ddRepo = path.join(ddRoot, 'repo');

      fs.mkdirSync(realSub, { recursive: true });
      fs.mkdirSync(otherSub, { recursive: true });
      fs.symlinkSync(realSub, symSub);

      // Copy the REAL ci-local.sh into ddRepo so $0 tests are strictly non-vacuous
      populateStubRepo(ddRepo);
      fs.copyFileSync(CI_LOCAL, path.join(ddRepo, 'scripts', 'ci-local.sh'));
      fs.chmodSync(path.join(ddRepo, 'scripts', 'ci-local.sh'), 0o755);
      await initGitRepo(ddRepo);

      // 1) Negative: FLEET_CI_REPO_DIR with absolute & non-leading relative '..' symlink-traversal MUST fail closed
      for (const badRepo of [`${ddRoot}/sym_sub/../repo`, 'sym_sub/../repo', './sym_sub/../repo']) {
        const res = await runGuarded({
          cmd: [REAL_BASH, '--', CI_LOCAL],
          cwd: ddRoot,
          env: buildCleanEnv({ homeDir, tmpDir, binDir, repoDir: badRepo }),
        });
        assert.equal(res.timedOut, false);
        assert.equal(res.signal, null);
        assert.equal(res.code, 1, `bad FLEET_CI_REPO_DIR=${badRepo} expected rc=1: ${res.stdout}${res.stderr}`);
        assert.match(res.stderr, /refusing '\.\.' component in FLEET_CI_REPO_DIR/, `bad FLEET_CI_REPO_DIR=${badRepo} err: ${res.stderr}`);
      }

      // 2) Negative: git_top returning '..' symlink-traversal MUST fail closed
      const gitTopBin = path.join(root, 'dd-git-top-bin');
      createStubToolchain(gitTopBin, { includeGit: false, includeSystemCoreutils: true });
      writeExecutable(
        path.join(gitTopBin, 'git'),
        `#!${REAL_BASH}
if [[ "\${1:-}" == "rev-parse" && "\${2:-}" == "--show-toplevel" ]]; then
  printf '%s\\n' "\${STUB_GIT_TOP}"
  exit 0
fi
exec ${JSON.stringify(REAL_GIT)} "$@"
`,
      );
      for (const badTop of [`${ddRoot}/sym_sub/../repo`, 'sym_sub/../repo']) {
        const topRes = await runGuarded({
          cmd: [REAL_BASH, '--', CI_LOCAL],
          cwd: ddRepo,
          env: buildCleanEnv({
            homeDir,
            tmpDir,
            binDir: gitTopBin,
            repoDir: ddRepo,
            includeSystemPath: false,
            extra: { STUB_GIT_TOP: badTop },
          }),
        });
        assert.equal(topRes.timedOut, false);
        assert.equal(topRes.signal, null);
        assert.equal(topRes.code, 1, `bad git_top=${badTop} expected rc=1: ${topRes.stdout}${topRes.stderr}`);
        assert.match(topRes.stderr, /refusing '\.\.' component in git toplevel/, `bad git_top=${badTop} err: ${topRes.stderr}`);
      }

      // 3) Negative: invoked script path ($0) traversing sym_sub/../repo under BASHOPTS=bash_source_fullpath MUST fail closed
      for (const badInv of [
        `${ddRoot}/sym_sub/../repo/scripts/ci-local.sh`,
        'sym_sub/../repo/scripts/ci-local.sh',
        './sym_sub/../repo/scripts/ci-local.sh',
      ]) {
        const invRes = await runGuarded({
          cmd: [REAL_BASH, '--', badInv],
          cwd: ddRoot,
          env: buildCleanEnv({
            homeDir,
            tmpDir,
            binDir,
            repoDir: undefined,
            extra: { BASHOPTS: 'bash_source_fullpath' },
          }),
        });
        assert.equal(invRes.timedOut, false);
        assert.equal(invRes.signal, null);
        assert.equal(invRes.code, 1, `bad $0=${badInv} expected rc=1: ${invRes.stdout}${invRes.stderr}`);
        assert.match(invRes.stderr, /refusing '\.\.' component in (script|invoked script) directory/, `bad $0=${badInv} err: ${invRes.stderr}`);
      }

      // 4) Positive: clean leading relative ../repo & ./../repo (via FLEET_CI_REPO_DIR and via $0 with FLEET_CI_REPO_DIR unset) MUST pass cleanly
      for (const goodRepo of ['../repo', './../repo']) {
        const res = await runGuarded({
          cmd: [REAL_BASH, '--', CI_LOCAL],
          cwd: otherSub,
          env: buildCleanEnv({ homeDir, tmpDir, binDir, repoDir: goodRepo }),
          timeoutMs: 25000,
        });
        assert.equal(res.timedOut, false);
        assert.equal(res.signal, null);
        assert.equal(res.code, 0, `clean FLEET_CI_REPO_DIR=${goodRepo} failed: ${res.stdout}\n${res.stderr}`);
        assert.match(res.stdout, /ALL STAGES PASSED/);
        assert.deepEqual(fs.readdirSync(tmpDir), [], `clean FLEET_CI_REPO_DIR=${goodRepo} leaked tmpDir`);
      }

      for (const goodInv of ['../repo/scripts/ci-local.sh', './../repo/scripts/ci-local.sh']) {
        const res = await runGuarded({
          cmd: [REAL_BASH, '--', goodInv],
          cwd: otherSub,
          env: buildCleanEnv({ homeDir, tmpDir, binDir, repoDir: undefined }),
          timeoutMs: 25000,
        });
        assert.equal(res.timedOut, false);
        assert.equal(res.signal, null);
        assert.equal(res.code, 0, `clean $0=${goodInv} failed: ${res.stdout}\n${res.stderr}`);
        assert.match(res.stdout, /ALL STAGES PASSED/);
        assert.deepEqual(fs.readdirSync(tmpDir), [], `clean $0=${goodInv} leaked tmpDir`);
      }
    });
  });
});
