import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFile as execFileCb } from 'node:child_process';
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

function resolveBinary(name, fallbacks = []) {
  const pathDirs = (process.env.PATH || '').split(':').filter(Boolean);
  for (const dir of [...pathDirs, ...fallbacks, '/usr/bin', '/bin']) {
    const candidate = path.join(dir, name);
    try {
      fs.accessSync(candidate, fs.constants.X_OK);
      const resolved = fs.realpathSync(candidate);
      // Skip mise shims which require host ~/.config/mise trust under isolated HOME.
      if (name !== 'mise' && path.basename(resolved) === 'mise') continue;
      return resolved;
    } catch {
      // continue
    }
  }
  throw new Error(`Required test binary not found: ${name}`);
}

const REAL_NODE = fs.realpathSync(process.execPath);
const REAL_GITLEAKS = resolveBinary('gitleaks', [
  path.join(os.homedir(), '.local', 'bin'),
]);
const REAL_GIT = resolveBinary('git');
const REAL_PYTHON3 = resolveBinary('python3');
const REAL_BASH = resolveBinary('bash');

function getScratchBase() {
  const raw = process.env.TMPDIR || os.tmpdir();
  const base = fs.realpathSync(raw);
  assert.ok(
    base !== ROOT && !base.startsWith(ROOT + path.sep),
    `Test scratch base must be disjoint from repo root: ${base}`,
  );
  return base;
}

function makeFixtureRoot(prefix) {
  return fs.mkdtempSync(path.join(getScratchBase(), prefix));
}

function writeExecutable(filePath, content) {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  fs.writeFileSync(filePath, content, { mode: 0o755 });
  fs.chmodSync(filePath, 0o755);
}

