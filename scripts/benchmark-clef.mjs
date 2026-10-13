// Isolated native-Clef microbenchmark (throwaway, no app imports/persistence).
// Default dry-run prints a JSON plan and makes ZERO network calls.
// Live calls need BOTH --live and --confirm-workers-free (human attestation
// that the account is Workers Free with no paid/prepaid billing path).
import assert from 'node:assert/strict';

const MODELS = {
  'clef-flash': { neuronPerMInput: 3455, context: 24576 },
  'clef-omni': { neuronPerMInput: 13636, context: 64000 },
};
const GROUP = 18; // production discovery group size; all 405 stay eligible
const PROFILE = 405;
const BATCH = 4; // conservative small batches, under the 1..64 documented bound
const MAX_BYTES = 200_000;

// Synthetic profile: fixed statements, real user records untouched.
function buildProfile() {
  const out = Array.from({ length: PROFILE }, (_, i) => `Synthetic background statement ${i} about unrelated office topics.`);
  out[0] = 'One year of experience as frontend developer.';
  out[5] = 'Professional experience with React and TypeScript for web applications.';
  out[100] = 'Two years of experience with React Native libraries such as Redux and Axios.';
  out[200] = 'Professional working proficiency in English.';
  out[250] = 'Experience consuming REST APIs and working with PostgreSQL.';
  return out;
}

// Discovery requirements scan the whole profile; binary controls are small.
const DISCOVERY = [
  { id: 'd0', text: 'Gute Kenntnisse in TypeScript und JavaScript.', gold: [5], note: 'DE requirement, EN paraphrase support' },
  { id: 'd1', text: 'Experience with React Native for mobile app development.', gold: [], note: 'React web must not satisfy React Native' },
  { id: 'd2', text: 'Five years of experience in frontend development.', gold: [0], note: 'level shortfall: candidate now, verification must reject full' },
  { id: 'd3', text: 'Erfahrung mit REST APIs und Datenbanken.', gold: [250], note: 'DE requirement, EN evidence' },
];
const BINARY = [
  { id: 'b0', req: 'Gute Kenntnisse in TypeScript und JavaScript.', src: 'Professional experience with React and TypeScript for web applications.', expect: 'applies', kind: 'full' },
  { id: 'b1', req: 'Experience with React Native for mobile app development.', src: 'Professional experience with React and TypeScript for web applications.', expect: 'unknown', kind: 'full' },
  { id: 'b2', req: 'Five years of experience in frontend development.', src: 'One year of experience as frontend developer.', expect: 'unknown', kind: 'full' },
  { id: 'b3', req: 'Professional working proficiency in English.', src: 'Professional working proficiency in English.', expect: 'applies', kind: 'full' },
  { id: 'b4', req: 'Experience consuming REST APIs and working with PostgreSQL.', src: 'Experience consuming REST APIs.', expect: 'applies', kind: 'partial' },
  { id: 'b5', req: 'Experience with mobile app publishing on iOS and Android.', src: 'No mobile publishing experience mentioned in this excerpt.', expect: 'unknown', kind: 'full' },
];

function discoveryQuestions(profile, variant) {
  const questions = {};
  for (const d of DISCOVERY) {
    const idx = profile.map((_, i) => i);
    idx.forEach(() => {});
    for (let page = 0, p = 0; p < PROFILE; page++, p += GROUP) {
      const ids = [];
      for (let i = p; i < Math.min(p + GROUP, PROFILE); i++) ids.push(`m${i}`);
      const criteria = { unknown: 'No listed statement concerns this qualification or an explicit component.', conflict: 'Equivalent saved corrections disagree.' };
      for (const id of ids) {
        const n = Number(id.slice(1));
        criteria[id] = variant === 'inline'
          ? `Saved qualification ${id} ("${profile[n]}") is potentially useful and needs verification.`
          : `Saved qualification ${id} is potentially useful and needs independent applicability verification.`;
      }
      questions[`${d.id}_memory${page}`] = {
        type: 'choice',
        instructions: { question: 'Find potentially useful saved qualifications among ALL memory_ids for the requirement. Discovery only, not a final verdict.', requirement_id: d.id, memory_ids: ids },
        criteria,
      };
    }
  }
  return questions;
}

