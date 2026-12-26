import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const repoRoot = fileURLToPath(new URL('../', import.meta.url));
const cleanupScript = path.join(repoRoot, 'scripts', 'oma-cleanup.sh');
const timerScript = path.join(repoRoot, 'scripts', 'install-cleanup-timer.sh');
const realTmp = fs.realpathSync(os.tmpdir());

const BASE_GIT_ENV = (() => {
  const env = { ...process.env };
  for (const key of Object.keys(env)) {
    if (key.startsWith('OMA_CLEANUP_') || key.startsWith('GIT_')) {
      delete env[key];
    }
  }
  delete env.CDPATH;
  return {
    ...env,
    // Isolate HOME & XDG_CONFIG_HOME so host ~/.config/git/ignore never leaks into git tests.
    HOME: '/nonexistent',
    XDG_CONFIG_HOME: '/nonexistent',
    GIT_CEILING_DIRECTORIES: realTmp,
    GIT_CONFIG_NOSYSTEM: '1',
    GIT_CONFIG_GLOBAL: '/dev/null',
    GIT_CONFIG_COUNT: '2',
    GIT_CONFIG_KEY_0: 'commit.gpgsign',
    GIT_CONFIG_VALUE_0: 'false',
    GIT_CONFIG_KEY_1: 'gc.auto',
    GIT_CONFIG_VALUE_1: '0',
    GIT_AUTHOR_NAME: 'Cleanup QA',
    GIT_AUTHOR_EMAIL: 'cleanup-qa@example.invalid',
    GIT_COMMITTER_NAME: 'Cleanup QA',
    GIT_COMMITTER_EMAIL: 'cleanup-qa@example.invalid',
  };
})();

function makeTempDir(prefix) {
  return fs.realpathSync(fs.mkdtempSync(path.join(realTmp, prefix)));
}

function cleanupDir(dir) {
  if (!dir || !fs.existsSync(dir)) return;
  const walkChmod = (p) => {
    let stat;
    try {
      stat = fs.lstatSync(p);
    } catch {
      return;
    }
    if (stat.isSymbolicLink()) return;
    if (stat.isDirectory()) {
      try {
        fs.chmodSync(p, 0o700);
      } catch {
        // best effort
      }
      for (const name of fs.readdirSync(p)) {
        walkChmod(path.join(p, name));
      }
    }
  };
  walkChmod(dir);
  fs.rmSync(dir, { recursive: true, force: true });
}

function git(cwd, args, extraEnv = {}, input = undefined) {
  return execFileSync('git', ['-c', 'core.fsync=none', ...args], {
    cwd,
    env: { ...BASE_GIT_ENV, ...extraEnv },
    encoding: 'utf8',
    input,
    stdio: [input !== undefined ? 'pipe' : 'ignore', 'pipe', 'pipe'],
  }).trim();
}

function runCleanup(cwd, args = [], extraEnv = {}) {
  const env = { ...BASE_GIT_ENV, ...extraEnv };
  for (const [k, v] of Object.entries(env)) {
    if (v === undefined) delete env[k];
  }
  return spawnSync('bash', [cleanupScript, ...args], {
    cwd,
    env,
    encoding: 'utf8',
  });
}

function writeFile(filePath, content = 'x\n') {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  fs.writeFileSync(filePath, content);
}

function setAgeDays(targetPath, days) {
  const t = new Date(Date.now() - days * 86400 * 1000);
  fs.utimesSync(targetPath, t, t);
}

function setAgeHours(targetPath, hours) {
  const t = new Date(Date.now() - hours * 3600 * 1000);
  fs.utimesSync(targetPath, t, t);
}

function setTreeAgeDays(rootDir, days) {
  const walk = (p) => {
    const stat = fs.lstatSync(p);
    if (stat.isSymbolicLink()) return;
    if (stat.isDirectory()) {
      for (const name of fs.readdirSync(p)) {
        walk(path.join(p, name));
      }
    }
    setAgeDays(p, days);
  };
  walk(rootDir);
}

function setTreeAgeHours(rootDir, hours) {
  const walk = (p) => {
    const stat = fs.lstatSync(p);
    if (stat.isSymbolicLink()) return;
    if (stat.isDirectory()) {
      for (const name of fs.readdirSync(p)) {
        walk(path.join(p, name));
      }
    }
    setAgeHours(p, hours);
  };
  walk(rootDir);
}

function listLooseObjects(gitDir) {
  const objectsDir = path.join(gitDir, 'objects');
  const out = [];
  for (const entry of fs.readdirSync(objectsDir)) {
    if (!/^[0-9a-f]{2}$/.test(entry)) continue;
    const sub = path.join(objectsDir, entry);
    for (const obj of fs.readdirSync(sub)) {
      out.push(`${entry}/${obj}`);
    }
  }
  return out.sort();
}

function initRepo(dir, { withRemote = true } = {}) {
  const work = path.join(dir, 'repo');
  fs.mkdirSync(work, { recursive: true });
  git(work, ['init', '-q', '--template=', '-b', 'master']);
  writeFile(path.join(work, '.gitignore'), '/target\n/dist\n/.artifacts/\n.env*\n/.vercel\n');
  writeFile(path.join(work, '.test-scratch', '.gitignore'), '*\n!.gitignore\n');
  writeFile(path.join(work, 'README.md'), 'init\n');
  git(work, ['add', '.']);
  git(work, ['commit', '-qm', 'initial']);
  let remote = null;
  if (withRemote) {
    remote = path.join(dir, 'origin.git');
    git(dir, ['init', '-q', '--bare', '--template=', remote]);
    git(work, ['remote', 'add', 'origin', remote]);
    git(work, ['push', '-q', '-u', 'origin', 'master']);
  }
  return { work, remote };
}

function getPageSize() {
  try {
    const out = execFileSync('getconf', ['PAGE_SIZE'], { encoding: 'utf8' }).trim();
    const n = Number(out);
    if (Number.isInteger(n) && n >= 4096) return n;
  } catch {
    // fallback
  }
  return 4096;
}

async function stopProcessGroup(child) {
  if (!child || child.exitCode !== null || child.signalCode !== null) return;
  const exited = new Promise((resolve) => child.once('exit', resolve));
  try {
    process.kill(-child.pid, 'SIGTERM');
  } catch {
    child.kill('SIGTERM');
  }
  await exited;
}

