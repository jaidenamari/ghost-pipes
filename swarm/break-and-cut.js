export const meta = {
  name: 'cannon-break-and-cut',
  description: 'Universal two-barrel audit: Squad A (3x cross-vendor bug refutation) + Squad B (2x cross-vendor dead-code, wrapper-slop, and test-theater guillotine)'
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

const dir = args.dir
const scope = args.scope || 'Audit the listed targets inside this repository.'
const domainLaws = args.domainLaws || 'Standard production safety, state invariants, concurrency, and resource hygiene.'
const targets = args.targets || []
const maxBugs = args.maxBugs || 10
const maxCuts = args.maxCuts || 10
const finderMaxUsd = args.finderMaxUsd || 0.90
const refuterMaxUsd = args.refuterMaxUsd || 0.45
const monorepo = Boolean(args.monorepo)
const engineFor = (idx) =>
  (monorepo || idx % 2 === 1)
    ? { engine: 'omp' }
    : { engine: 'agy', model: 'gemini-4-neon-high' }

phase('Find (Break + Cut)')

const breakThunks = targets.map((t, idx) => () => {
  const engineOpts = engineFor(idx)
  return agent(
    `Repository: ${dir}\n` +
    `Scope: ${scope}\n` +
    `Target slice you own: ${t}\n` +
    `Domain invariants: ${domainLaws}\n\n` +
    `Hunt ONLY high or medium severity correctness, state, concurrency, numerical/DSP, real-time, or security bugs in your target slice. ` +
    `Read surrounding callers and types before claiming a bug. Ignore style nits and minor naming opinions. ` +
    `Return at most 5 concrete defects, each with exact file, line, severity, a one-sentence falsifiable claim, and the concrete input/sequence trigger that hits it. Return an empty list if none exist.`,
    {
      ...engineOpts,
      label: `break: ${t.slice(0, 42)}`,
      phase: 'Find (Break + Cut)',
      profile: 'read',
      cwd: dir,
      maxUsd: finderMaxUsd,
      timeoutMs: 360000,
      schema: BUGS_SCHEMA
    }
  )
})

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

const seenBugs = new Set()
const candidateBugs = rawBreaks
  .filter(Boolean)
  .flatMap(r => r.bugs || [])
  .filter(b => {
    const key = `${b.file}:${Math.round(b.line / 5)}`
    if (seenBugs.has(key)) return false
    seenBugs.add(key)
    return true
  })
  .sort((a, b) => (a.severity === 'high' ? 0 : 1) - (b.severity === 'high' ? 0 : 1))
  .slice(0, maxBugs)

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

const SKEPTIC_ENGINES = monorepo
  ? [{ engine: 'omp' }, { engine: 'omp' }, { engine: 'omp' }]
  : [
      { engine: 'agy', model: 'gemini-4-neon-high' },
      { engine: 'omp' },
      { engine: 'agy', model: 'gemini-4-neon-high' }
    ]

const bugVerdictThunks = candidateBugs.map(b => async () => {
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
})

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

const judged = await parallel([...bugVerdictThunks, ...cutVerdictThunks])
const judgedBugs = judged.slice(0, candidateBugs.length).filter(Boolean)
const judgedCuts = judged.slice(candidateBugs.length).filter(Boolean)

const bugs = judgedBugs.filter(b => b.upheld >= 2)
const refutedBugs = judgedBugs.filter(b => b.votes - b.upheld >= 2)
const cuts = judgedCuts.filter(c => c.votes >= 2 && c.upheld === c.votes)
const refutedCuts = judgedCuts.filter(c => c.upheld < c.votes)
const unverified = [
  ...judgedBugs.filter(b => b.upheld < 2 && b.votes - b.upheld < 2),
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