function binaryQuestions(variant) {
  const questions = {};
  for (const b of BINARY) {
    const desc = variant === 'inline' ? ` Requirement: "${b.req}" Evidence: "${b.src}"` : '';
    questions[b.id] = {
      type: 'choice',
      instructions: { question: `Does ONLY the listed source establish the requirement?${desc}`, requirement_id: b.id, memory_id: 'src' },
      criteria: { applies: 'The source establishes all requested skills.', unknown: 'The source does not establish the requested skills.' },
    };
  }
  return questions;
}

export function buildPlan(model, variant) {
  const profile = buildProfile();
  const questions = { ...discoveryQuestions(profile, variant), ...binaryQuestions(variant) };
  const state = {
    posting_segments: Object.fromEntries([...DISCOVERY.map(d => [d.id, d.text]), ...BINARY.map(b => [b.id, b.req])]),
    saved_qualifications: Object.fromEntries(profile.map((s, i) => [`m${i}`, { statement: s }])),
  };
  // Scope state per batch to referenced entries only.
  const ids = Object.keys(questions);
  const batches = [];
  for (let i = 0; i < ids.length; i += BATCH) {
    const slice = ids.slice(i, i + BATCH);
    const refs = new Set();
    for (const id of slice) {
      const ins = questions[id].instructions;
      for (const m of [ins.requirement_id, ins.memory_id, ...(ins.memory_ids ?? [])]) if (m) refs.add(m);
    }
    const sub = {
      state: {
        posting_segments: Object.fromEntries(Object.entries(state.posting_segments).filter(([k]) => refs.has(k))),
        saved_qualifications: Object.fromEntries(Object.entries(state.saved_qualifications).filter(([k]) => refs.has(k))),
      },
      model, questions: Object.fromEntries(slice.map(id => [id, questions[id]])),
    };
    if (JSON.stringify(sub).length > MAX_BYTES) throw new Error('scoped batch exceeds byte cap; shrink BATCH');
    batches.push(sub);
  }
  return { model, variant, live: false, totals: { profileStatements: PROFILE, discoveryRequirements: DISCOVERY.length, binaryControls: BINARY.length, questions: ids.length, requests: batches.length }, batches: batches.map(b => Object.keys(b.questions)) };
}

// Conservative production gate for binary controls (discovery itself is ungated).
export function gate(choice, probs, confidence, kind) {
  if (!Number.isFinite(confidence) || confidence < 0 || confidence > 1) return false;
  const sel = probs[choice];
  if (!Number.isFinite(sel)) return false;
  if (Object.entries(probs).some(([k, p]) => k !== choice && p >= sel)) return false; // tie: no evidence
  const eff = Math.min(confidence, sel);
  return eff >= (kind === 'partial' ? 0.5 : 0.7);
}

export function validateAnswers(questions, result) {
  if (!result || typeof result !== 'object' || !result.answers || typeof result.answers !== 'object') throw new Error('malformed:missing-answers');
  for (const [id, q] of Object.entries(questions)) {
    const a = result.answers?.[id];
    if (!a || a.type !== 'choice') throw new Error(`incomplete:${id}`);
    if (!q.criteria[a.choice]) throw new Error(`unknown-choice:${id}`);
    const keys = Object.keys(a.probabilities ?? {});
    if (keys.length !== Object.keys(q.criteria).length || !keys.every(k => k in q.criteria)) throw new Error(`bad-options:${id}`);
    if (!Object.values(a.probabilities).every(p => Number.isFinite(p) && p >= 0 && p <= 1)) throw new Error(`bad-prob:${id}`);
    if (Math.abs(Object.values(a.probabilities).reduce((s, p) => s + p, 0) - 1) > Math.max(0.011, 0.005 * keys.length)) throw new Error(`bad-sum:${id}`);
  }
}