test('merge detection: preview writes zero loose objects; apply cleans ancestor/merge/rebased/squash and preserves unmerged/partial/evil-merge/empty-tree/orphan/SIGPIPE/tag-shadow/offline-partial-clone', () => {
  const tmp = makeTempDir('oma-cleanup-merge-');
  try {
    const { work } = initRepo(tmp, { withRemote: true });

    // 1. Ancestor-merged branch + linked worktree
    git(work, ['checkout', '-qb', 'feat/ancestor']);
    writeFile(path.join(work, 'anc.txt'), 'anc\n');
    git(work, ['add', 'anc.txt']);
    git(work, ['commit', '-qm', 'ancestor commit']);
    git(work, ['checkout', '-q', 'master']);
    git(work, ['merge', '-q', '--no-ff', 'feat/ancestor', '-m', 'merge ancestor']);

    // 2. Single-commit rebased/cherry-picked branch (tests single-line `- <sha>` cherry_out)
    git(work, ['checkout', '-qb', 'feat/rebased']);
    writeFile(path.join(work, 'reb.txt'), 'reb\n');
    git(work, ['add', 'reb.txt']);
    git(work, ['commit', '-qm', 'rebased commit']);
    const rebSha = git(work, ['rev-parse', 'HEAD']);
    git(work, ['checkout', '-q', 'master']);
    writeFile(path.join(work, 'master-step1.txt'), 'm1\n');
    git(work, ['add', 'master-step1.txt']);
    git(work, ['commit', '-qm', 'master step 1']);
    git(work, ['cherry-pick', rebSha]);

    // 3. Multi-commit (>=2) squash-merged branch (exercises commit-tree squash probe)
    git(work, ['checkout', '-qb', 'feat/squash', 'master~1']);
    writeFile(path.join(work, 'sq1.txt'), 'sq1\n');
    git(work, ['add', 'sq1.txt']);
    git(work, ['commit', '-qm', 'squash part 1']);
    writeFile(path.join(work, 'sq2.txt'), 'sq2\n');
    git(work, ['add', 'sq2.txt']);
    git(work, ['commit', '-qm', 'squash part 2']);
    git(work, ['checkout', '-q', 'master']);
    git(work, ['merge', '-q', '--squash', 'feat/squash']);
    git(work, ['commit', '-qm', 'squash feat/squash']);

    // 4. Partially merged branch with line 1 `+` (unmerged) and line 2 `-` (merged) -> MUST KEEP
    git(work, ['checkout', '-qb', 'feat/partial-plus-first', 'master~1']);
    writeFile(path.join(work, 'partial-unmerged.txt'), 'keep\n');
    git(work, ['add', 'partial-unmerged.txt']);
    git(work, ['commit', '-qm', 'unmerged first']);
    writeFile(path.join(work, 'partial-merged.txt'), 'picked\n');
    git(work, ['add', 'partial-merged.txt']);
    git(work, ['commit', '-qm', 'merged second']);
    const pickedSha = git(work, ['rev-parse', 'HEAD']);
    git(work, ['checkout', '-q', 'master']);
    git(work, ['cherry-pick', pickedSha]);

    // 5. Evil merge paired with a cherry-picked non-merge commit -> cherry_out is `- <sha>` ONLY,
    //    so this genuinely exercises the `rev-list --merges` guard -> MUST KEEP!
    git(work, ['checkout', '-qb', 'feat/evil-merge-with-picked', 'master~1']);
    writeFile(path.join(work, 'picked-before-evil.txt'), 'picked\n');
    git(work, ['add', 'picked-before-evil.txt']);
    git(work, ['commit', '-qm', 'picked before evil']);
    const evilPickedSha = git(work, ['rev-parse', 'HEAD']);
    git(work, ['merge', '-q', '--no-ff', '--no-commit', 'master']);
    writeFile(path.join(work, 'evil-resolution.txt'), 'evil\n');
    git(work, ['add', 'evil-resolution.txt']);
    git(work, ['commit', '-qm', 'evil merge']);
    git(work, ['checkout', '-q', 'master']);
    git(work, ['cherry-pick', evilPickedSha]);

    // 6. Non-orphan branch with tip_tree == mb_tree (add + revert -> empty net tree diff) -> MUST KEEP
    git(work, ['checkout', '-qb', 'feat/empty-tree-diff', 'master~1']);
    writeFile(path.join(work, 'revert-me.txt'), 'tmp\n');
    git(work, ['add', 'revert-me.txt']);
    git(work, ['commit', '-qm', 'add tmp']);
    git(work, ['rm', '-q', 'revert-me.txt']);
    git(work, ['commit', '-qm', 'remove tmp']);
    git(work, ['checkout', '-q', 'master']);

    // 7. Empty-commit orphan branch -> MUST KEEP
    git(work, ['checkout', '-q', '--orphan', 'feat/orphan-empty']);
    git(work, ['rm', '-rfq', '.']);
    git(work, ['commit', '-q', '--allow-empty', '-m', 'empty orphan']);
    git(work, ['checkout', '-q', 'master']);

    // 8. Tag-shadowed local branches:
    // (a) unmerged local branch `shadow` shadowed by merged tag `shadow` -> MUST KEEP
    // (b) merged local branch `shadow-merged` shadowed by unmerged tag `shadow-merged` -> MUST DELETE (proves %(refname:lstrip=2) + OID!)
    git(work, ['tag', 'shadow', 'master']);
    git(work, ['checkout', '-qb', 'shadow']);
    writeFile(path.join(work, 'shadow-unmerged.txt'), 'unmerged\n');
    git(work, ['add', 'shadow-unmerged.txt']);
    git(work, ['commit', '-qm', 'unmerged commit on shadow branch']);
    git(work, ['tag', 'shadow-merged', 'shadow']);
    git(work, ['checkout', '-q', 'master']);
    git(work, ['branch', 'shadow-merged', 'master']);

    // 9. Large divergent branch (>pipe+grep buffer lines of `git cherry` output) -> MUST KEEP (SIGPIPE regression)
    const pageSize = getPageSize();
    const cherryCommits = Math.ceil((16 * pageSize + 131072) / 43);
    const baseForLarge = git(work, ['rev-parse', 'master']);
    const lines = [];
    lines.push('commit refs/heads/feat/large-unmerged');
    lines.push('mark :1');
    lines.push('committer Cleanup QA <cleanup-qa@example.invalid> 1700000000 +0000');
    lines.push('data 4\nc001');
    lines.push(`from ${baseForLarge}`);
    lines.push('M 100644 inline large-counter.txt');
    lines.push('data 2\n1\n');
    for (let i = 2; i <= cherryCommits; i += 1) {
      const payload = `${i}\n`;
      lines.push('commit refs/heads/feat/large-unmerged');
      lines.push(`mark :${i}`);
      lines.push(`committer Cleanup QA <cleanup-qa@example.invalid> ${1700000000 + i} +0000`);
      lines.push('data 1\nc');
      lines.push(`from :${i - 1}`);
      lines.push('M 100644 inline large-counter.txt');
      lines.push(`data ${payload.length}\n${payload}`);
    }
    lines.push('done\n');
    git(work, ['fast-import', '--quiet'], {}, lines.join('\n'));

    // Advance master AFTER large branch so merge-base(origin/master, large) != origin/master (actually runs git cherry)
    writeFile(path.join(work, 'master-after-large.txt'), 'after\n');
    git(work, ['add', 'master-after-large.txt']);
    git(work, ['commit', '-qm', 'advance master after large branch']);

    // Push master and also push feat/ancestor to origin so we can assert remote refs stay untouched
    git(work, ['push', '-q', 'origin', 'master', 'feat/ancestor']);

    // 10. Local-master-only merged branch (local master is ahead of origin/master) -> MUST KEEP
    git(work, ['checkout', '-qb', 'feat/local-only-merged']);
    writeFile(path.join(work, 'local-only.txt'), 'local\n');
    git(work, ['add', 'local-only.txt']);
    git(work, ['commit', '-qm', 'local only']);
    git(work, ['checkout', '-q', 'master']);
    git(work, ['merge', '-q', '--no-ff', 'feat/local-only-merged', '-m', 'merge local only (unpushed)']);

    // Add worktrees for squash-merged and unmerged branches + detached merged worktree
    const wtSquash = path.join(tmp, 'wt-squash');
    const wtDetachedMerged = path.join(tmp, 'wt-detached-merged');
    const wtDetachedUnmerged = path.join(tmp, 'wt-detached-unmerged');
    git(work, ['worktree', 'add', '-q', wtSquash, 'feat/squash']);
    git(work, ['worktree', 'add', '-q', '--detach', wtDetachedMerged, 'origin/master~1']);
    git(work, ['worktree', 'add', '-q', '--detach', wtDetachedUnmerged, 'feat/partial-plus-first']);

    // Enable commit.gpgsign=true in repo config and strip author/committer env vars to simulate headless systemd!
    git(work, ['config', 'commit.gpgsign', 'true']);
    const headlessEnv = {
      GIT_AUTHOR_NAME: undefined,
      GIT_AUTHOR_EMAIL: undefined,
      GIT_COMMITTER_NAME: undefined,
      GIT_COMMITTER_EMAIL: undefined,
      GIT_CONFIG_COUNT: undefined,
      GIT_CONFIG_KEY_0: undefined,
      GIT_CONFIG_VALUE_0: undefined,
      GIT_CONFIG_KEY_1: undefined,
      GIT_CONFIG_VALUE_1: undefined,
    };

    const looseBefore = listLooseObjects(path.join(work, '.git'));
    const preview = runCleanup(work, [], headlessEnv);
    assert.equal(preview.status, 0, preview.stderr);
    assert.match(preview.stdout, /== worktrees merged into origin\/master \([0-9a-f]{8}\)/);
    assert.match(preview.stdout, /would delete: worktree .*wt-squash \[feat\/squash\]/);
    assert.match(preview.stdout, /would delete: worktree .*wt-detached-merged \[detached\]/);
    assert.match(preview.stdout, /would delete: branch feat\/ancestor/);
    assert.match(preview.stdout, /would delete: branch feat\/rebased/);
    assert.match(preview.stdout, /would delete: branch feat\/squash/);
    assert.match(preview.stdout, /would delete: branch shadow-merged/);
    assert.doesNotMatch(preview.stdout, /feat\/partial-plus-first/);
    assert.doesNotMatch(preview.stdout, /feat\/evil-merge-with-picked/);
    assert.doesNotMatch(preview.stdout, /feat\/empty-tree-diff/);
    assert.doesNotMatch(preview.stdout, /feat\/orphan-empty/);
    assert.doesNotMatch(preview.stdout, /branch shadow \(/);
    assert.doesNotMatch(preview.stdout, /feat\/large-unmerged/);
    assert.doesNotMatch(preview.stdout, /feat\/local-only-merged/);
    assert.doesNotMatch(preview.stdout, /wt-detached-unmerged/);
    assert.match(preview.stdout, /\(preview only; re-run with --apply to delete\)/);

    // Zero loose objects written during preview!
    const looseAfterPreview = listLooseObjects(path.join(work, '.git'));
    assert.deepEqual(looseAfterPreview, looseBefore, 'preview must not write loose objects into .git/objects');
    assert.ok(fs.existsSync(wtSquash));
    assert.ok(fs.existsSync(wtDetachedMerged));

    // Apply cleanup under headless gpgsign=true env
    const applied = runCleanup(work, ['--apply'], headlessEnv);
    assert.equal(applied.status, 0, applied.stderr);
    assert.equal(fs.existsSync(wtSquash), false);
    assert.equal(fs.existsSync(wtDetachedMerged), false);
    assert.equal(fs.existsSync(wtDetachedUnmerged), true);

    const remainingBranches = git(work, ['for-each-ref', '--format=%(refname:lstrip=2)', 'refs/heads']).split('\n');
    for (const gone of ['feat/ancestor', 'feat/rebased', 'feat/squash', 'shadow-merged']) {
      assert.ok(!remainingBranches.includes(gone), `expected ${gone} deleted`);
    }
    for (const kept of [
      'master',
      'feat/partial-plus-first',
      'feat/evil-merge-with-picked',
      'feat/empty-tree-diff',
      'feat/orphan-empty',
      'shadow',
      'feat/large-unmerged',
      'feat/local-only-merged',
    ]) {
      assert.ok(remainingBranches.includes(kept), `expected ${kept} preserved`);
    }
    // Remote ref refs/remotes/origin/feat/ancestor MUST stay untouched
    const remoteRef = git(work, ['rev-parse', '--verify', 'refs/remotes/origin/feat/ancestor']);
    assert.ok(remoteRef.length === 40);

    // Second preview should report nothing to delete
    const secondPreview = runCleanup(work, [], headlessEnv);
    assert.equal(secondPreview.status, 0, secondPreview.stderr);
    assert.match(secondPreview.stdout, /\(preview only; nothing to delete\)/);

    // 11. Local master fallback when no origin/master exists
    const noRemoteDir = makeTempDir('oma-cleanup-noremote-');
    try {
      const { work: nrWork } = initRepo(noRemoteDir, { withRemote: false });
      git(nrWork, ['checkout', '-qb', 'feat/local-fallback']);
      writeFile(path.join(nrWork, 'lf.txt'), 'lf\n');
      git(nrWork, ['add', 'lf.txt']);
      git(nrWork, ['commit', '-qm', 'lf']);
      git(nrWork, ['checkout', '-q', 'master']);
      git(nrWork, ['merge', '-q', '--no-ff', 'feat/local-fallback', '-m', 'merge lf']);
      const res = runCleanup(nrWork, ['--apply']);
      assert.equal(res.status, 0, res.stderr);
      assert.match(res.stdout, /== worktrees merged into master \([0-9a-f]{8}\)/);
      assert.match(res.stdout, /delete: branch feat\/local-fallback/);
    } finally {
      cleanupDir(noRemoteDir);
    }

    // 12. Genuine offline partial/blobless clone with missing historical blobs:
    //     branch `feat/offline-cherry` IS cherry-picked onto master (so online with lazy fetch it would match),
    //     then master overwrites `changing.txt` to v3 so the intermediate blobs are absent locally in the blobless clone.
    //     Offline, GIT_NO_LAZY_FETCH=1 forces `git cherry` to exit 128 and oma-cleanup.sh MUST fail closed (exit 0, keep branch).
    const partialDir = makeTempDir('oma-cleanup-partial-');
    try {
      const seedWork = path.join(partialDir, 'seed');
      const srcBare = path.join(partialDir, 'src.git');
      fs.mkdirSync(seedWork, { recursive: true });
      git(seedWork, ['init', '-q', '--template=', '-b', 'master']);
      writeFile(path.join(seedWork, 'changing.txt'), 'v1\n');
      git(seedWork, ['add', 'changing.txt']);
      git(seedWork, ['commit', '-qm', 'v1']);
      const v1Sha = git(seedWork, ['rev-parse', 'HEAD']);
      git(seedWork, ['checkout', '-qb', 'feat/offline-cherry', v1Sha]);
      writeFile(path.join(seedWork, 'changing.txt'), 'v2-from-branch\n');
      git(seedWork, ['add', 'changing.txt']);
      git(seedWork, ['commit', '-qm', 'v2 on branch']);
      const brSha = git(seedWork, ['rev-parse', 'HEAD']);
      git(seedWork, ['checkout', '-q', 'master']);
      writeFile(path.join(seedWork, 'other.txt'), 'other\n');
      git(seedWork, ['add', 'other.txt']);
      git(seedWork, ['commit', '-qm', 'advance master']);
      git(seedWork, ['cherry-pick', brSha]);
      writeFile(path.join(seedWork, 'changing.txt'), 'v3-final\n');
      git(seedWork, ['add', 'changing.txt']);
      git(seedWork, ['commit', '-qm', 'v3 overwrite']);

      git(partialDir, ['clone', '-q', '--bare', seedWork, srcBare]);
      git(srcBare, ['config', 'uploadpack.allowFilter', 'true']);
      const partialWork = path.join(partialDir, 'partial');
      git(partialDir, ['clone', '-q', '--filter=blob:none', `file://${srcBare}`, partialWork]);
      git(partialWork, ['branch', 'feat/offline-cherry', 'origin/feat/offline-cherry']);
      const missingBefore = git(partialWork, ['rev-list', '--objects', '--missing=print', '--all'], {
        GIT_NO_LAZY_FETCH: '1',
      });
      assert.match(missingBefore, /^\?[0-9a-f]{40}/m, 'blobless clone must actually have missing historical blobs');
      fs.rmSync(srcBare, { recursive: true, force: true });

      const partialRes = runCleanup(partialWork, ['--apply']);
      assert.equal(partialRes.status, 0, partialRes.stderr);
      const branches = git(partialWork, ['for-each-ref', '--format=%(refname:lstrip=2)', 'refs/heads']).split('\n');
      assert.ok(branches.includes('feat/offline-cherry'), 'offline partial clone must fail closed and keep branch when blobs are missing');
    } finally {
      cleanupDir(partialDir);
    }
  } finally {
    cleanupDir(tmp);
  }
});

test('worktree, branch, and target/ protections: locked, invoking, detached, git-ops, nested, protected .artifacts/dist, dirty/ignored, stale prune, reused-path ownership, cargo-lock (active vs idle), depth-4 target, and --apply lock contention', async () => {
  const tmp = makeTempDir('oma-cleanup-wt-');
  try {
    const { work } = initRepo(tmp, { withRemote: true });
    writeFile(path.join(work, 'base.txt'), 'v1\n');
    git(work, ['add', 'base.txt']);
    git(work, ['commit', '-qm', 'base v1']);
    git(work, ['push', '-q', 'origin', 'master']);

    // 1. Locked worktree on a merged branch + old target/ -> ALL preserved (no crash!)
    const wtLocked = path.join(tmp, 'wt-locked');
    git(work, ['worktree', 'add', '-q', wtLocked, '-b', 'feat/locked-merged', 'origin/master']);
    git(work, ['worktree', 'lock', '--reason', 'do not touch', wtLocked]);
    writeFile(path.join(wtLocked, 'target', 'old.o'), 'o');
    setTreeAgeDays(path.join(wtLocked, 'target'), 30);

    // 2. wip/* worktree + old target/ -> preserved
    const wtWip = path.join(tmp, 'wt-wip');
    git(work, ['worktree', 'add', '-q', wtWip, '-b', 'wip/experiment', 'origin/master']);
    writeFile(path.join(wtWip, 'target', 'old.o'), 'o');
    setTreeAgeDays(path.join(wtWip, 'target'), 30);

    // 3. Staged-only worktree -> preserved (and its merged branch preserved)
    const wtStaged = path.join(tmp, 'wt-staged');
    git(work, ['worktree', 'add', '-q', wtStaged, '-b', 'feat/staged', 'origin/master']);
    writeFile(path.join(wtStaged, 'staged.txt'), 's');
    git(wtStaged, ['add', 'staged.txt']);

    // 4. Untracked file with status.showUntrackedFiles=no -> still preserved!
    const wtUntracked = path.join(tmp, 'wt-untracked');
    git(work, ['worktree', 'add', '-q', wtUntracked, '-b', 'feat/untracked', 'origin/master']);
    git(work, ['config', 'status.showUntrackedFiles', 'no']);
    writeFile(path.join(wtUntracked, 'newfile.txt'), 'u');

    // 5. Ignored local files (.env with synthetic value + glob-named `*` file) -> preserved without globbing
    const wtEnv = path.join(tmp, 'wt-env');
    git(work, ['worktree', 'add', '-q', wtEnv, '-b', 'feat/with-env', 'origin/master']);
    writeFile(path.join(wtEnv, '.env.local'), 'LOCAL_DUMMY_FLAG=1\n');
    writeFile(path.join(wtEnv, '.env.star*'), 'LOCAL_DUMMY_FLAG=2\n');

    // 6. Rebuildable-only ignored dirs (target/, .test-scratch/, disposable .artifacts/) -> REMOVED under --apply
    const wtRebuildable = path.join(tmp, 'wt-rebuildable');
    git(work, ['worktree', 'add', '-q', wtRebuildable, '-b', 'feat/rebuildable', 'origin/master']);
    writeFile(path.join(wtRebuildable, 'target', 'old.o'), 'o');
    setTreeAgeDays(path.join(wtRebuildable, 'target'), 30);
    writeFile(path.join(wtRebuildable, '.test-scratch', 'tmp.bin'), 't');
    writeFile(path.join(wtRebuildable, '.artifacts', 'scratch', 'out.log'), 'a');

    // 7. Worktrees with protected .artifacts / dist (craft-gap-stack, --keep match in .artifacts/, --keep match in dist/, symlinked .artifacts)
    const wtProtectedArt = path.join(tmp, 'wt-protected-art');
    git(work, ['worktree', 'add', '-q', wtProtectedArt, '-b', 'feat/prot-art', 'origin/master']);
    writeFile(path.join(wtProtectedArt, '.artifacts', 'craft-gap-stack', 'implementation', 'proof.txt'), 'raw');

    const wtProtectedKeepArt = path.join(tmp, 'wt-protected-keep-art');
    git(work, ['worktree', 'add', '-q', wtProtectedKeepArt, '-b', 'feat/prot-keep-art', 'origin/master']);
    writeFile(path.join(wtProtectedKeepArt, '.artifacts', 'qa-evidence', 'run.json'), '{}');

    const wtProtectedDist = path.join(tmp, 'wt-protected-dist');
    git(work, ['worktree', 'add', '-q', wtProtectedDist, '-b', 'feat/prot-dist', 'origin/master']);
    writeFile(path.join(wtProtectedDist, 'dist', 'qa-bundle.tar.gz'), 'b');

    const wtSymDist = path.join(tmp, 'wt-sym-dist');
    git(work, ['worktree', 'add', '-q', wtSymDist, '-b', 'feat/sym-dist', 'origin/master']);
    const extDistWt = path.join(tmp, 'ext-dist-target');
    writeFile(path.join(extDistWt, 'x.txt'), 'x');
    fs.symlinkSync(extDistWt, path.join(wtSymDist, 'dist'));

    // 8. Nested registered worktree -> outer worktree KEPT
    const wtOuter = path.join(tmp, 'wt-outer');
    git(work, ['worktree', 'add', '-q', wtOuter, '-b', 'feat/outer', 'origin/master']);
    const wtInner = path.join(wtOuter, '.artifacts', 'wt-inner');
    git(work, ['worktree', 'add', '-q', wtInner, '-b', 'feat/inner-unmerged', 'origin/master']);
    writeFile(path.join(wtInner, 'inner.txt'), 'i');
    git(wtInner, ['add', 'inner.txt']);
    git(wtInner, ['commit', '-qm', 'inner unmerged']);

    // 9. Active git rebase worktree (detached HEAD at origin/master + rebase-merge/head-name + old target/) -> worktree, branch, AND target/ KEPT
    const wtRebase = path.join(tmp, 'wt-rebase');
    git(work, ['branch', 'feat/mid-rebase', 'origin/master']);
    git(work, ['worktree', 'add', '-q', '--detach', wtRebase, 'origin/master']);
    const wtRebaseGitDir = git(wtRebase, ['rev-parse', '--path-format=absolute', '--git-dir']);
    writeFile(path.join(wtRebaseGitDir, 'rebase-merge', 'head-name'), 'refs/heads/feat/mid-rebase\n');
    writeFile(path.join(wtRebase, 'target', 'old.o'), 'o');
    setTreeAgeDays(path.join(wtRebase, 'target'), 30);

    // 10. Invoking worktree (merged, with old target/, invoked via symlinked subdir!) -> preserved
    const wtInvoke = path.join(tmp, 'wt-invoke');
    git(work, ['worktree', 'add', '-q', wtInvoke, '-b', 'feat/invoking', 'origin/master']);
    fs.mkdirSync(path.join(wtInvoke, 'sub'), { recursive: true });
    writeFile(path.join(wtInvoke, 'target', 'old.o'), 'o');
    setTreeAgeDays(path.join(wtInvoke, 'target'), 30);
    const wtInvokeLink = path.join(tmp, 'wt-invoke-symlink');
    fs.symlinkSync(wtInvoke, wtInvokeLink);
    // Main checkout old target/ must ALSO be skipped
    writeFile(path.join(work, 'target', 'old.o'), 'o');
    setTreeAgeDays(path.join(work, 'target'), 30);

    // 11. Unmerged worktrees testing target/ rules:
    // (a) Old target/ WITH an idle (unlocked) .cargo-lock -> MUST BE DELETED (proves unlocked lockfile does not block!)
    const wtOldTarget = path.join(tmp, 'wt-old-target');
    git(work, ['worktree', 'add', '-q', wtOldTarget, '-b', 'feat/old-target', 'origin/master']);
    writeFile(path.join(wtOldTarget, 'u.txt'), 'u');
    git(wtOldTarget, ['add', 'u.txt']);
    git(wtOldTarget, ['commit', '-qm', 'unmerged old target']);
    writeFile(path.join(wtOldTarget, 'target', 'debug', 'old.o'), 'o');
    writeFile(path.join(wtOldTarget, 'target', '.cargo-lock'), '');
    setTreeAgeDays(path.join(wtOldTarget, 'target'), 30);

    // (b) Depth-4 recent file under target/aarch64-unknown-linux-gnu/release/deps/ -> KEPT
    const wtDepth4 = path.join(tmp, 'wt-depth4-target');
    git(work, ['worktree', 'add', '-q', wtDepth4, '-b', 'feat/depth4-target', 'origin/master']);
    writeFile(path.join(wtDepth4, 'u.txt'), 'u');
    git(wtDepth4, ['add', 'u.txt']);
    git(wtDepth4, ['commit', '-qm', 'unmerged depth4']);
    const deepFile = path.join(wtDepth4, 'target', 'aarch64-unknown-linux-gnu', 'release', 'deps', 'fresh.o');
    writeFile(deepFile, 'f');
    setTreeAgeDays(path.join(wtDepth4, 'target'), 30);
    setAgeDays(deepFile, 0);

    // (c) Symlinked target/ -> NEVER deleted
    const wtSymTarget = path.join(tmp, 'wt-sym-target');
    git(work, ['worktree', 'add', '-q', wtSymTarget, '-b', 'feat/sym-target', 'origin/master']);
    writeFile(path.join(wtSymTarget, 'u.txt'), 'u');
    git(wtSymTarget, ['add', 'u.txt']);
    git(wtSymTarget, ['commit', '-qm', 'unmerged sym']);
    const sharedTarget = path.join(tmp, 'shared-cargo-target');
    writeFile(path.join(sharedTarget, 'cached.o'), 'c');
    setTreeAgeDays(sharedTarget, 30);
    fs.symlinkSync(sharedTarget, path.join(wtSymTarget, 'target'));

    // (d) Active .cargo-lock held by flock on unmerged worktree (target/ KEPT) AND on clean merged worktree (entire worktree KEPT!)
    const wtCargoLock = path.join(tmp, 'wt-cargo-lock');
    git(work, ['worktree', 'add', '-q', wtCargoLock, '-b', 'feat/cargo-lock', 'origin/master']);
    writeFile(path.join(wtCargoLock, 'u.txt'), 'u');
    git(wtCargoLock, ['add', 'u.txt']);
    git(wtCargoLock, ['commit', '-qm', 'unmerged cargo lock']);
    const cargoLockPath = path.join(wtCargoLock, 'target', '.cargo-lock');
    writeFile(cargoLockPath, '');
    setTreeAgeDays(path.join(wtCargoLock, 'target'), 30);

    const wtMergedCargoLock = path.join(tmp, 'wt-merged-cargo-lock');
    git(work, ['worktree', 'add', '-q', wtMergedCargoLock, '-b', 'feat/merged-cargo-lock', 'origin/master']);
    const mergedCargoLockPath = path.join(wtMergedCargoLock, 'target', '.cargo-lock');
    writeFile(mergedCargoLockPath, '');
    setTreeAgeDays(path.join(wtMergedCargoLock, 'target'), 30);

    // (e) Reused path: stale registration whose directory was replaced by a separate standalone git repo with an old target/ -> target/ MUST NOT BE DELETED!
    const wtReused = path.join(tmp, 'wt-reused-path');
    git(work, ['worktree', 'add', '-q', wtReused, '-b', 'feat/reused', 'origin/master']);
    fs.rmSync(wtReused, { recursive: true, force: true });
    fs.mkdirSync(wtReused, { recursive: true });
    git(wtReused, ['init', '-q', '--template=', '-b', 'master']);
    writeFile(path.join(wtReused, 'other.txt'), 'other\n');
    git(wtReused, ['add', 'other.txt']);
    git(wtReused, ['commit', '-qm', 'separate repo']);
    writeFile(path.join(wtReused, 'target', 'separate.o'), 's');
    setTreeAgeDays(path.join(wtReused, 'target'), 30);

    // 12. Kept worktree & kept slashed branch via suffix glob `--keep qa-*` (no leading `*`, tests kept_branch glob fix!)
    const wtKept = path.join(tmp, 'wt-qa-keep');
    git(work, ['worktree', 'add', '-q', wtKept, '-b', 'feat/qa-branch', 'origin/master']);
    git(work, ['branch', 'feat/qa-extra', 'origin/master']);

    // 13. Stale worktree registrations: >1h old (pruned even under non-English LC_MESSAGES!) + <1h old (preserved AFTER --apply!)
    const wtStaleOld = path.join(tmp, 'wt-stale:old');
    git(work, ['worktree', 'add', '-q', wtStaleOld, '-b', 'feat/stale-old', 'origin/master']);
    const staleOldAdmin = git(wtStaleOld, ['rev-parse', '--path-format=absolute', '--git-dir']);
    fs.rmSync(wtStaleOld, { recursive: true, force: true });
    setTreeAgeHours(staleOldAdmin, 2);

    const wtStaleFresh = path.join(tmp, 'wt-stale-fresh');
    git(work, ['worktree', 'add', '-q', wtStaleFresh, '-b', 'feat/stale-fresh', 'origin/master']);
    const staleFreshAdmin = git(wtStaleFresh, ['rev-parse', '--path-format=absolute', '--git-dir']);
    fs.rmSync(wtStaleFresh, { recursive: true, force: true });

    // Hold exclusive flocks on both .cargo-lock files while running preview & apply
    const lockHolder1 = spawn('flock', ['-x', cargoLockPath, 'bash', '-c', 'echo READY; exec sleep 30'], {
      detached: true,
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    const lockHolder2 = spawn('flock', ['-x', mergedCargoLockPath, 'bash', '-c', 'echo READY; exec sleep 30'], {
      detached: true,
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    await Promise.all([
      new Promise((resolve, reject) => {
        lockHolder1.stdout.once('data', resolve);
        lockHolder1.once('error', reject);
      }),
      new Promise((resolve, reject) => {
        lockHolder2.stdout.once('data', resolve);
        lockHolder2.once('error', reject);
      }),
    ]);

    try {
      // Preview invoked from symlinked subdir of wtInvoke, with poisoned GIT_DIR/CDPATH and non-English LC_MESSAGES!
      const prev = runCleanup(
        path.join(wtInvokeLink, 'sub'),
        ['--keep', 'qa-*', '--keep', 'wt-qa-*'],
        { GIT_DIR: '/nonexistent/poison.git', CDPATH: '.:/tmp', LC_MESSAGES: 'de_DE.UTF-8' },
      );
      assert.equal(prev.status, 0, prev.stderr);
      assert.match(prev.stdout, /keep \(locked\): .*wt-locked/);
      assert.match(prev.stdout, /keep \(protected branch wip\/experiment\): .*wt-wip/);
      assert.match(prev.stdout, /keep \(uncommitted changes\): .*wt-staged/);
      assert.match(prev.stdout, /keep \(uncommitted changes\): .*wt-untracked/);
      assert.match(prev.stdout, /keep \(ignored local files: \.env\.local, \.env\.star\*\): .*wt-env/);
      assert.match(prev.stdout, /keep \(protected \.artifacts\): .*wt-protected-art/);
      assert.match(prev.stdout, /keep \(protected \.artifacts\): .*wt-protected-keep-art/);
      assert.match(prev.stdout, /keep \(protected dist\): .*wt-protected-dist/);
      assert.match(prev.stdout, /keep \(protected dist\): .*wt-sym-dist/);
      assert.match(prev.stdout, /keep \(contains nested worktree\): .*wt-outer/);
      assert.match(prev.stdout, /keep \(git operation in progress\): .*wt-rebase/);
      assert.match(prev.stdout, /keep \(invalid worktree metadata\): .*wt-reused-path/);
      assert.match(prev.stdout, /keep \(matched keep rule\): .*wt-qa-keep/);
      assert.match(prev.stdout, /keep \(active cargo lock\): .*wt-merged-cargo-lock\n/);
      assert.match(prev.stdout, /would delete: stale worktree registration .*wt-stale:old/);
      assert.match(prev.stdout, /keep \(stale registration within 1h grace window\): .*wt-stale-fresh/);
      assert.match(prev.stdout, /would delete: worktree .*wt-rebuildable \[feat\/rebuildable\]/);
      assert.match(prev.stdout, /keep \(active cargo lock\): .*wt-cargo-lock\/target/);
      assert.match(prev.stdout, /would delete: .*wt-old-target\/target/);
      assert.match(prev.stdout, /pass the same --keep flags with --apply/);
      assert.doesNotMatch(prev.stdout, /would delete: .*wt-rebuildable\/target/);
      assert.doesNotMatch(prev.stdout, /would delete: .*wt-reused-path\/target/);
      assert.doesNotMatch(prev.stdout, /would delete: .*wt-rebase\/target/);
      assert.doesNotMatch(prev.stdout, /branch feat\/locked-merged/);
      assert.doesNotMatch(prev.stdout, /branch feat\/invoking/);
      assert.doesNotMatch(prev.stdout, /branch feat\/mid-rebase/);
      assert.doesNotMatch(prev.stdout, /branch feat\/qa-branch/);
      assert.doesNotMatch(prev.stdout, /branch feat\/qa-extra/);

      // Test concurrent --apply lock contention on oma-cleanup.lock -> skips cleanly with exit 0!
      const cleanupLockPath = path.join(work, '.git', 'oma-cleanup.lock');
      const applyLockHolder = spawn('flock', ['-x', cleanupLockPath, 'bash', '-c', 'echo READY; exec sleep 30'], {
        detached: true,
        stdio: ['ignore', 'pipe', 'pipe'],
      });
      await new Promise((resolve, reject) => {
        applyLockHolder.stdout.once('data', resolve);
        applyLockHolder.once('error', reject);
      });
      try {
        const skipped = runCleanup(path.join(wtInvokeLink, 'sub'), ['--apply', '--keep=qa-*', '--keep=wt-qa-*']);
        assert.equal(skipped.status, 0);
        assert.match(skipped.stderr, /already active; skipping/);
        assert.equal(fs.existsSync(wtRebuildable), true, 'skipped concurrent --apply must delete nothing');
      } finally {
        await stopProcessGroup(applyLockHolder);
      }

      // Apply cleanup from symlinked subdir of wtInvoke
      const app = runCleanup(path.join(wtInvokeLink, 'sub'), ['--apply', '--keep=qa-*', '--keep=wt-qa-*'], {
        LC_MESSAGES: 'de_DE.UTF-8',
      });
      assert.equal(app.status, 0, app.stderr);
      assert.equal(fs.existsSync(wtRebuildable), false, 'rebuildable-only merged worktree removed');
      assert.equal(fs.existsSync(path.join(wtOldTarget, 'target')), false, 'old target with unlocked .cargo-lock removed');
      assert.equal(fs.existsSync(staleOldAdmin), false, 'stale >1h worktree admin pruned');
      assert.equal(fs.existsSync(staleFreshAdmin), true, 'stale <1h worktree admin preserved after --apply');
      assert.equal(fs.existsSync(wtLocked), true);
      assert.equal(fs.existsSync(path.join(wtLocked, 'target')), true);
      assert.equal(fs.existsSync(wtWip), true);
      assert.equal(fs.existsSync(path.join(wtWip, 'target')), true);
      assert.equal(fs.existsSync(wtStaged), true);
      assert.equal(fs.existsSync(wtUntracked), true);
      assert.equal(fs.existsSync(wtEnv), true);
      assert.equal(fs.existsSync(wtProtectedArt), true);
      assert.equal(fs.existsSync(wtProtectedKeepArt), true);
      assert.equal(fs.existsSync(wtProtectedDist), true);
      assert.equal(fs.existsSync(wtSymDist), true);
      assert.equal(fs.existsSync(wtOuter), true);
      assert.equal(fs.existsSync(wtInner), true);
      assert.equal(fs.existsSync(wtRebase), true);
      assert.equal(fs.existsSync(path.join(wtRebase, 'target')), true);
      assert.equal(fs.existsSync(wtReused), true);
      assert.equal(fs.existsSync(path.join(wtReused, 'target', 'separate.o')), true, 'separate repo target/ untouched');
      assert.equal(fs.existsSync(wtInvoke), true);
      assert.equal(fs.existsSync(path.join(wtInvoke, 'target')), true);
      assert.equal(fs.existsSync(path.join(work, 'target')), true);
      assert.equal(fs.existsSync(path.join(wtDepth4, 'target')), true);
      assert.equal(fs.lstatSync(path.join(wtSymTarget, 'target')).isSymbolicLink(), true);
      assert.equal(fs.existsSync(sharedTarget), true);
      assert.equal(fs.existsSync(path.join(wtCargoLock, 'target')), true);
      assert.equal(fs.existsSync(wtMergedCargoLock), true, 'merged worktree with active .cargo-lock preserved');
      assert.equal(fs.existsSync(wtKept), true);

      const branches = git(work, ['for-each-ref', '--format=%(refname:lstrip=2)', 'refs/heads']).split('\n');
      assert.ok(!branches.includes('feat/rebuildable'));
      for (const kept of [
        'master',
        'feat/locked-merged',
        'wip/experiment',
        'feat/staged',
        'feat/untracked',
        'feat/with-env',
        'feat/prot-art',
        'feat/prot-keep-art',
        'feat/prot-dist',
        'feat/sym-dist',
        'feat/outer',
        'feat/mid-rebase',
        'feat/invoking',
        'feat/merged-cargo-lock',
        'feat/qa-branch',
        'feat/qa-extra',
      ]) {
        assert.ok(branches.includes(kept), `expected branch ${kept} preserved`);
      }
    } finally {
      await Promise.all([stopProcessGroup(lockHolder1), stopProcessGroup(lockHolder2)]);
    }

    // Detached invoking worktree + detached main checkout + guarded prune when protected missing worktree exists
    const wtDetInv = path.join(tmp, 'wt-det-inv');
    git(work, ['worktree', 'add', '-q', '--detach', wtDetInv, 'origin/master']);
    const wtProtMissing = path.join(tmp, 'wt-prot-missing');
    git(work, ['worktree', 'add', '-q', wtProtMissing, '-b', 'wip/missing-keep', 'origin/master']);
    const protMissingAdmin = git(wtProtMissing, ['rev-parse', '--path-format=absolute', '--git-dir']);
    fs.rmSync(wtProtMissing, { recursive: true, force: true });
    setTreeAgeHours(protMissingAdmin, 2);
    const wtStaleBlocked = path.join(tmp, 'wt-stale-blocked');
    git(work, ['worktree', 'add', '-q', wtStaleBlocked, '-b', 'feat/stale-blocked', 'origin/master']);
    const staleBlockedAdmin = git(wtStaleBlocked, ['rev-parse', '--path-format=absolute', '--git-dir']);
    fs.rmSync(wtStaleBlocked, { recursive: true, force: true });
    setTreeAgeHours(staleBlockedAdmin, 2);

    git(work, ['checkout', '-q', '--detach', 'origin/master']);
    const detRes = runCleanup(wtDetInv, ['--apply']);
    assert.equal(detRes.status, 0, detRes.stderr);
    assert.equal(fs.existsSync(wtDetInv), true, 'detached invoking worktree preserved');
    assert.match(detRes.stdout, /prune skipped because a protected worktree is missing/);
    assert.equal(fs.existsSync(protMissingAdmin), true, 'protected missing worktree registration preserved');
    assert.equal(fs.existsSync(staleBlockedAdmin), true, 'global prune suppressed when protected worktree missing');
  } finally {
    cleanupDir(tmp);
  }
});

test('dist/ pruning: exact version matching, omadesign-installer-*, prerelease ordering, .1 vs .0001, dotless-digit non-versions, --keep, <= dist_keep no-op, & symlink safety', () => {
  const tmp = makeTempDir('oma-cleanup-dist-');
  try {
    const { work } = initRepo(tmp, { withRemote: false });
    const dist = path.join(work, 'dist');
    const files = [
      // Version 1 (oldest): 0.6.3-alpha.1 -> pruned
      'omadesign-0.6.3-alpha.1-x86_64-unknown-linux-gnu.tar.gz',
      // Version 2: 0.6.3-rc.1 -> pruned
      'omadesign-0.6.3-rc.1-x86_64-unknown-linux-gnu.tar.gz',
      'omadesign-installer-0.6.3-rc.1-x86_64-linux.tar.gz',
      // Version 3: 0.6.3 (stable; MUST NOT delete 0.6.3-nightly.*!) -> pruned, except one --keep entry
      'omadesign-0.6.3-x86_64-unknown-linux-gnu.tar.gz',
      'omadesign-0.6.3-x86_64-unknown-linux-gnu.tar.gz.sha256',
      'omadesign-v0.6.3-aarch64-unknown-linux-gnu.tar.gz',
      'omadesign-installer-0.6.3-x86_64-linux.tar.gz',
      'omadesign-installer-v0.6.3-aarch64-linux.tar.gz',
      // Version 4 (kept): 0.6.3-nightly.20261011.1 (distinct from .0001!)
      'omadesign-0.6.3-nightly.20261011.1-x86_64-unknown-linux-gnu.tar.gz',
      // Version 5 (kept): 0.6.3-nightly.20261011.0001 (multi-artifact = 1 version)
      'omadesign-0.6.3-nightly.20261011.0001-x86_64-unknown-linux-gnu.tar.gz',
      'omadesign-0.6.3-nightly.20261011.0001-aarch64-unknown-linux-gnu.tar.gz',
      'omadesign-installer-0.6.3-nightly.20261011.0001-x86_64-linux.tar.gz',
      // Version 6 (kept): 0.6.10
      'omadesign-0.6.10-x86_64-unknown-linux-gnu.tar.gz',
      'omadesign-installer-0.6.10-x86_64-linux.tar.gz',
      // Non-version & malformed & dotless-digit filenames -> NEVER pruned and MUST NOT steal dist_keep slots!
      'omadesign-notes.txt',
      'omadesign-2026-04-notes.txt',
      'omadesign-0-notes.txt',
      'omadesign-0.6.3-nightly.20261011.0001.tar.gz',
      'omadesign-0.6.3-rc.1.tar.gz',
    ];
    for (const f of files) {
      writeFile(path.join(dist, f), 'bin');
    }
    writeFile(path.join(dist, 'omadesign-0.6.3-x86_64-unknown-linux-gnu', 'omadesign'), 'elf');

    const res = runCleanup(work, ['--apply', '--keep', 'dist/omadesign-v0.6.3-*']);
    assert.equal(res.status, 0, res.stderr);

    for (const gone of [
      'omadesign-0.6.3-alpha.1-x86_64-unknown-linux-gnu.tar.gz',
      'omadesign-0.6.3-rc.1-x86_64-unknown-linux-gnu.tar.gz',
      'omadesign-installer-0.6.3-rc.1-x86_64-linux.tar.gz',
      'omadesign-0.6.3-x86_64-unknown-linux-gnu.tar.gz',
      'omadesign-0.6.3-x86_64-unknown-linux-gnu.tar.gz.sha256',
      'omadesign-0.6.3-x86_64-unknown-linux-gnu',
      'omadesign-installer-0.6.3-x86_64-linux.tar.gz',
      'omadesign-installer-v0.6.3-aarch64-linux.tar.gz',
    ]) {
      assert.equal(fs.existsSync(path.join(dist, gone)), false, `expected ${gone} deleted`);
    }

    for (const kept of [
      'omadesign-v0.6.3-aarch64-unknown-linux-gnu.tar.gz',
      'omadesign-0.6.3-nightly.20261011.1-x86_64-unknown-linux-gnu.tar.gz',
      'omadesign-0.6.3-nightly.20261011.0001-x86_64-unknown-linux-gnu.tar.gz',
      'omadesign-0.6.3-nightly.20261011.0001-aarch64-unknown-linux-gnu.tar.gz',
      'omadesign-installer-0.6.3-nightly.20261011.0001-x86_64-linux.tar.gz',
      'omadesign-0.6.10-x86_64-unknown-linux-gnu.tar.gz',
      'omadesign-installer-0.6.10-x86_64-linux.tar.gz',
      'omadesign-notes.txt',
      'omadesign-2026-04-notes.txt',
      'omadesign-0-notes.txt',
      'omadesign-0.6.3-nightly.20261011.0001.tar.gz',
      'omadesign-0.6.3-rc.1.tar.gz',
    ]) {
      assert.equal(fs.existsSync(path.join(dist, kept)), true, `expected ${kept} preserved`);
    }

    // Second apply without --keep deletes v0.6.3, leaving exactly 3 versions (<= dist_keep)
    const second = runCleanup(work, ['--apply']);
    assert.equal(second.status, 0, second.stderr);
    assert.equal(fs.existsSync(path.join(dist, 'omadesign-v0.6.3-aarch64-unknown-linux-gnu.tar.gz')), false);

    // Third apply with <= dist_keep (3 versions) MUST be a complete no-op!
    const third = runCleanup(work, ['--apply']);
    assert.equal(third.status, 0, third.stderr);
    assert.doesNotMatch(third.stdout, /^delete:/m);
    assert.equal(fs.existsSync(path.join(dist, 'omadesign-0.6.3-nightly.20261011.1-x86_64-unknown-linux-gnu.tar.gz')), true);
    assert.equal(fs.existsSync(path.join(dist, 'omadesign-0.6.3-nightly.20261011.0001-x86_64-unknown-linux-gnu.tar.gz')), true);
    assert.equal(fs.existsSync(path.join(dist, 'omadesign-0.6.10-x86_64-unknown-linux-gnu.tar.gz')), true);

    // Symlinked dist/ is never followed or deleted
    const extDist = path.join(tmp, 'external-dist');
    writeFile(path.join(extDist, 'omadesign-0.1.0-x86_64-linux.tar.gz'), 'ext');
    fs.rmSync(dist, { recursive: true, force: true });
    fs.symlinkSync(extDist, dist);
    const symRes = runCleanup(work, ['--apply'], { OMA_CLEANUP_DIST_KEEP: '0' });
    assert.equal(symRes.status, 0, symRes.stderr);
    assert.equal(fs.existsSync(path.join(extDist, 'omadesign-0.1.0-x86_64-linux.tar.gz')), true, 'symlinked dist/ untouched');
  } finally {
    cleanupDir(tmp);
  }
});

test('.artifacts/ pruning: craft-gap-stack, worktrees, .oma-cleanup.keep (CRLF + no trailing newline + bare dir + abs path), symlinks, spaces/dash, fail-closed unreadable subdir, and ancestor-only rmdir', () => {
  const tmp = makeTempDir('oma-cleanup-art-');
  try {
    const { work } = initRepo(tmp, { withRemote: false });
    const art = path.join(work, '.artifacts');
    fs.mkdirSync(art, { recursive: true });

    const cgsFile = path.join(art, 'craft-gap-stack', 'implementation', 'camera.dng');
    const cgsEmpty = path.join(art, 'craft-gap-stack', 'implementation', 'empty-sub');
    const cgsSibling = path.join(art, 'craft-gap-stack', 'implementation-other', 'old.txt');
    writeFile(cgsFile, 'raw');
    fs.mkdirSync(cgsEmpty, { recursive: true });
    writeFile(cgsSibling, 'old');
    setAgeDays(cgsFile, 40);
    setAgeDays(cgsSibling, 40);

    const artWt = path.join(art, 'wt-active');
    git(work, ['worktree', 'add', '-q', artWt, '-b', 'feat/art-wt', 'master']);
    writeFile(path.join(artWt, 'u.txt'), 'u');
    git(artWt, ['add', 'u.txt']);
    git(artWt, ['commit', '-qm', 'unmerged art wt']);
    const artWtOld = path.join(artWt, 'old-in-wt.txt');
    const artWtEmpty = path.join(artWt, 'empty-in-wt');
    writeFile(artWtOld, 'old');
    fs.mkdirSync(artWtEmpty, { recursive: true });
    setAgeDays(artWtOld, 40);

    const topOld = path.join(art, 'top-old.log');
    const weirdOld = path.join(art, 'nested', 'sub-a', '-weird file.txt');
    const siblingOld = path.join(art, 'nested', 'sub-b', 'other.txt');
    const freshFile = path.join(art, 'keep-fresh', 'new.log');
    writeFile(topOld, 'top');
    writeFile(weirdOld, 'w');
    writeFile(siblingOld, 's');
    writeFile(freshFile, 'f');
    setAgeDays(topOld, 40);
    setAgeDays(weirdOld, 40);
    setAgeDays(siblingOld, 40);

    const concurrentEmpty = path.join(art, 'version-concurrent-empty');
    fs.mkdirSync(concurrentEmpty, { recursive: true });

    const externalFile = path.join(tmp, 'outside.txt');
    writeFile(externalFile, 'outside');
    setAgeDays(externalFile, 40);
    fs.symlinkSync(externalFile, path.join(art, 'escape-link.txt'));

    const keepDirFile = path.join(art, 'keep-dir', 'nested', 'old.txt');
    const keepDirEmpty = path.join(art, 'keep-dir', 'empty-kept');
    const keepDirSibling = path.join(art, 'keep-dir-other', 'old.txt');
    const absKeepFile = path.join(art, 'abs-keep', 'old.txt');
    const lastLineKeepFile = path.join(art, 'last-line-keep', 'old.txt');
    writeFile(keepDirFile, 'k');
    fs.mkdirSync(keepDirEmpty, { recursive: true });
    writeFile(keepDirSibling, 'del');
    writeFile(absKeepFile, 'k');
    writeFile(lastLineKeepFile, 'k');
    setAgeDays(keepDirFile, 40);
    setAgeDays(keepDirSibling, 40);
    setAgeDays(absKeepFile, 40);
    setAgeDays(lastLineKeepFile, 40);

    fs.writeFileSync(
      path.join(work, '.oma-cleanup.keep'),
      [
        '# comment line',
        '   # indented comment',
        '',
        '.artifacts/keep-dir/',
        `${path.join(art, 'abs-keep')}`,
        '.artifacts/last-line-keep', // intentionally NO trailing newline!
      ].join('\r\n'),
    );

    const prev = runCleanup(artWt, []);
    assert.equal(prev.status, 0, prev.stderr);
    assert.match(prev.stdout, /would delete: 1 old file\(s\) under \.artifacts\n/);
    assert.match(prev.stdout, /would delete: 1 old file\(s\) under \.artifacts\/craft-gap-stack\/implementation-other/);
    assert.match(prev.stdout, /would delete: 1 old file\(s\) under \.artifacts\/keep-dir-other/);
    assert.doesNotMatch(prev.stdout, /craft-gap-stack\/implementation\n/);
    assert.doesNotMatch(prev.stdout, /last-line-keep/);

    const app = runCleanup(artWt, ['--apply']);
    assert.equal(app.status, 0, app.stderr);

    assert.equal(fs.existsSync(topOld), false);
    assert.equal(fs.existsSync(weirdOld), false);
    assert.equal(fs.existsSync(siblingOld), false);
    assert.equal(fs.existsSync(cgsSibling), false);
    assert.equal(fs.existsSync(keepDirSibling), false);
    assert.equal(fs.existsSync(path.join(art, 'nested')), false, 'cascading empty parent dirs removed');
    assert.equal(fs.existsSync(path.join(art, 'keep-dir-other')), false);
    assert.equal(fs.existsSync(art), true, '.artifacts root preserved');
    assert.equal(fs.existsSync(cgsFile), true);
    assert.equal(fs.existsSync(cgsEmpty), true, 'empty dir inside craft-gap-stack/implementation preserved');
    assert.equal(fs.existsSync(artWtOld), true);
    assert.equal(fs.existsSync(artWtEmpty), true, 'empty dir inside linked worktree preserved');
    assert.equal(fs.existsSync(freshFile), true);
    assert.equal(fs.existsSync(concurrentEmpty), true, 'unrelated concurrent empty dir preserved');
    assert.equal(fs.existsSync(externalFile), true, 'symlink target outside .artifacts preserved');
    assert.equal(fs.existsSync(keepDirFile), true);
    assert.equal(fs.existsSync(keepDirEmpty), true);
    assert.equal(fs.existsSync(absKeepFile), true);
    assert.equal(fs.existsSync(lastLineKeepFile), true, 'last line without trailing newline honored');

    // Fail-closed on unreadable subdir inside .artifacts (when non-root)
    if (typeof process.getuid === 'function' && process.getuid() !== 0) {
      const lockedSub = path.join(art, 'no-read-dir');
      const otherOld = path.join(art, 'also-old.log');
      writeFile(otherOld, 'x');
      setAgeDays(otherOld, 40);
      fs.mkdirSync(lockedSub, { recursive: true });
      fs.chmodSync(lockedSub, 0o000);
      try {
        const failRes = runCleanup(work, ['--apply']);
        assert.equal(failRes.status, 1, 'find failure in .artifacts must surface exit 1');
        assert.match(failRes.stderr, /find \.artifacts failed/);
        assert.equal(fs.existsSync(otherOld), true, 'failed find must skip .artifacts deletion');
      } finally {
        fs.chmodSync(lockedSub, 0o700);
      }
    }

    // Symlinked .artifacts root must never be traversed or deleted
    const symArtDir = makeTempDir('oma-cleanup-symart-');
    try {
      const { work: symWork } = initRepo(symArtDir, { withRemote: false });
      const extDir = path.join(symArtDir, 'ext-artifacts');
      const extOld = path.join(extDir, 'ancient.log');
      writeFile(extOld, 'old');
      setAgeDays(extOld, 40);
      fs.symlinkSync(extDir, path.join(symWork, '.artifacts'));
      const symRes = runCleanup(symWork, ['--apply']);
      assert.equal(symRes.status, 0, symRes.stderr);
      assert.equal(fs.existsSync(extOld), true, 'symlinked .artifacts root must be untouched');
    } finally {
      cleanupDir(symArtDir);
    }
  } finally {
    cleanupDir(tmp);
  }
});

test('CLI & env contract: --help, exit-2 validation, injection/octal/64-bit-overflow blocking, custom thresholds, fail-closed target find, missing base branch, non-git/bare repo', () => {
  const tmp = makeTempDir('oma-cleanup-cli-');
  try {
    const { work } = initRepo(tmp, { withRemote: false });

    // --help works even with invalid OMA_CLEANUP_* env vars -> exit 0, stdout only, complete, no code leak
    const help = runCleanup(work, ['--help'], { OMA_CLEANUP_DIST_KEEP: 'bad' });
    assert.equal(help.status, 0);
    assert.equal(help.stderr, '');
    assert.match(help.stdout, /--apply/);
    assert.match(help.stdout, /--keep GLOB/);
    assert.match(help.stdout, /OMA_CLEANUP_ARTIFACT_DAYS/);
    assert.match(help.stdout, /OMA_CLEANUP_TARGET_DAYS/);
    assert.match(help.stdout, /OMA_CLEANUP_DIST_KEEP/);
    assert.match(help.stdout, /\.artifacts\/craft-gap-stack\/implementation/);
    assert.doesNotMatch(help.stdout, /set -euo pipefail/);

    for (const badArgs of [['--keep'], ['--keep', ''], ['--keep='], ['--bogus']]) {
      const r = runCleanup(work, badArgs);
      assert.equal(r.status, 2, `expected exit 2 for ${JSON.stringify(badArgs)}`);
      assert.equal(r.stdout, '');
      assert.ok(r.stderr.length > 0);
    }

    // Invalid env vars (non-numeric, negative, empty, float, octal 08, 64-bit wraparound, bash arithmetic injection, control chars)
    const pwnMarker = path.join(tmp, 'pwned');
    const badEnvs = [
      { OMA_CLEANUP_ARTIFACT_DAYS: 'abc' },
      { OMA_CLEANUP_TARGET_DAYS: '-1' },
      { OMA_CLEANUP_DIST_KEEP: '' },
      { OMA_CLEANUP_DIST_KEEP: '1.5' },
      { OMA_CLEANUP_DIST_KEEP: '08' },
      { OMA_CLEANUP_DIST_KEEP: '18446744073709551616' },
      { OMA_CLEANUP_DIST_KEEP: `a[$(touch ${pwnMarker})]` },
      { OMA_CLEANUP_ARTIFACT_DAYS: '1\n2' },
    ];
    for (const extraEnv of badEnvs) {
      const r = runCleanup(work, [], extraEnv);
      assert.equal(r.status, 2, `expected exit 2 for ${JSON.stringify(extraEnv)}`);
      assert.equal(r.stdout, '');
      assert.ok(r.stderr.includes(Object.keys(extraEnv)[0]));
      assert.ok(!r.stderr.includes('\n2'), 'must not echo raw control chars');
    }
    assert.equal(fs.existsSync(pwnMarker), false, 'arithmetic injection must never execute');

    // Valid custom thresholds across all 3 env vars
    writeFile(path.join(work, 'dist', 'omadesign-0.6.10-x86_64-linux.tar.gz'), 'b');
    const art3d = path.join(work, '.artifacts', 'custom', 'three-days.log');
    writeFile(art3d, 'a');
    setAgeDays(art3d, 3);
    const wtCustom = path.join(tmp, 'wt-custom-target');
    git(work, ['worktree', 'add', '-q', wtCustom, '-b', 'feat/custom-unmerged', 'master']);
    writeFile(path.join(wtCustom, 'u.txt'), 'u');
    git(wtCustom, ['add', 'u.txt']);
    git(wtCustom, ['commit', '-qm', 'unmerged']);
    writeFile(path.join(wtCustom, 'target', 'obj.o'), 'o');
    setTreeAgeDays(path.join(wtCustom, 'target'), 3);

    const customRes = runCleanup(work, [], {
      OMA_CLEANUP_DIST_KEEP: '0',
      OMA_CLEANUP_ARTIFACT_DAYS: '2',
      OMA_CLEANUP_TARGET_DAYS: '2',
    });
    assert.equal(customRes.status, 0, customRes.stderr);
    assert.match(customRes.stdout, /would delete: dist\/omadesign-0\.6\.10-x86_64-linux\.tar\.gz/);
    assert.match(customRes.stdout, /would delete: 1 old file\(s\) under \.artifacts\/custom/);
    assert.match(customRes.stdout, /would delete: .*wt-custom-target\/target/);

    // Fail-closed target/ find on unreadable subdir (must keep target/, not delete on empty output!)
    if (typeof process.getuid === 'function' && process.getuid() !== 0) {
      const unreadableSub = path.join(wtCustom, 'target', 'no-read');
      fs.mkdirSync(unreadableSub, { recursive: true });
      setTreeAgeDays(path.join(wtCustom, 'target'), 30);
      fs.chmodSync(unreadableSub, 0o000);
      try {
        const tFail = runCleanup(work, ['--apply'], { OMA_CLEANUP_TARGET_DAYS: '2' });
        assert.equal(tFail.status, 0, tFail.stderr);
        assert.match(tFail.stdout, /keep \(find failed\): .*wt-custom-target\/target/);
        assert.equal(fs.existsSync(path.join(wtCustom, 'target')), true);
      } finally {
        fs.chmodSync(unreadableSub, 0o700);
      }
    }

    // Missing base branch (no origin/master and no master) -> exit 1 with actionable stderr
    const noMaster = makeTempDir('oma-cleanup-nomaster-');
    try {
      git(noMaster, ['init', '-q', '--template=', '-b', 'trunk']);
      writeFile(path.join(noMaster, 'a.txt'), 'a');
      git(noMaster, ['add', '.']);
      git(noMaster, ['commit', '-qm', 'init']);
      const r = runCleanup(noMaster, []);
      assert.equal(r.status, 1);
      assert.match(r.stderr, /cannot resolve base branch/);
    } finally {
      cleanupDir(noMaster);
    }

    // Outside git repo & bare repo -> exit 1
    const nonGit = makeTempDir('oma-cleanup-nongit-');
    const bareDir = makeTempDir('oma-cleanup-bare-');
    try {
      assert.equal(runCleanup(nonGit, []).status, 1);
      git(bareDir, ['init', '-q', '--bare', '--template=']);
      assert.equal(runCleanup(bareDir, []).status, 1);
    } finally {
      cleanupDir(nonGit);
      cleanupDir(bareDir);
    }

    // Unreadable / broken symlink .oma-cleanup.keep -> fail closed exit 1
    fs.symlinkSync(path.join(tmp, 'does-not-exist'), path.join(work, '.oma-cleanup.keep'));
    const badKeep = runCleanup(work, []);
    assert.equal(badKeep.status, 1);
    assert.match(badKeep.stderr, /\.oma-cleanup\.keep/);
  } finally {
    cleanupDir(tmp);
  }
});

test('install-cleanup-timer.sh: isolated XDG/HOME + mock systemctl, systemd escaping, linked worktree, branch-independent copy, uninstall, error paths, and POSIX guard', () => {
  const tmp = makeTempDir('oma-cleanup-timer-');
  try {
    // 1. Static POSIX bashism guard on scripts/install-cleanup-timer.sh
    const timerSrc = fs.readFileSync(timerScript, 'utf8');
    const codeLines = timerSrc
      .split('\n')
      .filter((line) => !/^\s*#/.test(line))
      .join('\n');
    const forbidden = [
      { name: '[[ ... ]]', re: /(^|[\s;|&(])\[\[([\s]|$)/m },
      { name: 'local keyword', re: /(^|[\s;|&])local\s+/m },
      { name: 'bash array', re: /\bdeclare\s+-[aA]\b|\bmapfile\b/ },
      { name: '${var//...}', re: /\$\{[^}]*\/\// },
      { name: 'here-string <<<', re: /<<</ },
      { name: 'process substitution <(...)', re: /<\s*\(/ },
      { name: 'printf -v', re: /\bprintf\s+-v\b/ },
      { name: 'echo -e', re: /\becho\s+-e\b/ },
      { name: 'source builtin', re: /(^|[\s;|&])source\s+/m },
      { name: 'awk -v', re: /\bawk\s+-v\b/ },
      { name: 'pipefail option', re: /\bpipefail\b/ },
      { name: "ANSI-C quoting $'...'", re: /(^|[^$])\$'/ },
      { name: '[ ... == ... ]', re: /\[\s+[^\]]*==/ },
    ];
    for (const check of forbidden) {
      assert.equal(check.re.test(codeLines), false, `POSIX guard failed: found ${check.name} in install-cleanup-timer.sh`);
    }

    const stubBin = path.join(tmp, 'stub-bin');
    const sysLog = path.join(tmp, 'systemctl.log');
    fs.mkdirSync(stubBin, { recursive: true });
    const stubPath = path.join(stubBin, 'systemctl');
    fs.writeFileSync(
      stubPath,
      `#!/bin/sh\nprintf '%s\\n' "$*" >> "${sysLog}"\n[ "\${FAKE_SYSTEMCTL_FAIL:-0}" = 1 ] && exit 1\nexit 0\n`,
    );
    fs.chmodSync(stubPath, 0o755);

    const runTimer = (args, extraEnv = {}, cwd = repoRoot) => {
      const env = {
        ...BASE_GIT_ENV,
        PATH: `${stubBin}:${process.env.PATH}`,
        HOME: path.join(tmp, 'home'),
        XDG_CONFIG_HOME: path.join(tmp, 'xdg-config'),
        XDG_DATA_HOME: path.join(tmp, 'xdg-data'),
        ...extraEnv,
      };
      delete env.XDG_RUNTIME_DIR;
      delete env.DBUS_SESSION_BUS_ADDRESS;
      for (const [k, v] of Object.entries(env)) {
        if (v === undefined) delete env[k];
      }
      return spawnSync('sh', [timerScript, ...args], { cwd, env, encoding: 'utf8' });
    };

    // 2. --help & invalid CLI args
    const help = runTimer(['--help']);
    assert.equal(help.status, 0);
    assert.equal(help.stderr, '');
    assert.match(help.stdout, /--uninstall/);
    assert.match(help.stdout, /--apply/);

    const nonGitDir = path.join(tmp, 'not-a-repo');
    fs.mkdirSync(nonGitDir, { recursive: true });
    const bareRepoDir = path.join(tmp, 'bare.git');
    fs.mkdirSync(bareRepoDir, { recursive: true });
    git(bareRepoDir, ['init', '-q', '--bare', '--template=']);

    for (const badArgs of [
      ['--bogus'],
      ['--bogus', '--uninstall'],
      ['-L'],
      [''],
      ['/tmp/a', '/tmp/b'],
      [path.join(tmp, 'does-not-exist')],
      [nonGitDir],
      [bareRepoDir],
    ]) {
      const r = runTimer(badArgs);
      assert.equal(r.status, 2, `expected exit 2 for ${JSON.stringify(badArgs)}`);
      assert.equal(r.stdout, '');
      assert.ok(r.stderr.length > 0);
    }

    // 3. Reject relative XDG paths, control chars / newline, and trailing backslash/space
    assert.equal(runTimer([repoRoot], { XDG_DATA_HOME: 'relative/data' }).status, 2);
    assert.equal(runTimer([repoRoot], { XDG_CONFIG_HOME: 'relative/config' }).status, 2);
    assert.equal(runTimer([repoRoot], { XDG_DATA_HOME: '/tmp/bad\ndata' }).status, 2);

    const nlArg = runTimer(['/tmp/bad\npath']);
    assert.equal(nlArg.status, 2);
    assert.match(nlArg.stderr, /CHECKOUT contains newline or control characters/);
    assert.ok(!nlArg.stderr.includes('\npath'), 'must not echo control chars');

    const trailingBsDir = path.join(tmp, 'trail-bs\\');
    fs.mkdirSync(trailingBsDir, { recursive: true });
    git(trailingBsDir, ['init', '-q', '--template=', '-b', 'master']);
    writeFile(path.join(trailingBsDir, 'a.txt'), 'a');
    git(trailingBsDir, ['add', '.']);
    git(trailingBsDir, ['commit', '-qm', 'init']);
    const trailRes = runTimer([trailingBsDir]);
    assert.equal(trailRes.status, 2);
    assert.match(trailRes.stderr, /cannot end with a backslash or whitespace/);

    // 4. Special characters + CDPATH/GIT_DIR immunity + linked worktree resolution
    const specialRepo = path.join(tmp, 'repo space %s & | \\n dir');
    fs.mkdirSync(specialRepo, { recursive: true });
    git(specialRepo, ['init', '-q', '--template=', '-b', 'master']);
    writeFile(path.join(specialRepo, 'a.txt'), 'a');
    git(specialRepo, ['add', '.']);
    git(specialRepo, ['commit', '-qm', 'init']);
    const linkedWt = path.join(tmp, 'linked-wt');
    git(specialRepo, ['worktree', 'add', '-q', linkedWt, '-b', 'feat/linked', 'master']);

    const specialData = path.join(tmp, 'data space %p $VAR "q" & | \\n dir');
    const specialConfig = path.join(tmp, 'config-special');
    fs.rmSync(sysLog, { force: true });

    // Pass relative linked-wt with CDPATH and poisoned GIT_DIR set!
    const installRes = runTimer(
      ['linked-wt'],
      {
        XDG_CONFIG_HOME: specialConfig,
        XDG_DATA_HOME: specialData,
        CDPATH: '.:/tmp',
        GIT_DIR: '/nonexistent/poison.git',
      },
      tmp,
    );
    assert.equal(installRes.status, 0, installRes.stderr);

    const installedScript = path.join(specialData, 'omadesign', 'oma-cleanup.sh');
    const serviceFile = path.join(specialConfig, 'systemd', 'user', 'oma-cleanup.service');
    const timerFile = path.join(specialConfig, 'systemd', 'user', 'oma-cleanup.timer');
    assert.equal(fs.existsSync(installedScript), true);
    assert.equal(fs.statSync(installedScript).mode & 0o777, 0o755);
    assert.equal(fs.existsSync(serviceFile), true);
    assert.equal(fs.existsSync(timerFile), true);

    const serviceBody = fs.readFileSync(serviceFile, 'utf8');
    const expectedWd = `WorkingDirectory=${specialRepo.replaceAll('%', '%%')}`;
    const expectedExecEscaped = installedScript
      .replaceAll('\\', () => '\\\\')
      .replaceAll('"', () => '\\"')
      .replaceAll('%', () => '%%')
      .replaceAll('$', () => '$$');
    const expectedExec = `ExecStart=/usr/bin/env bash -- "${expectedExecEscaped}" --apply`;
    assert.ok(serviceBody.includes(`${expectedWd}\n`), `WorkingDirectory mismatch:\n${serviceBody}`);
    assert.ok(serviceBody.includes(`${expectedExec}\n`), `ExecStart mismatch:\n${serviceBody}`);

    const calls = fs.readFileSync(sysLog, 'utf8').trim().split('\n');
    assert.deepEqual(calls, [
      '--user daemon-reload',
      '--user enable --now oma-cleanup.timer',
      '--user list-timers oma-cleanup.timer --no-pager',
    ]);

    // End-to-end installed-copy contract: run installed copy from specialRepo even though specialRepo has NO scripts/oma-cleanup.sh!
    const installedRun = spawnSync('bash', ['--', installedScript], {
      cwd: specialRepo,
      env: BASE_GIT_ENV,
      encoding: 'utf8',
    });
    assert.equal(installedRun.status, 0, installedRun.stderr);
    assert.match(installedRun.stdout, /== worktrees merged into master/);

    // Verify with systemd-analyze if installed, using fully isolated temp XDG_RUNTIME_DIR & XDG_DATA_HOME
    const hasSystemdAnalyze = spawnSync('sh', ['-c', 'command -v systemd-analyze'], { encoding: 'utf8' }).status === 0;
    if (hasSystemdAnalyze) {
      const runtimeDir = path.join(tmp, 'runtime');
      fs.mkdirSync(runtimeDir, { mode: 0o700, recursive: true });
      const verifyEnv = {
        ...BASE_GIT_ENV,
        HOME: path.join(tmp, 'home'),
        XDG_CONFIG_HOME: specialConfig,
        XDG_DATA_HOME: specialData,
        XDG_RUNTIME_DIR: runtimeDir,
      };
      delete verifyEnv.DBUS_SESSION_BUS_ADDRESS;
      delete verifyEnv.SYSTEMD_UNIT_PATH;
      const ver = spawnSync('systemd-analyze', ['verify', '--user', '--recursive-errors=no', serviceFile, timerFile], {
        env: verifyEnv,
        encoding: 'utf8',
      });
      assert.equal(ver.status, 0, `systemd-analyze verify failed: ${ver.stderr}`);
    }

    // 5. Fallback when XDG_CONFIG_HOME & XDG_DATA_HOME are unset -> writes under temp HOME
    const fallbackHome = path.join(tmp, 'fallback-home');
    fs.mkdirSync(fallbackHome, { recursive: true });
    const fbInstall = runTimer([specialRepo], {
      HOME: fallbackHome,
      XDG_CONFIG_HOME: undefined,
      XDG_DATA_HOME: undefined,
    });
    assert.equal(fbInstall.status, 0, fbInstall.stderr);
    assert.equal(fs.existsSync(path.join(fallbackHome, '.config', 'systemd', 'user', 'oma-cleanup.service')), true);
    assert.equal(fs.existsSync(path.join(fallbackHome, '.local', 'share', 'omadesign', 'oma-cleanup.sh')), true);

    // 6. systemctl failure propagates non-zero exit
    const failInstall = runTimer([specialRepo], {
      XDG_CONFIG_HOME: specialConfig,
      XDG_DATA_HOME: specialData,
      FAKE_SYSTEMCTL_FAIL: '1',
    });
    assert.notEqual(failInstall.status, 0, 'systemctl failure during install must fail');

    // 7. --uninstall in both arg orders + idempotency
    fs.rmSync(sysLog, { force: true });
    const un1 = runTimer([specialRepo, '--uninstall'], {
      XDG_CONFIG_HOME: specialConfig,
      XDG_DATA_HOME: specialData,
    });
    assert.equal(un1.status, 0, un1.stderr);
    assert.equal(fs.existsSync(installedScript), false);
    assert.equal(fs.existsSync(serviceFile), false);
    assert.equal(fs.existsSync(timerFile), false);
    assert.deepEqual(fs.readFileSync(sysLog, 'utf8').trim().split('\n'), [
      '--user disable --now oma-cleanup.timer',
      '--user daemon-reload',
    ]);

    const un2 = runTimer(['--uninstall'], {
      XDG_CONFIG_HOME: specialConfig,
      XDG_DATA_HOME: specialData,
    });
    assert.equal(un2.status, 0, un2.stderr);
  } finally {
    cleanupDir(tmp);
  }
});
