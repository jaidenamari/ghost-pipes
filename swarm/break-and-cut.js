export const meta = {
  name: 'cannon-break-and-cut',
  description: 'Three-mode adversarial review. self: 3x cross-vendor bug refutation + 2x Subtractive Scalpel. peer: bug-only barrel + plain teammate-voice draft. claims: 3x cross-vendor verification of inbound review comments.'
}

const BUGS_SCHEMA = {
  type: 'object',
  required: ['bugs'],
  properties: {
    bugs: {
      type: 'array',
      items: {
        type: 'object',
        required: ['file', 'line', 'severity', 'claim', 'trigger'],
        properties: {
          file: { type: 'string' },
          line: { type: 'integer' },
          severity: { type: 'string', enum: ['high', 'medium'] },
          claim: { type: 'string' },
          trigger: { type: 'string' }
        }
      }
    }
  }
}

const CUTS_SCHEMA = {
  type: 'object',
  required: ['cuts', 'missingLaws'],
  properties: {
    cuts: {
      type: 'array',
      items: {
        type: 'object',
        required: ['file', 'line', 'kind', 'estLinesRemovable', 'target', 'whySlop'],
        properties: {
          file: { type: 'string' },
          line: { type: 'integer' },
          kind: { type: 'string', enum: ['dead_code', 'wrapper_slop', 'test_theater', 'duplication'] },
          estLinesRemovable: { type: 'integer' },
          target: { type: 'string' },
          whySlop: { type: 'string' }
        }
      }
    },
    missingLaws: {
      type: 'array',
      items: {
        type: 'object',
        required: ['law', 'where', 'catches'],
        properties: {
          law: { type: 'string' },
          where: { type: 'string' },
          catches: { type: 'string' }
        }
      }
    }
  }
}

const VERDICT_SCHEMA = {
  type: 'object',
  required: ['refuted', 'reason'],
  properties: {
    refuted: { type: 'boolean' },
    reason: { type: 'string' }
  }
}

const CLAIM_VERDICT_SCHEMA = {
  type: 'object',
  required: ['refuted', 'severity', 'reason', 'fixHint'],
  properties: {
    refuted: { type: 'boolean' },
    severity: { type: 'string', enum: ['high', 'medium', 'low', 'none'] },
    reason: { type: 'string' },
    fixHint: { type: 'string' }
  }
}

const DRAFT_SCHEMA = {
  type: 'object',
  required: ['reviewBody', 'comments'],
  properties: {
    reviewBody: { type: 'string' },
    comments: {
      type: 'array',
      items: {
        type: 'object',
        required: ['path', 'line', 'severity', 'body'],
        properties: {
          path: { type: 'string' },
          line: { type: 'integer', minimum: 1 },
          severity: { type: 'string', enum: ['high', 'medium'] },
          body: { type: 'string' }
        }
      }
    }
  }
}

const mode = args.mode || 'self'
const dir = args.dir
const scope = args.scope || 'Audit the listed targets inside this repository.'
const domainLaws = args.domainLaws || 'Standard production safety, state invariants, concurrency, and resource hygiene.'
const targets = args.targets || []
const base = args.base || (mode === 'peer' ? 'origin/main' : '')
const maxBugs = args.maxBugs || 10
const maxCuts = args.maxCuts || 10
const finderMaxUsd = args.finderMaxUsd || 0.90
const refuterMaxUsd = args.refuterMaxUsd || 0.45
const writerMaxUsd = args.writerMaxUsd || 0.60
const monorepo = Boolean(args.monorepo)
const engineFor = (idx) =>
  (monorepo || idx % 2 === 1)
    ? { engine: 'omp' }
    : { engine: 'agy', model: 'gemini-4-neon-high' }

const SKEPTIC_ENGINES = monorepo
  ? [{ engine: 'omp' }, { engine: 'omp' }, { engine: 'omp' }]
  : [
      { engine: 'agy', model: 'gemini-4-neon-high' },
      { engine: 'omp' },
      { engine: 'agy', model: 'gemini-4-neon-high' }
    ]