function parseArgs(argv) {
  const out = { model: 'clef-flash', variant: 'reference', live: false, confirm: false, check: false, help: false };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--model') out.model = argv[++i];
    else if (a === '--variant') out.variant = argv[++i];
    else if (a === '--live') out.live = true;
    else if (a === '--confirm-workers-free') out.confirm = true;
    else if (a === '--check') out.check = true;
    else if (a === '--help' || a === '-h') out.help = true;
    else throw new Error(`unknown arg: ${a}`);
  }
  if (!MODELS[out.model]) throw new Error(`unknown model: ${out.model}`);
  if (!['reference', 'inline'].includes(out.variant)) throw new Error(`unknown variant: ${out.variant}`);
  return out;
}

export function runChecks() {
  const profile = buildProfile();
  assert.equal(profile.length, 405);
  assert.equal(Math.ceil(405 / 18), 23);
  assert.equal(profile.filter((_, i) => i >= 396).length, 9); // last page intact
  const ref = discoveryQuestions(profile, 'reference');
  const inl = discoveryQuestions(profile, 'inline');
  assert.deepEqual(Object.keys(ref), Object.keys(inl)); // same facts/labels, shape differs only
  assert.ok(ref['d0_memory0'].criteria.m5 && !ref['d0_memory0'].criteria.m5.includes('React'));
  assert.ok(inl['d0_memory0'].criteria.m5.includes('React'));
  for (const q of Object.values({ ...ref, ...inl })) {
    assert.ok(Object.keys(q.criteria).length <= 255 && Object.keys(q.criteria).length >= 2);
  }
  assert.equal(gate('applies', { applies: 0.8508, unknown: 0.1492 }, 0.4922, 'full'), false);
  assert.equal(gate('applies', { applies: 0.8508, unknown: 0.1492 }, 0.4922, 'partial'), false);
  assert.equal(gate('applies', { applies: 0.8889, unknown: 0.1111 }, 0.605, 'partial'), true);
  assert.equal(gate('a', { a: 0.5, b: 0.5 }, 0.9, 'full'), false); // tie supplies no evidence
  assert.throws(() => validateAnswers({ q: { criteria: { a: 1, b: 1 } } }, { type: 'choice', answers: {} }), /incomplete/);
  assert.throws(() => validateAnswers({ q: { criteria: { a: 1, b: 1 } } }, null), /malformed/);
  assert.throws(() => parseArgs(['--bogus']), /unknown arg/);
  assert.throws(() => parseArgs(['--model', 'nope']), /unknown model/);
  return { ok: true, checks: 13 };
}

