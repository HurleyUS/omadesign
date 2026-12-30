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
const REAL_CHMOD = resolveBinary('chmod');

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
  env > ${JSON.stringify(envDumpFile)}
fi\n`
    : '';

  writeExecutable(
    path.join(binDir, 'cargo'),
    `#!/usr/bin/env bash
set -euo pipefail
${logSnippet}${envSnippet}case "\${1:-}" in
  --version) echo "cargo 1.90.0-stub" ;;
  metadata) printf '%s\\n' '${metaJson}' ;;
  clippy)
    if [[ " $* " == *" --message-format=json "* ]]; then
      cat ${JSON.stringify(domainStdoutFile)}
      exit ${Number(domainClippyExitCode)}
    fi
    exit 0
    ;;
  *) exit 0 ;;
esac
`,
  );

  if (includeRustc) {
    writeExecutable(
      path.join(binDir, 'rustc'),
      '#!/usr/bin/env bash\necho "rustc 1.98.0-stub"\n',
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
    for (const tool of [
      'bash', 'sh', 'find', 'mktemp', 'mkdir', 'rm', 'cp', 'mv', 'chmod',
      'dirname', 'basename', 'env', 'awk', 'grep', 'sed', 'tr', 'cat', 'uname',
      'sort', 'tail', 'head', 'ls', 'stat', 'readlink', 'sleep',
    ]) {
      if (tool === 'env' && !includeEnv) continue;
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
      '  "POSIXLY_CORRECT", "TMOUT", "SHELLOPTS", "BASHOPTS",',
      '  "GLOBIGNORE", "FUNCNEST", "EXECIGNORE", "BASH_COMPAT", "BASH_XTRACEFD", "PS4",',
      '  "TAR_OPTIONS", "UNZIP", "UNZIPOPT", "GZIP", "BZIP", "BZIP2",',
      '  "XZ_OPT", "XZ_DEFAULTS", "XDG_CURRENT_DESKTOP", "_ci_var",',
      '  "GIT_DIR", "GIT_WORK_TREE", "GITLEAKS_CONFIG", "GITLEAKS_CONFIG_TOML",',
      '  "PYTHONPATH", "PYTHONSTARTUP", "OMADESIGN_TAG", "OMA_TEST", "HOST_XDG_TEST",',
      '  "NODE_OPTIONS", "NODE_EXTRA_CA_CERTS", "NPM_CONFIG_REGISTRY", "npm_config_cache", "BUN_INSTALL",',
      '  "CLIPPY_CONF_DIR", "CLIPPY_DENY_WARNINGS",',
      '  "CARGO", "CARGO_ENCODED_RUSTFLAGS", "CARGO_HTTP_PROXY",',
      '  "RUSTFLAGS", "RUSTC", "RUSTC_WRAPPER", "RUSTDOCFLAGS",',
      '  "CI_WORK", "CI_TMPDIR", "CLEANUP_DONE", "BASE_TMPDIR", "EMPTY_IGNORE",',
      '  "STRICT", "SKIP_GITLEAKS", "REQUIRE_GITLEAKS", "REPO_DIR",',
      '  "READLINK_BIN", "PYTHON_BIN", "ENV_BIN", "FIND_BIN", "MKTEMP_BIN", "DIRNAME_BIN", "STAT_BIN",',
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
        "shopt", "export", "exec", "printf", "exit", "wait", "env", "readlink",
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
        'HIJACK_:', 'HIJACK_shopt', 'HIJACK_exec', 'HIJACK_exit', 'HIJACK_gitleaks', 'HIJACK_git',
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
        'set', 'read', 'true', ':', 'export', 'exec', 'printf', 'exit', 'wait', 'env',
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

function makeDecoyDir(dir, hitsFile, tag, tools) {
  fs.mkdirSync(dir, { recursive: true });
  for (const tool of tools) {
    writeExecutable(
      path.join(dir, tool),
      `#!${REAL_BASH}\n${JSON.stringify(REAL_PRINTF)} '%s:%s\\n' ${JSON.stringify(tag)} ${JSON.stringify(tool)} >> ${JSON.stringify(hitsFile)}\nexit 98\n`,
    );
  }
}

