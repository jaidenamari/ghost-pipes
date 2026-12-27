---
name: ui-validate
description: Validate changed web UI through isolated headless --mute-audio browsers: responsive layout, theme/contrast/overflow measurements, keyboard use, real state transitions, failure recovery, and evidence-bounded review without touching a human's browser.
---

# UI Validation

Treat a screen as an interface to a state machine, not a screenshot to approve. Establish what a person is trying to accomplish, what they believe each action does, and what actually persists. Prefer a short, representative journey with discriminating failure cases over an exhaustive tour.

## 1. Establish the test boundary

Record the revision, running frontend/backend versions, URL, role, fixture, and affected promise. A live-reloading frontend and an unrestarted backend may serve different revisions. Use a disposable fixture or explicit claim handoff; never replace real setup with injected application state.

Choose the smallest useful matrix:

- **Viewport:** desktop `1920x1080` (plus `1280x900` or mobile `390x844` when responsive layout or breakpoints changed). Start a fresh page at the intended size, and also resize when responsive transitions changed.
- **Theme, contrast, and overflow:** measure computed foreground/background contrast, horizontal overflow (`document.documentElement.scrollWidth <= window.innerWidth`), clipped text, and active light/dark theme tokens at target viewports.
- **Role:** separate authenticated roles into separate browser contexts, never merely separate tabs.
- **State:** normal completion, the changed refusal, and empty/loading/failed-read states. **Unknown is not empty**, signed out, closed, or successfully saved.
- **Input method:** pointer and keyboard (`Tab`/`Shift-Tab`, `Enter`/`Space`, `Escape`). Add touch emulation when touch behavior matters.
- **Engine:** Chromium first; add WebKit or Firefox only when acceptance criteria or compatibility risks require them. Never relabel Chromium evidence as Safari evidence.

## 2. Keep the human's browser out of it

Never attach to, read, or launch the human's live browser profile, default user-data directory, visible tab, relay, or existing debug port. Automated validation must never launch installed GUI desktop browsers (`/Applications/Google Chrome.app`, `/Applications/Firefox.app`, system Chrome/Edge).

**Mandatory launch invariants:**
1. Always pass **`--mute-audio`** on every headless Chromium/Playwright launch so background audio never plays on the host.
2. Always use a **disposable `--user-data-dir`** (or fresh ephemeral Playwright context) that is cleaned up after the owned process exits.
3. **macOS direct Chrome / Chromium rule (prevents TCC Apple Music / Photos popups):** whenever invoking Google Chrome or Chromium directly (`--headless=new`, `--dump-dom`, CDP, etc.), **always** pass:
   ```
   --mute-audio --no-first-run --no-default-browser-check --disable-extensions --disable-component-extensions-with-background-pages --disable-sync --user-data-dir=<fresh_mktemp_dir>
   ```
   and delete `<fresh_mktemp_dir>` on exit. Launching Chrome without an isolated `--user-data-dir` and `--disable-extensions` loads the default profile's media-gallery helpers and triggers blocking macOS `tccd` Apple Music / Photos permission popups. Playwright's `launch()` already creates a fresh temporary profile by default; **never** point `launchPersistentContext()` at `~/Library/Application Support/Google/Chrome` (or any default browser profile).
4. Discover the installed headless binary dynamically—never hardcode stale build numbers or machine-specific user paths.

### Dynamic Playwright / headless-shell discovery

Resolve an existing `playwright`/`playwright-core` package and its installed headless shell (or Playwright-managed Chromium) from cache without silently installing new dependencies:

```sh
node <<'NODE'
const { execFileSync } = require('node:child_process');
const { existsSync, mkdtempSync, readdirSync, rmSync } = require('node:fs');
const { homedir, tmpdir } = require('node:os');
const { join } = require('node:path');

function findHeadlessShell() {
  if (process.env.HEADLESS_SHELL && existsSync(process.env.HEADLESS_SHELL)) {
    return process.env.HEADLESS_SHELL;
  }
  const roots = [
    process.env.PLAYWRIGHT_BROWSERS_PATH,
    join(homedir(), 'Library', 'Caches', 'ms-playwright'),
    join(homedir(), '.cache', 'ms-playwright'),
  ].filter(Boolean);
  for (const root of roots) {
    if (!existsSync(root)) continue;
    const dirs = readdirSync(root)
      .filter(d => d.startsWith('chromium_headless_shell-'))
      .sort()
      .reverse();
    for (const dir of dirs) {
      for (const sub of [
        'chrome-headless-shell-mac-arm64/chrome-headless-shell',
        'chrome-headless-shell-mac-x64/chrome-headless-shell',
        'chrome-headless-shell-linux64/chrome-headless-shell',
        'chrome-linux/headless_shell',
      ]) {
        const candidate = join(root, dir, sub);
        if (existsSync(candidate)) return candidate;
      }
    }
  }
  return undefined;
}

(async () => {
  const pw = require(process.env.PW_PACKAGE || 'playwright-core');
  const executablePath = findHeadlessShell();
  const evidence = mkdtempSync(join(tmpdir(), 'ui-validate-'));
  const browser = await pw.chromium.launch({
    executablePath,
    headless: true,
    args: ['--mute-audio'],
  });
  const contexts = [];
  try {
    const context = await browser.newContext({ viewport: { width: 1920, height: 1080 } });
    contexts.push(context);
    const page = await context.newPage();
    await page.goto(process.env.TARGET_URL || 'data:text/html,<h1>Ready</h1>', { waitUntil: 'networkidle' });
    const metrics = await page.evaluate(() => {
      const root = document.documentElement;
      const body = document.body;
      const cs = getComputedStyle(body);
      return {
        overflowX: root.scrollWidth > window.innerWidth,
        scrollWidth: root.scrollWidth,
        innerWidth: window.innerWidth,
        colorScheme: cs.colorScheme,
        color: cs.color,
        backgroundColor: cs.backgroundColor,
      };
    });
    const shot = join(evidence, 'desktop-1920x1080.png');
    await page.screenshot({ path: shot, fullPage: false });
    console.log({ engine: browser.version(), executablePath, metrics, shot });
  } finally {
    await Promise.allSettled(contexts.map(c => c.close()));
    await browser.close();
  }
})().catch(err => { console.error(err); process.exitCode = 1; });
NODE
```

If an external CDP adapter is used, verify the spawned process's executable, `--headless`, `--mute-audio`, PID/parent, and disposable `--user-data-dir` via `ps` before navigating. Never kill browsers by process name; terminate only verified owned PIDs after graceful close fails.

## 3. Walk the actual interactive user flow

- Navigate using visible labels and semantic roles as a user would. Check that primary actions are visible, wording matches effect, and outcomes are not hidden off-screen or transient.
- Inspect **both** screenshots and computed DOM measurements: truncation, horizontal overflow, wrapping, dialog scroll, theme contrast, hidden controls, and visible focus rings. An accessibility tree alone is not visual proof.
- Exercise keyboard navigation (`Tab`/`Shift-Tab`, `Enter`/`Space`, `Escape`), verifying focus order, dialog focus trap/return, error association, and non-color cues.
- For changed writes, follow the action through network response, visible DOM update, and full page reload/readback. Verify untouched sibling fields remain untouched. For async forms, check the specific race that could falsify the contract (delayed save vs. newer edit, failed write after optimistic UI, refetch mid-edit).
- Wait on observable UI/network conditions, never fixed `waitForTimeout` or `sleep` polls.
- Classify every failure before acting: product defect, test-driver assumption, stale build, fixture interference, unavailable service, or unproven. Never weaken an assertion to match a bug.

## 4. Evidence and stopping

Keep a compact receipt (in the PR/issue or handoff, not comments in application code):
- Exact revision, running stack, engine/OS, viewports (`1920x1080` + mobile if relevant), theme/contrast/overflow metrics, roles, and fixture state.
- Action -> expected user-visible result -> observed result, labeling real vs. intercepted vs. not-run checks separately.
- Stop once the changed promise has proportionate proof; close all owned contexts, verify the browser process exited, and remove disposable fixtures/scaffolding.