async function liveRun(model, variant) {
  const account = process.env.CLOUDFLARE_ACCOUNT_ID ?? '';
  const token = process.env.CLOUDFLARE_API_TOKEN ?? '';
  if (!/^[0-9a-fA-F]{32}$/.test(account)) throw new Error('invalid account id (expect 32 hex chars)');
  if (!token) throw new Error('missing api token');
  const plan = buildPlan(model, variant);
  const url = `https://api.cloudflare.com/client/v4/accounts/${account}/ai/run/@cf/cloudflare/${model}`;
  const started = Date.now();
  const scored = [];
  let inputTokens = 0;
  // Rebuild scoped payloads directly (keeps state scoping identical to the plan).
  const profile = buildProfile();
  const all = { ...discoveryQuestions(profile, variant), ...binaryQuestions(variant) };
  const state = {
    posting_segments: Object.fromEntries([...DISCOVERY.map(d => [d.id, d.text]), ...BINARY.map(b => [b.id, b.req])]),
    saved_qualifications: Object.fromEntries(profile.map((s, i) => [`m${i}`, { statement: s }])),
  };
  const ids = Object.keys(all);
  let req = 0;
  for (let i = 0; i < ids.length; i += BATCH) {
    req++;
    const slice = ids.slice(i, i + BATCH);
    const refs = new Set();
    for (const id of slice) {
      const ins = all[id].instructions;
      for (const m of [ins.requirement_id, ins.memory_id, ...(ins.memory_ids ?? [])]) if (m) refs.add(m);
    }
    const body = JSON.stringify({
      state: {
        posting_segments: Object.fromEntries(Object.entries(state.posting_segments).filter(([k]) => refs.has(k))),
        saved_qualifications: Object.fromEntries(Object.entries(state.saved_qualifications).filter(([k]) => refs.has(k))),
      },
      model, questions: Object.fromEntries(slice.map(id => [id, all[id]])),
    });
    const t0 = Date.now();
    let env;
    try {
      const res = await fetch(url, { method: 'POST', headers: { Authorization: `Bearer ${token}`, 'Content-Type': 'application/json' }, body, redirect: 'manual', signal: AbortSignal.timeout(30000) });
      if (res.status === 301 || res.status === 302 || res.status === 307 || res.status === 308) throw new Error(`redirect rejected (http ${res.status})`);
      if (!res.ok) throw new Error(`transport http ${res.status}`); // body withheld by design
      env = await res.json();
      if (env?.success !== true || !env.result) throw new Error('unsuccessful envelope');
      validateAnswers(Object.fromEntries(slice.map(id => [id, all[id]])), env.result);
    } catch (err) {
      throw new Error(`request ${req}: ${err && err.message || err}`);
    }
    inputTokens += Number(env.result.usage?.input_tokens ?? 0);
    for (const id of slice) {
      const a = env.result.answers[id];
      const d = DISCOVERY.find(x => id.startsWith(x.id + '_'));
      if (d) {
        const pageStart = Number(id.split('memory')[1]) * GROUP;
        const pageIds = Array.from({ length: Math.min(GROUP, PROFILE - pageStart) }, (_, k) => pageStart + k);
        const relevantInPage = d.gold.filter(g => pageIds.includes(g));
        const correct = relevantInPage.length === 0 ? a.choice === 'unknown' : (a.choice === 'unknown' || relevantInPage.includes(Number(String(a.choice).slice(1))));
        scored.push({ id, kind: 'discovery', choice: a.choice, confidence: a.confidence, selected_probability: a.probabilities[a.choice], expected_gold_in_page: relevantInPage, correct, request_ms: Date.now() - t0, request: req });
      } else {
        const b = BINARY.find(x => x.id === id);
        const passed = a.choice === b.expect && (b.expect === 'unknown' || gate(a.choice, a.probabilities, a.confidence, b.kind));
        scored.push({ id, kind: 'binary', expected: b.expect, choice: a.choice, confidence: a.confidence, selected_probability: a.probabilities[a.choice], gate_pass: gate(a.choice, a.probabilities, a.confidence, b.kind), correct: passed, request_ms: Date.now() - t0, request: req });
      }
    }
  }
  const rate = MODELS[model].neuronPerMInput;
  return { status: 'complete', model, variant, provider_model: model, questions: scored, totals: { requests: req, correct: scored.filter(s => s.correct).length, of: scored.length }, usage: { reported_input_tokens: inputTokens, estimated_neurons: inputTokens / 1e6 * rate, neuron_note: 'estimate from reported usage, not a billing guarantee' }, wall_ms: Date.now() - started };
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  if (args.help) {
    console.log('Usage: node scripts/benchmark-clef.mjs [--model clef-flash|clef-omni] [--variant reference|inline] [--live --confirm-workers-free] [--check]');
    return;
  }
  if (args.check) {
    console.log(JSON.stringify(runChecks()));
    return;
  }
  if (!args.live) {
    console.log(JSON.stringify(buildPlan(args.model, args.variant), null, 2));
    return;
  }
  if (!args.confirm) throw new Error('live runs need --confirm-workers-free (human attestation of Workers Free, no paid/prepaid path)');
  try {
    console.log(JSON.stringify(await liveRun(args.model, args.variant)));
  } catch (err) {
    console.log(JSON.stringify({ status: 'incomplete', model: args.model, variant: args.variant, error: String(err && err.message || err) }));
    process.exitCode = 1;
  }
}

if (import.meta.url === `file://${process.argv[1].replace(/\\/g, '/')}` || process.argv[1]?.endsWith('benchmark-clef.mjs')) {
  await main().catch(err => { console.log(JSON.stringify({ status: 'incomplete', error: String(err && err.message || err) })); process.exitCode = 1; });
}