test('ci-local.sh ae7559c follow-on hardening: pre-FD-save shopt, shim deferral, hostile HOME/sym/., FIFO/mise decoys, dynamic env scrub, and double-signal cleanup', { concurrency: 2 }, async (t) => {
  await Promise.all([
    t.test('structural invariants, pre-FD-save varredir_close/bash_source_fullpath, and destructive 2>&- / 1>&- + BASH_XTRACEFD=1|2', async () => {
      const src = fs.readFileSync(CI_LOCAL, 'utf8');
      const unsetLine = src.split('\n').find((l) => l.startsWith('unset -f -- ')) || '';
      assert.match(unsetLine, /\bexec\b/, `pre-set unset -f must include exec: ${unsetLine}`);
      assert.match(unsetLine, /\s:\s/, `pre-set unset -f must include ':' : ${unsetLine}`);

      const setLine = src.split('\n').find((l) => l.startsWith('set +o posix')) || '';
      for (const opt of ['+o errexit', '+o nounset', '+o pipefail']) {
        assert.ok(setLine.includes(opt), `pre-set set +o missing ${opt}: ${setLine}`);
      }

      const preUnsetVLine = src.split('\n').find((l) => l.startsWith('builtin unset -v -- POSIXLY_CORRECT')) || '';
      for (const v of ['GLOBIGNORE', 'FUNCNEST', 'EXECIGNORE']) {
        assert.ok(preUnsetVLine.includes(v), `pre-set unset -v missing ${v}: ${preUnsetVLine}`);
      }

      const shoptIdx = src.indexOf('builtin shopt -u ');
      const xtraceIdx = src.indexOf('if [[ -n "${BASH_XTRACEFD+x}" ]]');
      assert.ok(shoptIdx > 0 && xtraceIdx > shoptIdx, 'builtin shopt -u must strictly precede BASH_XTRACEFD FD save/restore');
      const shoptLine = src.slice(shoptIdx, src.indexOf('\n', shoptIdx));
      for (const opt of [
        'cdable_vars', 'assoc_expand_once', 'array_expand_once',
        'varredir_close', 'bash_source_fullpath',
        'compat31', 'compat32', 'compat40', 'compat41', 'compat42', 'compat43', 'compat44',
      ]) {
        assert.ok(shoptLine.includes(opt), `pre-FD-save shopt -u missing ${opt}: ${shoptLine}`);
      }

      const xtraceBlock = src.slice(xtraceIdx, src.indexOf('\nfi\n', xtraceIdx) + 4);
      for (const token of ['9<&0', '9>&1', '9>&2', 'exec {_fleet_ci_fd0}<&0', 'exec {_fleet_ci_fd1}>&1', 'exec {_fleet_ci_fd2}>&2']) {
        assert.ok(xtraceBlock.includes(token), `BASH_XTRACEFD block missing ${token}`);
      }
      assert.ok(!xtraceBlock.includes('builtin exec'), 'BASH_XTRACEFD block must use plain exec, never builtin exec');

      const compgenIdx = src.indexOf('builtin compgen -A function');
      assert.ok(compgenIdx > 0);
      const compgenTail = src.slice(compgenIdx, compgenIdx + 160);
      assert.match(compgenTail, /builtin wait "\$!"/, 'compgen -A function must be reaped with builtin wait "$!"');

      const envCheckIdx = src.indexOf('_fleet_ci_env_bin=""');
      assert.ok(envCheckIdx > 0);
      const envCheckBlock = src.slice(envCheckIdx, envCheckIdx + 950);
      for (const token of ['/usr/bin/env', '/bin/env', 'builtin type -P -- env', 'builtin wait "$!"']) {
        assert.ok(envCheckBlock.includes(token), `residual BASH_FUNC_* env check missing ${token}`);
      }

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

      // Behavioral Bash >= 5.3 positive controls + destructive 2>&- and 1>&- paired with BASH_XTRACEFD=1|2
      await withFixture(async ({ root, homeDir, tmpDir, binDir, repoDir }) => {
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
        }

        // Closed FD 2 (2>&-) + BASH_XTRACEFD=1|2 + hostile SHELLOPTS/BASHOPTS: --help keeps FD 2 closed & leaks zero FDs
        const catBin = path.join(root, 'cat-fd2-bin');
        const catRan = path.join(root, 'cat-fd2.ran');
        fs.mkdirSync(catBin, { recursive: true });
        writeExecutable(
          path.join(catBin, 'cat'),
          `#!${REAL_BASH}
set -euo pipefail
${JSON.stringify(REAL_PYTHON3)} -I -B -c '
import fcntl, os, sys
try:
    os.write(2, b"x")
    sys.exit(92)
except OSError:
    pass
for fd in range(3, 1024):
    try:
        fcntl.fcntl(fd, fcntl.F_GETFD)
        sys.exit(93)
    except OSError:
        pass
'
: > ${JSON.stringify(catRan)}
exec ${JSON.stringify(REAL_CAT)} "$@"
`,
        );

        for (const xfd of ['1', '2']) {
          fs.rmSync(catRan, { force: true });
          const helpRes = await runGuarded({
            cmd: [REAL_BASH, '--', CI_LOCAL, '--help'],
            cwd: repoDir,
            env: {
              HOME: homeDir,
              PATH: `${catBin}:/usr/bin:/bin`,
              LANG: 'C.UTF-8',
              LC_ALL: 'C.UTF-8',
              SHELLOPTS: 'errexit:nounset:pipefail:allexport:noclobber:noglob',
              BASHOPTS: 'varredir_close:bash_source_fullpath:cdable_vars',
              BASH_XTRACEFD: xfd,
            },
            closeFds: [2],
          });
          assert.equal(helpRes.timedOut, false);
          assert.equal(helpRes.code, 0, `2>&- xfd=${xfd} --help failed: ${helpRes.stdout}`);
          assert.ok(fs.existsSync(catRan), `2>&- xfd=${xfd} cat FD-2 probe did not run`);
          assert.match(helpRes.stdout, /Usage: scripts\/ci-local\.sh/);
        }

        // Full run under 2>&- + BASH_XTRACEFD=1 keeps FD 2 closed & leaks zero FDs in child stage
        const fd2CargoBin = path.join(root, 'fd2-cargo-bin');
        const fd2ProbeRan = path.join(root, 'fd2-cargo.ran');
        createStubToolchain(fd2CargoBin, { includeInkscape: true });
        const origCargo = fs.readFileSync(path.join(fd2CargoBin, 'cargo'), 'utf8');
        writeExecutable(
          path.join(fd2CargoBin, 'cargo'),
          origCargo.replace(
            '  *) exit 0 ;;',
            `  test)
    ${JSON.stringify(REAL_PYTHON3)} -I -B -c '
import fcntl, os, sys
try:
    os.write(2, b"x")
    sys.exit(92)
except OSError:
    pass
for fd in range(3, 1024):
    try:
        fcntl.fcntl(fd, fcntl.F_GETFD)
        sys.exit(93)
    except OSError:
        pass
'
    : > ${JSON.stringify(fd2ProbeRan)}
    exit 0
    ;;
  *) exit 0 ;;`,
          ),
        );
        const fullFd2 = await runGuarded({
          cmd: [REAL_BASH, '--', CI_LOCAL],
          cwd: repoDir,
          env: buildCleanEnv({
            homeDir,
            tmpDir,
            binDir: fd2CargoBin,
            repoDir,
            extra: {
              SHELLOPTS: 'errexit:nounset:pipefail:allexport:noclobber:noglob',
              BASHOPTS: 'varredir_close:bash_source_fullpath',
              BASH_XTRACEFD: '1',
            },
          }),
          closeFds: [2],
          timeoutMs: 25000,
        });
        assert.equal(fullFd2.timedOut, false);
        assert.equal(fullFd2.code, 0, `2>&- full run failed: ${fullFd2.stdout}`);
        assert.ok(fs.existsSync(fd2ProbeRan), '2>&- full run child FD-2 probe did not run');
        assert.match(fullFd2.stdout, /ALL STAGES PASSED/);

        // Closed FD 1 (1>&-) + BASH_XTRACEFD=2|1: fail-closed stderr survives cleanly with zero FD error noise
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
          if (xfd === '2') {
            assert.doesNotMatch(strictRes.stderr, /bad file descriptor|ambiguous redirect|invalid file descriptor/i);
          }

          const smuggleRes = await runGuarded({
            cmd: [REAL_BASH, '--', CI_LOCAL],
            cwd: repoDir,
            env: buildCleanEnv({
              homeDir,
              tmpDir,
              binDir,
              repoDir,
              extra: {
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
          if (xfd === '2') {
            assert.doesNotMatch(smuggleRes.stderr, /bad file descriptor|ambiguous redirect|invalid file descriptor/i);
          }
        }
      });
    }),

    t.test('//-collapse shims, home_deferred_shims, hostile/unset/trailing-slash HOME, PATH fallback, and lstat(/sym/.) closure', async () => {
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
      });
    }),

    t.test('timeout-guarded non-exec, 0755 FIFO, dir, and mise-symlink decoys for python3, gitleaks, git, node, and env', async () => {
      await withFixture(async ({ root, homeDir, tmpDir, binDir, repoDir }) => {
        const miseHits = path.join(root, 'mise-decoy.hits');
        const fakeMiseReal = path.join(root, 'fake-mise-real');
        fs.mkdirSync(fakeMiseReal, { recursive: true });
        writeExecutable(
          path.join(fakeMiseReal, 'mise'),
          `#!${REAL_BASH}\n${JSON.stringify(REAL_PRINTF)} 'MISE_HIT:%s\\n' "$0" >> ${JSON.stringify(miseHits)}\nexit 98\n`,
        );

        const decoyTools = ['python3', 'gitleaks', 'git', 'node', 'env'];
        const fifoDir = path.join(root, 'decoy-fifo');
        const nonexecDir = path.join(root, 'decoy-nonexec');
        const dirDecoyDir = path.join(root, 'decoy-dir');
        const miseLinkDir = path.join(root, 'decoy-mise');
        for (const d of [fifoDir, nonexecDir, dirDecoyDir, miseLinkDir]) {
          fs.mkdirSync(d, { recursive: true });
        }
        for (const tool of decoyTools) {
          await execFile(REAL_MKFIFO, ['-m', '0755', path.join(fifoDir, tool)]);
          fs.writeFileSync(path.join(nonexecDir, tool), `#!${REAL_BASH}\nexit 97\n`, { mode: 0o644 });
          fs.chmodSync(path.join(nonexecDir, tool), 0o644);
          fs.mkdirSync(path.join(dirDecoyDir, tool), { mode: 0o755 });
          fs.symlinkSync(path.join(fakeMiseReal, 'mise'), path.join(miseLinkDir, tool));
        }
        const glShimDir = path.join(root, 'gl-shim', 'mise', 'shims');
        fs.mkdirSync(glShimDir, { recursive: true });
        fs.symlinkSync(REAL_GITLEAKS, path.join(glShimDir, 'gitleaks'));

        // 1) Decoy-only fail-closed (minimal PATH excluding /usr/bin:/bin, containing rustc + all non-targeted tools)
        const noPyBin = path.join(root, 'no-py-bin');
        const noGlBin = path.join(root, 'no-gl-bin');
        const noGitBin = path.join(root, 'no-git-bin');
        const noNodeBin = path.join(root, 'no-node-bin');
        createStubToolchain(noPyBin, { includePython: false, includeSystemCoreutils: true });
        createStubToolchain(noGlBin, { includeGitleaks: false, includeSystemCoreutils: true });
        createStubToolchain(noGitBin, { includeGit: false, includeSystemCoreutils: true });
        createStubToolchain(noNodeBin, { includeNode: false, includeSystemCoreutils: true });

        const singleDecoyDir = (tool, kind) => {
          const d = path.join(root, `only-${tool}-${kind}`);
          fs.mkdirSync(d, { recursive: true });
          const dst = path.join(d, tool);
          if (kind === 'fifo') {
            execFileSync(REAL_MKFIFO, ['-m', '0755', dst]);
          } else if (kind === 'nonexec') {
            fs.writeFileSync(dst, `#!${REAL_BASH}\nexit 97\n`, { mode: 0o644 });
            fs.chmodSync(dst, 0o644);
          } else if (kind === 'dir') {
            fs.mkdirSync(dst, { mode: 0o755 });
          } else if (kind === 'mise') {
            fs.symlinkSync(path.join(fakeMiseReal, 'mise'), dst);
          }
          return d;
        };

        const decoyOnlyCases = [
          ['python3', noPyBin, /Required non-shim tool not found on PATH: python3/, ['fifo', 'nonexec', 'dir', 'mise']],
          ['gitleaks', noGlBin, /gitleaks is required on PATH/, ['fifo', 'nonexec', 'dir', 'mise']],
          ['git', noGitBin, /Repository contains \.git but git is not found on PATH/, ['fifo', 'nonexec', 'dir', 'mise']],
          ['node', noNodeBin, /Required tool not found on PATH: node/, ['fifo', 'nonexec', 'dir', 'mise']],
        ];
        fs.rmSync(miseHits, { force: true });
        for (const [tool, baseBin, errRe, kinds] of decoyOnlyCases) {
          for (const kind of kinds) {
            const d = singleDecoyDir(tool, kind);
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
        // Shim-dir-only gitleaks also fails closed
        {
          const res = await runGuarded({
            cmd: [REAL_BASH, '--', CI_LOCAL],
            cwd: repoDir,
            env: buildCleanEnv({
              homeDir,
              tmpDir,
              binDir: noGlBin,
              repoDir,
              includeSystemPath: false,
              extra: { PATH: `${glShimDir}:${noGlBin}` },
            }),
            timeoutMs: 15000,
          });
          assert.equal(res.timedOut, false);
          assert.equal(res.code, 1);
          assert.match(res.stderr, /gitleaks is required on PATH/);
        }
        assert.ok(!fs.existsSync(miseHits), 'decoy-only test executed mise decoy');

        // 2) Batched leading decoys BEFORE real binaries (all 5 tools x 4 decoy kinds):
        //    proves ci-local.sh skips every FIFO/non-exec/dir/mise-symlink decoy without hanging and succeeds with real tools!
        const allDecoyPrefix = `${fifoDir}:${nonexecDir}:${dirDecoyDir}:${miseLinkDir}`;
        const leadRes = await runGuarded({
          cmd: [REAL_BASH, '--', CI_LOCAL],
          cwd: repoDir,
          env: buildCleanEnv({
            homeDir,
            tmpDir,
            binDir,
            repoDir,
            extra: { PATH: `${allDecoyPrefix}:${binDir}:/usr/bin:/bin` },
          }),
          timeoutMs: 25000,
        });
        assert.equal(leadRes.timedOut, false, 'leading decoys before real binaries hung!');
        assert.equal(leadRes.code, 0, `leading decoys failed: ${leadRes.stdout}\n${leadRes.stderr}`);
        assert.match(leadRes.stdout, /ALL STAGES PASSED/);
        assert.match(leadRes.stderr, /no leaks found/);
        assert.ok(!fs.existsSync(miseHits), 'leading decoys executed mise decoy');

        // 3) Silent executable env decoy + PATH lacking env: /usr/bin/env beats silent decoy in both startup smuggle & Stage 6 gitleaks
        const noEnvBin = path.join(root, 'no-env-bin');
        const silentEnvBin = path.join(root, 'silent-env-bin');
        const envDecoyHits = path.join(root, 'env-decoy.hits');
        createStubToolchain(noEnvBin, { includeEnv: false, includeSystemCoreutils: true });
        createStubToolchain(silentEnvBin, { includeEnv: false, includeSystemCoreutils: true });
        writeExecutable(
          path.join(silentEnvBin, 'env'),
          `#!${REAL_BASH}\n${JSON.stringify(REAL_PRINTF)} 'SILENT_ENV_HIT\\n' >> ${JSON.stringify(envDecoyHits)}\nexit 0\n`,
        );
        fs.rmSync(envDecoyHits, { force: true });

        for (const [lbl, p] of [
          ['no-env-PATH', noEnvBin],
          ['silent-env-decoy', `${silentEnvBin}:${noEnvBin}`],
        ]) {
          const cleanEnvRes = await runGuarded({
            cmd: [REAL_BASH, '--', CI_LOCAL],
            cwd: repoDir,
            env: buildCleanEnv({ homeDir, tmpDir, binDir: noEnvBin, repoDir, includeSystemPath: false, extra: { PATH: p } }),
            timeoutMs: 25000,
          });
          assert.equal(cleanEnvRes.code, 0, `${lbl} clean run failed: ${cleanEnvRes.stderr}`);

          const smuggleEnvRes = await runGuarded({
            cmd: [REAL_BASH, '--', CI_LOCAL],
            cwd: repoDir,
            env: buildCleanEnv({
              homeDir,
              tmpDir,
              binDir: noEnvBin,
              repoDir,
              includeSystemPath: false,
              extra: { PATH: p, POSIXLY_CORRECT: '1', 'BASH_FUNC_my-cmd%%': '() { return 0; }' },
            }),
            timeoutMs: 15000,
          });
          assert.equal(smuggleEnvRes.code, 1, `${lbl} smuggle_one expected rc=1`);
          assert.match(smuggleEnvRes.stderr, /refusing residual BASH_FUNC_\* environment variable: BASH_FUNC_my-cmd%%/);
        }

        // Dirty repo + poisoned GITLEAKS_CONFIG + silent env decoy at front of PATH -> Stage 6 still catches leak!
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
            extra: { PATH: `${silentEnvBin}:${noEnvBin}`, GITLEAKS_CONFIG: allowAll, GITLEAKS_CONFIG_TOML: allowAll },
          }),
          timeoutMs: 25000,
        });
        fs.rmSync(leakPath, { force: true });
        assert.notEqual(dirtyEnvRes.code, 0, 'dirty repo with silent env decoy must fail on leak');
        assert.match(dirtyEnvRes.stderr, /leaks found/);
        assert.ok(!fs.existsSync(envDecoyHits), 'silent env decoy executed instead of /usr/bin/env');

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
        const glOnlyMise = singleDecoyDir('gitleaks', 'mise-skip');
        fs.symlinkSync(path.join(fakeMiseReal, 'mise'), path.join(glOnlyMise, 'gitleaks'));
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
        assert.ok(!fs.existsSync(miseHits), '--skip-gitleaks executed mise decoy');
        const nodeCalls = fs.readFileSync(skipNodeLog, 'utf8');
        assert.ok(!nodeCalls.includes('ci-local.test.mjs'), `Stage 5b should not have run ci-local.test.mjs:\n${nodeCalls}`);
      });
    }),

    t.test('dynamic CARGO*/RUST*/NODE*/NPM*/npm*/BUN*/CLIPPY*/archive env scrub (BASH_XTRACEFD unset) and allowlist preservation', async () => {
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
        fs.mkdirSync(allowCargoHome, { recursive: true });
        fs.mkdirSync(allowRustupHome, { recursive: true });

        const scrubBin = path.join(root, 'scrub-bin');
        const cargoLog = path.join(root, 'scrub-cargo.log');
        const probeRan = path.join(root, 'scrub-probe.ran');
        createStubToolchain(scrubBin, { nodeBinary: REAL_SYSTEM_NODE, cargoLogFile: cargoLog });
        const origCargo = fs.readFileSync(path.join(scrubBin, 'cargo'), 'utf8');
        const scrubProbePy = `
import os, re, sys
allow_cargo_home, allow_rustup_home = sys.argv[1:3]
banned = {
    "EXECIGNORE", "BASH_COMPAT", "_fleet_ci_fd0", "_fleet_ci_fd1", "_fleet_ci_fd2",
    "CI_TMPDIR", "CI_WORK", "CLEANUP_DONE", "XDG_CURRENT_DESKTOP",
    "TAR_OPTIONS", "UNZIP", "UNZIPOPT", "GZIP", "BZIP", "BZIP2", "XZ_OPT", "XZ_DEFAULTS",
    "NODE_OPTIONS", "NODE_EXTRA_CA_CERTS", "NPM_CONFIG_REGISTRY", "npm_config_cache", "BUN_INSTALL",
    "CLIPPY_CONF_DIR", "CLIPPY_DENY_WARNINGS",
    "CARGO", "CARGO_ENCODED_RUSTFLAGS", "CARGO_HTTP_PROXY", "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER",
    "RUSTFLAGS", "RUSTDOCFLAGS", "RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER",
    "READLINK_BIN", "PYTHON_BIN", "ENV_BIN", "FIND_BIN", "MKTEMP_BIN", "DIRNAME_BIN", "STAT_BIN",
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

        const res = await runGuarded({
          cmd: [REAL_BASH, '--', CI_LOCAL],
          cwd: repoDir,
          env: buildCleanEnv({
            homeDir,
            tmpDir,
            binDir: scrubBin,
            repoDir,
            extra: {
              EXECIGNORE: '*',
              BASH_COMPAT: '4.2',
              _fleet_ci_fd0: '99',
              _fleet_ci_fd1: '99',
              _fleet_ci_fd2: '99',
              TMP: '/bad/tmp',
              TEMP: '/bad/temp',
              CI_TMPDIR: '/bad/citmp',
              CI_WORK: '/bad/ciwork',
              CLEANUP_DONE: '1',
              XDG_CURRENT_DESKTOP: 'Hyprland',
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
              ENV_BIN: '/bad/env',
              FIND_BIN: '/bad/find',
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
            },
          }),
          timeoutMs: 25000,
        });
        assert.equal(res.timedOut, false);
        assert.equal(res.code, 0, `dynamic env scrub failed: ${res.stdout}\n${res.stderr}`);
        assert.ok(fs.existsSync(probeRan), 'dynamic env scrub probe did not run');
        const cargoCalls = fs.readFileSync(cargoLog, 'utf8');
        assert.match(cargoCalls, /--test-threads=3/, `expected --test-threads=3 in cargo argv:\n${cargoCalls}`);
      });
    }),

    t.test('deterministic double-signal SIGTERM -> SIGINT-inside-cleanup() hygiene removes 0500 ro-sub, CI_WORK, and CI_TMPDIR', async () => {
      await withFixture(async ({ root, repoDir }) => {
        const sigHome = path.join(root, 'sig-home');
        const sigBin = path.join(root, 'sig-bin');
        const readyFile = path.join(root, 'sig.ready');
        const cleanupStarted = path.join(root, 'cleanup.started');
        const sigintSent = path.join(root, 'sigint.sent');
        fs.mkdirSync(sigHome, { recursive: true });
        createStubToolchain(sigBin);

        // Wrap chmod in sigBin so safe_rm_dir's `find ... -exec chmod u+rwx` signals entry into cleanup()
        // and pauses until the test delivers SIGINT right inside cleanup()!
        writeExecutable(
          path.join(sigBin, 'chmod'),
          `#!${REAL_BASH}
set -euo pipefail
for arg in "$@"; do
  if [[ "$arg" == *"/ro-sub" ]]; then
    : > ${JSON.stringify(`${cleanupStarted}.tmp`)}
    mv -- ${JSON.stringify(`${cleanupStarted}.tmp`)} ${JSON.stringify(cleanupStarted)}
    i=0
    while [[ ! -e ${JSON.stringify(sigintSent)} ]] && (( i < 40 )); do
      sleep 0.05
      i=$((i + 1))
    done
    break
  fi
done
exec ${JSON.stringify(REAL_CHMOD)} "$@"
`,
        );

        // Stage 5d stub creates 0500 $TMPDIR/ro-sub/pinned, writes ready sentinel, and waits for SIGTERM.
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
        await gitCmd(repoDir, 'commit', '-q', '-m', 'Add signal pause stub');

        const child = spawn(REAL_BASH, ['--', CI_LOCAL], {
          cwd: repoDir,
          env: buildCleanEnv({ homeDir: sigHome, tmpDir: undefined, binDir: sigBin, repoDir }),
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
              throw new Error(`${label}: child exited early (code=${child.exitCode} sig=${child.signalCode}): ${Buffer.concat(errChunks).toString('utf8')}`);
            }
            await new Promise((r) => setTimeout(r, 25));
          }
          try {
            process.kill(-child.pid, 'SIGKILL');
          } catch {
            // ignore
          }
          throw new Error(`Timed out waiting for ${label}`);
        };

        try {
          await waitForFile(readyFile, 'Stage 5d ready sentinel', 20000);
          const workTmp = fs.readFileSync(readyFile, 'utf8').trim();
          const ciWork = path.dirname(workTmp);
          const roPinned = path.join(workTmp, 'ro-sub', 'pinned');
          const cacheDir = path.join(sigHome, '.cache');
          const ciTmpDirs = fs.readdirSync(cacheDir)
            .filter((e) => e.startsWith('omadesign-ci-tmp.'))
            .map((e) => path.join(cacheDir, e));

          assert.ok(ciTmpDirs.length === 1, `expected 1 CI_TMPDIR pre-signal, got ${JSON.stringify(ciTmpDirs)}`);
          assert.ok(path.basename(ciWork).startsWith('omadesign-ci-work.'), `unexpected CI_WORK: ${ciWork}`);
          assert.ok(fs.existsSync(roPinned), `expected ${roPinned} alive pre-signal`);

          // Deliver SIGTERM to process group -> wait until chmod wrapper confirms cleanup() is actively running
          process.kill(-child.pid, 'SIGTERM');
          await waitForFile(cleanupStarted, 'cleanup-started sentinel inside safe_rm_dir', 10000);

          // Deliver SIGINT RIGHT INSIDE cleanup() and release chmod wrapper
          process.kill(-child.pid, 'SIGINT');
          fs.writeFileSync(`${sigintSent}.tmp`, '1\n');
          fs.renameSync(`${sigintSent}.tmp`, sigintSent);

          const exitRes = await Promise.race([
            exitPromise,
            new Promise((_, rej) => setTimeout(() => rej(new Error('Timed out waiting for child exit after SIGTERM+SIGINT')), 15000)),
          ]);
          assert.equal(exitRes.signal, null, `expected trapped exit (signal=null), got ${exitRes.signal}`);
          assert.equal(exitRes.code, 143, `expected exit 143 from SIGTERM handler (SIGINT masked), got ${exitRes.code}: ${Buffer.concat(errChunks).toString('utf8')}`);

          for (const p of [...ciTmpDirs, ciWork]) {
            assert.ok(!fs.existsSync(p), `leaked scratch dir after SIGTERM+SIGINT cleanup: ${p}`);
          }
          assert.deepEqual(fs.readdirSync(cacheDir), [], `leaked entries in sigHome/.cache`);
        } finally {
          try {
            process.kill(-child.pid, 'SIGKILL');
          } catch {
            // already exited
          }
        }
      });
    }),
  ]);
});