// ---- Shared bug barrel (self + peer) ---------------------------------------------------

const findBugs = (t, idx, phaseName, diffNote) => () =>
  agent(
    `Repository: ${dir}\n` +
    `Scope: ${scope}\n` +
    `Target slice you own: ${t}\n` +
    diffNote +
    `Domain invariants: ${domainLaws}\n\n` +
    `Hunt ONLY high or medium severity correctness, state, concurrency, numerical/DSP, real-time, or security bugs in your target slice. ` +
    `Read surrounding callers and types before claiming a bug. Ignore style nits and minor naming opinions. ` +
    `Return at most 5 concrete defects, each with exact file, line, severity, a one-sentence falsifiable claim, and the concrete input/sequence trigger that hits it. Return an empty list if none exist.`,
    {
      ...engineFor(idx),
      label: `break: ${t.slice(0, 42)}`,
      phase: phaseName,
      profile: 'read',
      cwd: dir,
      maxUsd: finderMaxUsd,
      timeoutMs: 360000,
      schema: BUGS_SCHEMA
    }
  )

const rankBugs = (rawBreaks) => {
  const seen = new Set()
  return rawBreaks
    .filter(Boolean)
    .flatMap(r => r.bugs || [])
    .filter(b => {
      const key = `${b.file}:${Math.round(b.line / 5)}`
      if (seen.has(key)) return false
      seen.add(key)
      return true
    })
    .sort((a, b) => (a.severity === 'high' ? 0 : 1) - (b.severity === 'high' ? 0 : 1))
    .slice(0, maxBugs)
}

const refuteBug = (b) => async () => {
  const votes = (await parallel([0, 1, 2].map(i => () =>
    agent(
      `Someone claims a ${b.severity} bug at ${b.file}:${b.line} in ${dir}:\n` +
      `Claim: "${b.claim}"\nTrigger: "${b.trigger}"\n\n` +
      `Read the actual code and callers in ${dir} and try to prove this claim is WRONG, unreachable, or harmless. ` +
      `If the code does not clearly confirm a real bug under that trigger, answer refuted: true.`,
      {
        ...SKEPTIC_ENGINES[i],
        label: `refute-bug ${b.file.split('/').pop()}:${b.line} #${i + 1}`,
        phase: 'Refute (Cross-Vendor)',
        profile: 'read',
        cwd: dir,
        maxUsd: refuterMaxUsd,
        timeoutMs: 240000,
        schema: VERDICT_SCHEMA
      }
    )
  ))).filter(Boolean)
  const upheld = votes.filter(v => !v.refuted).length
  return { ...b, votes: votes.length, upheld, reasons: votes.map(v => v.reason) }
}

const isUpheld = (x) => x.upheld >= 2
const isRefuted = (x) => x.votes - x.upheld >= 2
const isTied = (x) => !isUpheld(x) && !isRefuted(x)

// ---- Teammate voice: deterministic port of the draft-review stager's compiled prose rules ----

const MAX_PROSE_CHARS = 450
const MAX_SPAN_CHARS = 32
const BLOCK_MARKDOWN_RE = /^(?:#|>|[-*+•](?:\s|$)|\d+[.)](?:\s|$)|(?:-+|=+)$)/
const SEVERITY_PREFIX_RE = /^[\W_]*(?:nit(?:pick)?|bug|(?:non-)?blocking|blocker|severity|suggestion|issue|critical|high|medium|low|major|minor|p[0-3])[\s*_]*(?:\([^)]*\)\s*)?[:\])]/i
const LINE_CITATION_RE = /\b(?:on|at)\s+lines?\s+\d+/i
const FILE_CITATION_RE = /\b[\w./-]+\.[A-Za-z]\w*:\d+/
const CLICHE_BODY_PATTERNS = [
  'awesome job on', 'awesome work on', 'great job on', 'great work on', 'nice job on', 'nice work on',
  'good job on', 'good work on', 'fantastic job on', 'fantastic work on', 'excellent job on', 'excellent work on',
  '## pull request overview', '### pull request overview', '## summary of changes', '### summary of changes',
  'overall, this pr', 'overall, this pull request', 'overall this pr', 'this pull request introduces',
  'this pr introduces', 'thank you for submitting this', 'thanks for submitting this'
]