function createStubToolchain(binDir, { includeGitleaks = true, includeGit = true } = {}) {
  fs.mkdirSync(binDir, { recursive: true });

  const metaJson = JSON.stringify({
    workspace_members: WORKSPACE_CRATES.map((n) => `${n} 0.6.10 (path+file:///repo)`),
    packages: WORKSPACE_CRATES.map((n) => ({
      name: n,
      id: `${n} 0.6.10 (path+file:///repo)`,
    })),
  });

  writeExecutable(
    path.join(binDir, 'cargo'),
    `#!/usr/bin/env bash
set -euo pipefail
case "\${1:-}" in
  --version) echo "cargo 1.90.0-stub" ;;
  metadata) printf '%s\\n' '${metaJson}' ;;
  *) exit 0 ;;
esac
`,
  );

  fs.symlinkSync(REAL_NODE, path.join(binDir, 'node'));
  fs.symlinkSync(REAL_PYTHON3, path.join(binDir, 'python3'));
  if (includeGitleaks) {
    fs.symlinkSync(REAL_GITLEAKS, path.join(binDir, 'gitleaks'));
  }

  if (includeGit) {
    fs.symlinkSync(REAL_GIT, path.join(binDir, 'git'));
  } else {
    // Minimal PATH without git: link standard coreutils + bash/sh/find/etc.
    for (const tool of [
      'bash', 'sh', 'find', 'mktemp', 'mkdir', 'rm', 'cp', 'mv', 'chmod',
      'dirname', 'basename', 'env', 'awk', 'grep', 'sed', 'tr', 'cat', 'uname',
      'sort', 'tail', 'head', 'ls',
    ]) {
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
  for (const name of ['release.sh', 'prepare-ml-runtime.sh', 'package-installer.sh']) {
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
  const { stdout } = await execFile(REAL_GIT, args, {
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

async function runCiLocal(args, env) {
  try {
    const { stdout, stderr } = await execFile(REAL_BASH, ['--', CI_LOCAL, ...args], {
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

test('ci-local.sh CLI options, strict bool/int validation, and strict vs skip-gitleaks policy', { concurrency: 3 }, async (t) => {
  await withFixture(async ({ homeDir, tmpDir, binDir, repoDir }) => {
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
        ]) {
          const res = await runCiLocal([], baseEnv({ [k]: v }));
          assert.equal(res.code, 1, `${k}=${v}: ${res.output}`);
          assert.match(res.output, /must be 0 or 1/);
        }
        const badJobs = await runCiLocal([], baseEnv({ CARGO_BUILD_JOBS: '0' }));
        assert.equal(badJobs.code, 1, badJobs.output);
        assert.match(badJobs.output, /positive integer/);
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
    ];
    await Promise.all(cases);
  });
});

test('ci-local.sh fails closed when gitleaks is missing, allows non-strict skip, and rejects overrides first', async () => {
  await withFixture(
    async ({ root, homeDir, tmpDir, binDir, repoDir }) => {
      const env = (extra = {}) => buildCleanEnv({ homeDir, tmpDir, binDir, repoDir, extra });

      // Missing gitleaks fails closed by default.
      let res = await runCiLocal([], env());
      assert.equal(res.code, 1, res.output);
      assert.match(res.output, /gitleaks is required on PATH/);

      // Non-strict explicit skip passes with warning.
      res = await runCiLocal(['--skip-gitleaks'], env());
      assert.equal(res.code, 0, res.output);
      assert.match(res.output, /Skipping gitleaks secret scan/);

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

      // Tracked .gitleaksignore even inside pruned target/ is rejected via git ls-files.
      fs.mkdirSync(path.join(repoDir, 'target'), { recursive: true });
      fs.writeFileSync(path.join(repoDir, 'target', '.gitleaksignore'), 'fake:fp:1\n');
      await gitCmd(repoDir, 'add', '-f', 'target/.gitleaksignore');
      res = await runCiLocal([], env());
      await gitCmd(repoDir, 'rm', '-qf', 'target/.gitleaksignore');
      fs.rmSync(path.join(repoDir, 'target'), { recursive: true, force: true });
      assert.equal(res.code, 1, res.output);
      assert.match(res.output, /Unexpected tracked gitleaks override file/);
    },
    { includeGitleaks: false },
  );
});

test('ci-local.sh rejects unsafe TMPDIR, symlinked .test-scratch, symlinked .git, and missing git', async () => {
  await withFixture(async ({ root, homeDir, tmpDir, binDir, repoDir }) => {
    const realTmp = path.join(root, 'real-tmp');
    fs.mkdirSync(path.join(realTmp, 'sub'), { recursive: true });
    const symTmp = path.join(root, 'sym-tmp');
    fs.symlinkSync(realTmp, symTmp);

    for (const badTmp of [
      symTmp,
      `${symTmp}/`,
      path.join(symTmp, 'sub'),
      'relative/tmp',
      `${realTmp}/../real-tmp`,
      '/',
      repoDir,
      path.join(repoDir, 'scripts'),
      path.join(root, 'nonexistent-tmp'),
    ]) {
      const res = await runCiLocal(
        [],
        buildCleanEnv({ homeDir, tmpDir: badTmp, binDir, repoDir }),
      );
      assert.equal(res.code, 1, `Expected unsafe TMPDIR=${badTmp} to fail: ${res.output}`);
    }

    // Symlinked .test-scratch is rejected.
    fs.symlinkSync(realTmp, path.join(repoDir, '.test-scratch'));
    let res = await runCiLocal([], buildCleanEnv({ homeDir, tmpDir, binDir, repoDir }));
    fs.rmSync(path.join(repoDir, '.test-scratch'), { force: true });
    assert.equal(res.code, 1, res.output);
    assert.match(res.output, /Refusing symlinked \.test-scratch/);

    // Symlinked .git is rejected.
    const symGitRepo = path.join(root, 'sym-git-repo');
    populateStubRepo(symGitRepo);
    fs.symlinkSync(path.join(repoDir, '.git'), path.join(symGitRepo, '.git'));
    res = await runCiLocal([], buildCleanEnv({ homeDir, tmpDir, binDir, repoDir: symGitRepo }));
    assert.equal(res.code, 1, res.output);
    assert.match(res.output, /Refusing symlinked \.git/);
  });

  // Missing git when .git exists (with python3 present on minimal PATH) fails closed.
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

test('ci-local.sh git mode catches staged, HEAD, unpushed, no-remote, unstaged, untracked, and O_NOFOLLOW escapes', { concurrency: 3 }, async (t) => {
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

    t.test('unstaged tracked edit, untracked src/target/ with spaces + gitleaks:allow + poisoned config, O_NOFOLLOW symlink escape, and unborn empty repo', async () => {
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

        // 3) Untracked symlink escape fails closed via O_NOFOLLOW.
        const outside = path.join(root, 'outside-secret.txt');
        fs.writeFileSync(outside, SYNTH_LINE);
        const escapeLink = path.join(repoDir, 'escape-link.txt');
        fs.symlinkSync(outside, escapeLink);
        res = await runCiLocal([], buildCleanEnv({ homeDir, tmpDir, binDir, repoDir }));
        fs.rmSync(escapeLink, { force: true });
        assert.equal(res.code, 1, res.output);
        assert.match(res.output, /refusing symlink/i);
      });

      // 4) Unborn empty git repo ignoring all files fails closed (scans_run == 0).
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

test('ci-local.sh non-git mode fails closed, prunes heavy dirs, scans src/target and .oma, and enforces O_NOFOLLOW', async () => {
  await withFixture(
    async ({ root, homeDir, tmpDir, binDir, repoDir }) => {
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

      // Real pinned u2netp.onnx hardlinked -> skipped cleanly by SHA-256 verification.
      const modelsDir = path.join(nestedNonGit, 'assets', 'models');
      fs.mkdirSync(modelsDir, { recursive: true });
      const realModel = path.join(ROOT, 'assets', 'models', 'u2netp.onnx');
      fs.copyFileSync(realModel, path.join(modelsDir, 'u2netp.onnx'));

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

      // Symlink file & symlink directory escape MUST fail closed via O_NOFOLLOW.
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

test('release.sh --package-only enforces LC_ALL=C ELF arch, glibc ceiling, exact [$ORIGIN] RUNPATH, DT_NEEDED, sibling symlinks, and sha256sum -c', async () => {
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

    const binPath = path.join(targetDir, 'aarch64-unknown-linux-gnu', 'release', 'omadesign');
    writeExecutable(binPath, '#!/bin/sh\nexit 0\n');

    const rtLibDir = path.join(targetDir, 'ml-downloads', 'onnxruntime-linux-aarch64-1.28.0', 'lib');
    fs.mkdirSync(rtLibDir, { recursive: true });
    writeExecutable(path.join(rtLibDir, 'libonnxruntime.so.1.28.0'), 'ELF-STUB');
    fs.symlinkSync('libonnxruntime.so.1.28.0', path.join(rtLibDir, 'libonnxruntime.so.1'));

    fs.mkdirSync(binDir, { recursive: true });
    fs.symlinkSync(REAL_NODE, path.join(binDir, 'node'));
    writeExecutable(path.join(binDir, 'aarch64-linux-gnu-strip'), '#!/bin/sh\nexit 0\n');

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
case "$flag" in
  -h)
    machine="\${STUB_BIN_MACHINE:-AArch64}"
    if (( is_so == 1 )); then machine="\${STUB_SO_MACHINE:-AArch64}"; fi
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
 0x0000000000000001 (NEEDED)             Shared library: [ld-linux-aarch64.so.1]
EOF
    else
      cat <<EOF
 0x0000000000000001 (NEEDED)             Shared library: [libc.so.6]
 0x0000000000000001 (NEEDED)             Shared library: [libstdc++.so.6]
 0x0000000000000001 (NEEDED)             Shared library: [libgcc_s.so.1]
 0x0000000000000001 (NEEDED)             Shared library: [ld-linux-aarch64.so.1]
\${STUB_SO_EXTRA_NEEDED:-}
\${STUB_SO_RUNPATH:- 0x000000000000001d (RUNPATH)            Library runpath: [\\\$ORIGIN]}
EOF
    fi
    ;;
  --version-info)
    glibc="\${STUB_GLIBC:-GLIBC_2.35}"
    cat <<EOF
Version needs section '.gnu.version_r' contains 1 entry:
  000000: Version: 1  File: libc.so.6  Cnt: 1
  0x0010:   Name: \${glibc}  Flags: none  Version: 2
EOF
    ;;
  *) exit 1 ;;
esac
`,
    );

    const runRelease = async (extraEnv = {}) => {
      try {
        const { stdout, stderr } = await execFile(
          '/bin/sh',
          ['scripts/release.sh', '--package-only', '--arch', 'aarch64', '--target-dir', targetDir],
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

    // 1) Happy path with LC_ALL=C, AArch64, GLIBC_2.35, exact [$ORIGIN], sibling symlink, sha256sum -c.
    let res = await runRelease();
    assert.equal(res.code, 0, res.output);
    assert.match(res.output, /aarch64-unknown-linux-gnu glibc ceiling: GLIBC_2\.35/);
    assert.match(res.output, /omadesign-0\.6\.10-aarch64-unknown-linux-gnu\.tar\.gz: OK/);

    // 2) Wrong ELF machine on binary rejected.
    res = await runRelease({ STUB_BIN_MACHINE: 'Advanced Micro Devices X86-64' });
    assert.notEqual(res.code, 0, res.output);
    assert.match(res.output, /ELF header does not match/);

    // 3) Wrong ELF machine on bundled .so rejected.
    res = await runRelease({ STUB_SO_MACHINE: 'Advanced Micro Devices X86-64' });
    assert.notEqual(res.code, 0, res.output);
    assert.match(res.output, /ELF header does not match/);

    // 4) GLIBC_2.36 rejected.
    res = await runRelease({ STUB_GLIBC: 'GLIBC_2.36' });
    assert.notEqual(res.code, 0, res.output);
    assert.match(res.output, /glibc newer than 2\.35/);

    // 5) Bad RUNPATH / RPATH variants rejected on bundled .so.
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

    // 6) Unexpected DT_NEEDED on bundled .so rejected.
    res = await runRelease({
      STUB_SO_EXTRA_NEEDED: ' 0x0000000000000001 (NEEDED)             Shared library: [libunexpected.so.1]',
    });
    assert.notEqual(res.code, 0, res.output);
    assert.match(res.output, /unexpected bundled shared library DT_NEEDED/);

    // 7) Non-sibling escaping symlink inside bundled lib/ rejected.
    fs.rmSync(path.join(rtLibDir, 'libonnxruntime.so.1'), { force: true });
    fs.symlinkSync('../lib/libonnxruntime.so.1.28.0', path.join(rtLibDir, 'libonnxruntime.so.1'));
    res = await runRelease();
    assert.notEqual(res.code, 0, res.output);
    assert.match(res.output, /non-sibling shared library symlink target/);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});