const charLen = (s) => [...s].length
const tickRun = (s) => s.match(/^`*/)[0].length
const hasEmDash = (s) => s.includes('\u2014') || s.split(/\s+/).includes('--')

// GFM fences: only unindented ```suggestion blocks survive; returns prose ranges or an error.
const splitSuggestions = (body) => {
  const prose = []
  let open = null
  let proseStart = 0
  let pos = 0
  for (const line of body.match(/[^\n]*\n|[^\n]+$/g) || []) {
    const lineStart = pos
    pos += line.length
    const text = line.trimStart()
    const indent = line.slice(0, line.length - text.length)
    const canFence = indent.length <= 3 && /^ *$/.test(indent)
    const ticks = tickRun(text)
    const info = text.slice(ticks).trim()
    if (open) {
      if (canFence && ticks >= open && info === '') {
        proseStart = pos
        open = null
      }
      continue
    }
    if (ticks < 3 && !text.startsWith('~~~')) continue
    if (ticks < 3 || info !== 'suggestion' || !canFence) {
      return { error: `fenced code block "${text.trim().slice(0, 40)}" is not a \`\`\`suggestion block` }
    }
    if (proseStart < lineStart) prose.push([proseStart, lineStart])
    open = ticks
  }
  if (open) return { error: 'unclosed ```suggestion block' }
  if (proseStart < body.length) prose.push([proseStart, body.length])
  return { prose }
}

const inlineSpans = (prose) => {
  const spans = []
  let rest = prose
  for (let at = rest.indexOf('`'); at >= 0; at = rest.indexOf('`')) {
    rest = rest.slice(at)
    const ticks = tickRun(rest)
    const inner = rest.slice(ticks)
    let close = 0
    for (;;) {
      const next = inner.indexOf('`', close)
      if (next < 0) return null
      const run = tickRun(inner.slice(next))
      if (run === ticks) { close = next; break }
      close = next + run
    }
    spans.push(inner.slice(0, close))
    rest = inner.slice(close + ticks)
  }
  return spans
}

const inlineVoiceErrors = (body) => {
  const split = splitSuggestions(body)
  if (split.error) return [split.error]
  const errors = []
  const spans = []
  let proseChars = 0
  for (const [start, end] of split.prose) {
    const prose = body.slice(start, end)
    for (const line of prose.split('\n').map(l => l.trim()).filter(Boolean)) {
      const label = line.match(SEVERITY_PREFIX_RE)
      if (label) errors.push(`starts with review label "${label[0]}"`)
      if (BLOCK_MARKDOWN_RE.test(line)) errors.push(`markdown list, heading, or quote: "${line.slice(0, 40)}"`)
    }
    if (prose.includes('**')) errors.push('uses ** bold')
    if (hasEmDash(prose)) errors.push('uses an em dash (or " -- ")')
    const cite = prose.match(LINE_CITATION_RE) || prose.match(FILE_CITATION_RE)
    if (cite) errors.push(`cites a line number ("${cite[0]}"); the comment is already anchored`)
    const found = inlineSpans(prose)
    if (!found) errors.push('unclosed backtick')
    else spans.push(...found)
    proseChars += charLen(prose.trim())
  }
  if (spans.length > 1) errors.push(`${spans.length} inline backtick spans (max 1)`)
  if (spans.length === 1 && (charLen(spans[0]) > MAX_SPAN_CHARS || /\s/.test(spans[0]))) {
    errors.push(`backtick span "${spans[0].slice(0, 60)}" is not one short identifier`)
  }
  if (proseChars > MAX_PROSE_CHARS) errors.push(`prose is ${proseChars} characters (max ${MAX_PROSE_CHARS})`)
  return errors
}

const topLevelVoiceErrors = (body) => {
  if (!body.trim()) return []
  const normalized = body.split(/\s+/).filter(Boolean).join(' ').toLowerCase()
  const errors = CLICHE_BODY_PATTERNS.filter(p => normalized.includes(p)).map(p => `AI boilerplate "${p}"`)
  if (hasEmDash(body)) errors.push('uses an em dash (or " -- ")')
  return errors
}

const stripEmDashes = (s) => s.replace(/\s*\u2014\s*/g, ', ').replace(/\s+--(?=\s|$)/g, ',')

// Keep whole sentences up to the prose budget; a single run-on sentence is left for the warning.
const trimToBudget = (s) => {
  let kept = ''
  for (const sentence of s.trim().match(/[^.!?]+[.!?]+(?:\s+|$)|[^.!?]+$/g) || []) {
    if (charLen(kept + sentence.trimEnd()) > MAX_PROSE_CHARS) break
    kept += sentence
  }
  return kept.trimEnd() || s
}

// Repairs only touch prose ranges, never ```suggestion code (SQL comments and CLI flags keep their dashes).
const polishInline = (body, where, warnings) => {
  const split = splitSuggestions(body)
  let out = body
  if (!split.error) {
    for (const [start, end] of [...split.prose].reverse()) {
      const prose = out.slice(start, end)
      const fixed = stripEmDashes(prose)
      if (fixed !== prose) {
        warnings.push({ where, issue: 'replaced em dash with a comma' })
        out = out.slice(0, start) + fixed + out.slice(end)
      }
    }
    const fixedSplit = splitSuggestions(out)
    const proseChars = fixedSplit.prose.reduce((n, [s, e]) => n + charLen(out.slice(s, e).trim()), 0)
    if (proseChars > MAX_PROSE_CHARS && fixedSplit.prose.length === 1 && fixedSplit.prose[0][0] === 0 && fixedSplit.prose[0][1] === out.length) {
      const trimmed = trimToBudget(out)
      if (trimmed !== out) {
        warnings.push({ where, issue: `trimmed prose spill from ${proseChars} to ${charLen(trimmed)} characters` })
        out = trimmed
      }
    }
  }
  for (const issue of inlineVoiceErrors(out)) warnings.push({ where, issue })
  return out
}

const polishTopLevel = (body, warnings) => {
  const out = stripEmDashes(body)
  if (out !== body) warnings.push({ where: 'reviewBody', issue: 'replaced em dash with a comma' })
  for (const issue of topLevelVoiceErrors(out)) warnings.push({ where: 'reviewBody', issue })
  return out
}

// ---- Tail 3: claims (defend our PR against inbound review comments) --------------------

if (mode === 'claims') {
  const claims = args.claims || []
  const history = base
    ? `Compare ${base}...HEAD (git diff, git log -p) to tell what this PR changed from what already existed.`
    : 'Use git log -p and git blame on HEAD to tell what this PR changed from what already existed.'
  const SEVERITY_RANK = { high: 3, medium: 2, low: 1, none: 0 }

  phase('Verify Claims (Cross-Vendor)')

  const judged = (await parallel(claims.map(c => async () => {
    const votes = (await parallel([0, 1, 2].map(i => () =>
      agent(
        `Repository: ${dir}\n` +
        `Scope: ${scope}\n` +
        `Domain invariants: ${domainLaws}\n` +
        `History: ${history}\n\n` +
        `Reviewer ${c.author} commented on our PR at ${c.file}:${c.line} (thread ${c.id}):\n"""\n${c.body}\n"""\n\n` +
        `List every factual premise this comment depends on: what the code does, which callers reach it, what a type or SQL migration permits, and what changed versus base. ` +
        `Check each premise against the real code, types, migrations, and git history in ${dir}; trust neither the reviewer's paraphrase nor the PR description. ` +
        `Answer refuted: true only with concrete evidence that a load-bearing premise is false, the path is unreachable, or the behavior predates this PR unchanged. ` +
        `If the premises hold, answer refuted: false with the severity of the real defect, or severity 'none' when it is a valid preference with no behavioral consequence. ` +
        `reason: the decisive evidence in at most two factual sentences (file, symbol, or commit). fixHint: the smallest correct fix when upheld, otherwise ''.`,
        {
          ...SKEPTIC_ENGINES[i],
          label: `verify-claim ${c.id} #${i + 1}`,
          phase: 'Verify Claims (Cross-Vendor)',
          profile: 'read',
          cwd: dir,
          maxUsd: refuterMaxUsd,
          timeoutMs: 240000,
          schema: CLAIM_VERDICT_SCHEMA
        }
      )
    ))).filter(Boolean)
    const upholding = votes.filter(v => !v.refuted)
    const severity = upholding.reduce((s, v) => (SEVERITY_RANK[v.severity] > SEVERITY_RANK[s] ? v.severity : s), 'none')
    return {
      ...c,
      bot: /copilot|\[bot\]$|-bot$/i.test(c.author || ''),
      votes: votes.length,
      upheld: upholding.length,
      severity,
      reasons: votes.map(v => v.reason),
      fixHints: upholding.map(v => v.fixHint).filter(Boolean)
    }
  }))).filter(Boolean)

  const upheldClaims = judged.filter(isUpheld)
  const refutedClaims = judged.filter(isRefuted)
  const unverifiedClaims = judged.filter(isTied)
  log(`Claims: ${upheldClaims.length} upheld, ${refutedClaims.length} refuted, ${unverifiedClaims.length} unverified`)

  return {
    mode: 'claims',
    summary: {
      claims: claims.length,
      upheldClaims: upheldClaims.length,
      refutedClaims: refutedClaims.length,
      unverifiedClaims: unverifiedClaims.length
    },
    upheldClaims,
    refutedClaims,
    unverifiedClaims
  }
}

// ---- Tail 2: peer (bug-only review of a teammate's PR, drafted in plain voice) ---------

if (mode === 'peer') {
  const diffNote = `Diff under review: git diff ${base}...HEAD for this slice. Report only defects this diff introduces or exposes; pre-existing debt and style are out of scope.\n`

  phase('Find (Peer Bugs)')

  const rawBreaks = await parallel(targets.map((t, idx) => findBugs(t, idx, 'Find (Peer Bugs)', diffNote)))
  const failedTargets = targets.filter((_, i) => !rawBreaks[i])
  const candidateBugs = rankBugs(rawBreaks)
  log(`Candidates: ${candidateBugs.length} bugs`)

  phase('Refute (Cross-Vendor)')

  const judgedBugs = (await parallel(candidateBugs.map(refuteBug))).filter(Boolean)
  const bugs = judgedBugs.filter(isUpheld)
  const refutedBugs = judgedBugs.filter(isRefuted)
  const unverified = judgedBugs.filter(isTied)
  const summary = {
    upheldBugs: bugs.length,
    refutedBugs: refutedBugs.length,
    unverifiedBugs: unverified.length,
    failedTargets: failedTargets.length
  }
  log(`Upheld: ${bugs.length} bugs`)

  if (bugs.length === 0) {
    return { mode: 'peer', summary, verdict: 'APPROVE', reviewBody: '', comments: [], stagePayload: null, bugs: [], refutedBugs, unverified, failedTargets, voiceWarnings: [] }
  }

  phase('Draft (Plain Teammate Voice)')

  // parallel() turns a writer crash into null, so a failed draft still returns the upheld bugs.
  const [draft] = await parallel([() => agent(
    `Repository: ${dir}\n` +
    `You are drafting a teammate's PR review. The diff is git diff ${base}...HEAD.\n` +
    (args.voiceNote ? `Voice note from the reviewer: ${args.voiceNote}\n` : '') +
    `\nThese bugs survived 3x cross-vendor refutation:\n${JSON.stringify(bugs.map(({ file, line, severity, claim, trigger, reasons }) => ({ file, line, severity, claim, trigger, reasons })), null, 2)}\n\n` +
    `Write one inline comment per bug with path = the bug's file and line = a right-side line of the diff on or next to the defect, plus severity copied from the bug. Every comment body must:\n` +
    `- read as 1-3 plain conversational sentences from a teammate: what breaks, under what input, and the fix direction, in at most 420 characters of prose;\n` +
    `- carry no review label or severity word up front (nit:, Bug:, High:, [Blocking], Severity, Issue:), no bold, headings, block quotes, bullet lists, or numbered lists;\n` +
    `- use no em dash and no " -- "; use a comma or a period instead;\n` +
    `- hold at most one inline backtick pair, wrapping one short identifier (32 characters max, no spaces);\n` +
    `- contain no fenced code except an optional unindented \`\`\`suggestion block holding the exact replacement for the anchored line;\n` +
    `- never cite a line number or file:line ("on line 42", "store.ts:42"); the comment is already anchored, so say "here" or "this".\n` +
    `reviewBody: "" or one or two specific casual sentences. Never open with praise ("Great work on", "Nice job on"), never write "Overall, this PR", "This PR introduces", "Summary of changes" or overview headers, and never thank them for submitting. Same em-dash ban. ` +
    `Verify each anchor and claim against the code before writing; drop any bug you cannot confirm.`,
    {
      engine: 'omp',
      label: 'draft: teammate review',
      phase: 'Draft (Plain Teammate Voice)',
      profile: 'read',
      cwd: dir,
      maxUsd: writerMaxUsd,
      timeoutMs: 300000,
      schema: DRAFT_SCHEMA
    }
  )])

  const voiceWarnings = []
  if (!draft) voiceWarnings.push({ where: 'draft', issue: 'writer returned nothing; draft comments from bugs by hand' })
  const reviewBody = polishTopLevel((draft && draft.reviewBody) || '', voiceWarnings)
  const comments = ((draft && draft.comments) || []).map(c => {
    const where = `${c.path}:${c.line}`
    if (!bugs.some(b => b.file === c.path)) voiceWarnings.push({ where, issue: 'anchored on a file with no upheld bug' })
    return { ...c, body: polishInline(c.body, where, voiceWarnings) }
  })
  log(`Draft: ${comments.length} comments, ${voiceWarnings.length} voice warnings`)

  return {
    mode: 'peer',
    summary,
    verdict: 'COMMENT',
    reviewBody,
    comments,
    stagePayload: { body: reviewBody, comments: comments.map(({ path, line, body }) => ({ path, line, body })) },
    bugs,
    refutedBugs,
    unverified,
    failedTargets,
    voiceWarnings
  }
}

if (mode !== 'self') throw new Error(`unknown mode "${mode}" (expected self, peer, or claims)`)

// ---- Tail 1: self (Break-It + Subtractive Scalpel on our own branch) -------------------

phase('Find (Break + Cut)')

const breakThunks = targets.map((t, idx) => findBugs(t, idx, 'Find (Break + Cut)', ''))

const cutThunks = targets.map((t, idx) => () => {
  const engineOpts = engineFor(idx + 1)
  return agent(
    `Repository: ${dir}\n` +
    `Scope: ${scope}\n` +
    `Target slice you own: ${t}\n` +
    `Domain invariants: ${domainLaws}\n\n` +
    `You are the Subtractive Scalpel & Test-Theater Assassin. Inspect your target slice (and check callers across the workspace) for:\n` +
    `1. dead_code: orphaned prototypes, unused modules/binaries/helpers, or superseded scaffolding left in the repo.\n` +
    `2. wrapper_slop: shallow pass-through classes, single-caller helper wrappers, or local test DSLs that rename existing primitives.\n` +
    `3. test_theater: builder-written tests that assert arbitrary magic-number heuristics tuned to the current implementation, echo struct shapes, or test mocks instead of real invariants.\n` +
    `4. duplication: redundant branches or duplicate unit+integration tests covering the exact same pure logic.\n\n` +
    `Return at most 5 highest-mass cuts (sorted by estLinesRemovable descending) that can be deleted or collapsed without losing real product behavior, PLUS up to 3 missingLaws (compact property/equivalence invariants that would catch real bugs better than existing example tests).`,
    {
      ...engineOpts,
      label: `cut: ${t.slice(0, 44)}`,
      phase: 'Find (Break + Cut)',
      profile: 'read',
      cwd: dir,
      maxUsd: finderMaxUsd,
      timeoutMs: 360000,
      schema: CUTS_SCHEMA
    }
  )
})

const allFound = await parallel([...breakThunks, ...cutThunks])
const rawBreaks = allFound.slice(0, targets.length)
const rawCuts = allFound.slice(targets.length)

const failedTargets = targets.filter((_, i) => !rawBreaks[i] && !rawCuts[i])

const candidateBugs = rankBugs(rawBreaks)

const seenCuts = new Set()
const candidateCuts = rawCuts
  .filter(Boolean)
  .flatMap(r => r.cuts || [])
  .filter(c => {
    const key = `${c.file}:${c.kind}:${c.target.slice(0, 24)}`
    if (seenCuts.has(key)) return false
    seenCuts.add(key)
    return true
  })
  .sort((a, b) => (b.estLinesRemovable || 0) - (a.estLinesRemovable || 0))
  .slice(0, maxCuts)

const missingLaws = rawCuts
  .filter(Boolean)
  .flatMap(r => r.missingLaws || [])

log(`Candidates: ${candidateBugs.length} bugs, ${candidateCuts.length} cuts, ${missingLaws.length} missing laws`)

phase('Refute (Cross-Vendor)')

const cutVerdictThunks = candidateCuts.map(c => async () => {
  const votes = (await parallel([0, 1].map(i => () =>
    agent(
      `Scope: ${scope}\n` +
      `Someone proposes cutting or consolidating ${c.kind} (~${c.estLinesRemovable} lines) at ${c.file}:${c.line} (${c.target}) in ${dir}:\n` +
      `Why slop: "${c.whySlop}"\n\n` +
      `Search ${dir} and try to defend keeping this code in its current shape! Assume any co-location or consolidation updates importers cleanly (so "other files import this symbol" is NOT a valid defense of a single-type micro-file or pass-through wrapper). ` +
      `Only answer refuted: true if deleting, inlining, co-locating, or moving it to its proper slice would break real shipped behavior or lose unique bug-catching coverage that compact invariant laws cannot provide. Otherwise answer refuted: false.`,
      {
        ...SKEPTIC_ENGINES[i],
        label: `refute-cut ${c.file.split('/').pop()}:${c.line} #${i + 1}`,
        phase: 'Refute (Cross-Vendor)',
        profile: 'read',
        cwd: dir,
        maxUsd: refuterMaxUsd,
        timeoutMs: 240000,
        schema: VERDICT_SCHEMA
      }
    )
  ))).filter(Boolean)
  const upheld = votes.filter(v => !v.refuted).length
  return { ...c, votes: votes.length, upheld, reasons: votes.map(v => v.reason) }
})

const judged = await parallel([...candidateBugs.map(refuteBug), ...cutVerdictThunks])
const judgedBugs = judged.slice(0, candidateBugs.length).filter(Boolean)
const judgedCuts = judged.slice(candidateBugs.length).filter(Boolean)

const bugs = judgedBugs.filter(isUpheld)
const refutedBugs = judgedBugs.filter(isRefuted)
const cuts = judgedCuts.filter(c => c.votes >= 2 && c.upheld === c.votes)
const refutedCuts = judgedCuts.filter(c => c.upheld < c.votes)
const unverified = [
  ...judgedBugs.filter(isTied),
  ...judgedCuts.filter(c => c.votes < 2)
]

const totalLinesConvicted = cuts.reduce((acc, c) => acc + (c.estLinesRemovable || 0), 0)
log(`Upheld: ${bugs.length} bugs, ${cuts.length} cuts (~${totalLinesConvicted} removable lines)`)

return {
  summary: {
    upheldBugs: bugs.length,
    refutedBugs: refutedBugs.length,
    upheldCuts: cuts.length,
    refutedCuts: refutedCuts.length,
    estLinesRemovable: totalLinesConvicted,
    missingLawsCount: missingLaws.length
  },
  bugs,
  cuts,
  missingLaws,
  refutedBugs,
  refutedCuts,
  unverified,
  failedTargets
}
