// Runs the providers of extensions/ as Pr00fview does, over stand-ins that repeat what Vitest and
// TLA-ts were recorded saying. Nothing is installed: `node --test ci/test-extensions.mjs`.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { after, test } from 'node:test'
import { fileURLToPath } from 'node:url'

const repository = dirname(dirname(fileURLToPath(import.meta.url)))
const fixtures = join(repository, 'crates/adapters/tests/fixtures/typescript-t0')
const captured = (name) => readFileSync(join(fixtures, 'captured', name), 'utf8')
const workspace = join(realpathSync(mkdtempSync(join(tmpdir(), 'pr00fview-extensions-'))), 'a project ñ')
after(() => rmSync(dirname(workspace), { recursive: true, force: true }))

function write(path, text) {
  const full = join(workspace, path)
  mkdirSync(dirname(full), { recursive: true })
  writeFileSync(full, text)
  return full
}

function ask(id, request) {
  const provider = join(repository, 'extensions', id, 'provider.mjs')
  const input = JSON.stringify({ protocol: 1, root: '', ...request })
  // The Node provider starts its own test runner, which would skip a recursive run.
  const env = { ...process.env }
  delete env.NODE_TEST_CONTEXT
  return JSON.parse(execFileSync(process.execPath, [provider], { cwd: workspace, input, env }))
}
const list = (id, path, text) => ask(id, { method: 'discover', file: path, files: [{ path, text }] })
const run = (id, file, tests) => ask(id, { method: 'run', file, tests })
const statuses = ({ results }) => Object.fromEntries(results.map((one) => [one.key, one.status]))

write('package.json', '{"devDependencies":{"vitest":"*"}}')
write('other/package.json', '{}')

test('Node: a passing escaped name cannot credit another declaration', () => {
  const file = 'escaped.test.mjs'
  const text = [
    "import { test } from 'node:test'",
    String.raw`test('\x41', () => { throw new Error('first failed') })`,
    String.raw`test('\\x41', () => {})`,
  ].join('\n')
  write(file, text)
  const { declarations } = list('node-test', file, text)
  const keys = declarations.map((one) => one.key)
  assert.deepEqual(declarations.map((one) => one.line), [2, 3])
  const answer = run('node-test', file, keys)
  assert.deepEqual(statuses(answer), { A: 'failed', '\\x41': 'passed' })
  assert.deepEqual(keys, ['A', '\\x41'])
})

// ---- Vitest ----

const testFile = write('src/a.test.ts', '')
write('node_modules/vitest/package.json', '{"bin":{"vitest":"./vitest.mjs"}}')
/** A Vitest that leaves `report` and says `said`. */
function vitest(report, code, said = '') {
  write(
    'node_modules/vitest/vitest.mjs',
    `import { writeFileSync } from 'node:fs'
     const output = process.argv.find((a) => a.startsWith('--outputFile.json=')).slice(18)
     writeFileSync(output, ${JSON.stringify(JSON.stringify(report))})
     console.log(${JSON.stringify(said)})
     process.exit(${code})`,
  )
}
function report(tests, over = {}) {
  const count = (status) => tests.filter((one) => one.status === status).length
  return {
    success: !count('failed'),
    numTotalTests: tests.length,
    numPassedTests: count('passed'),
    numFailedTests: count('failed'),
    numPendingTests: count('skipped'),
    numTodoTests: count('todo'),
    testResults: [
      { name: testFile, status: count('failed') ? 'failed' : 'passed', message: '', assertionResults: tests },
    ],
    ...over,
  }
}
const one = (title, status, ...ancestorTitles) => ({
  title,
  status,
  ancestorTitles,
  failureMessages: status === 'failed' ? [`${title} broke`] : [],
})

test('Vitest: literal names are listed with their suites, and the rest is said', () => {
  const text = `import { describe, it } from 'vitest'
// it('commented', () => {})
describe('outer', () => {
  it('first', () => { if (a) { b('it(') } })
  describe.skip("inner", () => { test.only(\`second\`, () => {}) })
})
it('last', () => {})
it(name, () => {})
for (const n of [1]) { it('looped', () => {}) }
it.each([1])('each %s', () => {})
it('after', () => {})
`
  const { declarations, warnings } = list('vitest-run', 'src/a.test.ts', text)
  assert.deepEqual(
    declarations.map(({ key, line }) => [key, line]),
    [['outer > first', 4], ['outer > inner > second', 5], ['last', 7], ['after', 11]],
  )
  assert.match(warnings.join(), /line 8, 9, 10/)
})

test('Vitest: a suite keeps its name when it is given options', () => {
  const text = `describe('outer', { concurrent: true, retry: { count: 2 } }, () => {
  it('first', () => {})
  describe('inner', /* why */ { timeout: 9 }, function () { it('second', () => {}) })
})
describe('late', () => { it('third', () => {}) }, { timeout: 9 })
it('first', { timeout: 9 }, () => {})`
  const { declarations, warnings } = list('vitest-run', 'src/a.test.ts', text)
  assert.deepEqual(
    declarations.map(({ key }) => key),
    ['outer > first', 'outer > inner > second', 'late > third', 'first'],
  )
  assert.deepEqual(warnings, [])
})

test('Vitest: quotes in markup and in regular expressions do not hide what follows', () => {
  const text = `const box = <T,>(value: T) => ({ value })
describe('outer', () => {
  it('text', () => { render(<p title='a "b'>Don't <br/> say "it {ok ? <b>it's</b> : '}'}</p>) })
  it('fragment', () => { render(<><Menu.Item on={() => <i>{'{'}</i>} /> isn't</>) })
  it('regex', () => { expect(/["'\`(/]\\//.test(half / 2)).toBe(1 / 2) })
  it('returned', () => { return /it's {/.test('') }) // don't {
})
it('after', () => { expect(a < b).toBe(size<string>('x')) })`
  const { declarations, warnings } = list('vitest-run', 'src/a.test.tsx', text)
  assert.deepEqual(
    declarations.map(({ key }) => key),
    ['outer > text', 'outer > fragment', 'outer > regex', 'outer > returned', 'after'],
  )
  assert.deepEqual(warnings, [])
})

test('Vitest: a file that does not close what it opens is said', () => {
  const { declarations, warnings } = list('vitest-run', 'src/a.test.ts', "describe('a', () => { it('b', () => {})")
  assert.equal(declarations.length, 1)
  assert.match(warnings.join(), /src\/a\.test\.ts: .*not closed/)
  const nested = "it('a', () => {" + '<A>{'.repeat(60)
  assert.match(list('vitest-run', 'src/a.test.tsx', nested).warnings.join(), /not closed/)
})

test('Vitest: a test that passes when tried again passes, and says how it failed before', () => {
  const again = { ...one('flaky', 'passed'), failureMessages: ['Error: first try'] }
  vitest(report([again, one('steady', 'passed')]), 0)
  const answer = run('vitest-run', 'src/a.test.ts', ['flaky', 'steady'])
  assert.deepEqual(statuses(answer), { flaky: 'passed', steady: 'passed' })
  assert.match(answer.warnings.join(), /flaky: passed after failing: Error: first try/)
})

test('On Windows the wrappers never take Node from the folder of the project', () => {
  for (const id of ['vitest-run', 'tla-ts-run']) {
    const lines = readFileSync(join(repository, 'extensions', id, 'provider.cmd'), 'utf8').split(/\r?\n/)
    const safe = lines.indexOf('@set NoDefaultCurrentDirectoryInExePath=1')
    assert.ok(safe >= 0 && safe < lines.findIndex((line) => line.startsWith('@node ')), id)
  }
})

test('Vitest: a package that does not use it is left out', () => {
  const { declarations, warnings } = list('vitest-run', 'other/b.test.ts', "it('b', () => {})")
  assert.deepEqual(declarations, [])
  assert.equal(warnings.length, 1)
})

test('Vitest: each test gets how it ended', () => {
  const all = [one('a', 'passed', 's'), one('b', 'failed'), one('c', 'skipped'), one('d', 'todo')]
  vitest(report(all), 1)
  const answer = run('vitest-run', 'src/a.test.ts', ['s > a', 'b', 'c', 'd', 'gone'])
  assert.deepEqual(statuses(answer), { 's > a': 'passed', b: 'failed', c: 'skipped', d: 'pending' })
  assert.equal(answer.results.find(({ key }) => key === 'b').detail, 'b broke')
  assert.equal(answer.failed, true)
})

test('Vitest: a recorded report of the real one is understood', () => {
  const real = JSON.parse(captured('vitest-run-partial-one-file.json'))
  assert.equal(real.testResults.length, 1)
  real.testResults[0].name = testFile
  const keys = real.testResults[0].assertionResults.map((t) => [...t.ancestorTitles, t.title].join(' > '))
  vitest(real, real.success ? 0 : 1)
  const answer = run('vitest-run', 'src/a.test.ts', keys)
  assert.equal(answer.error, undefined)
  assert.equal(answer.results.length, new Set(keys).size)
})

test('Vitest: nothing passes when an error happened outside the tests', () => {
  // As recorded: the report says success and only the exit tells.
  vitest(report([one('a', 'passed')]), 1, 'Unhandled Errors')
  const answer = run('vitest-run', 'src/a.test.ts', ['a'])
  assert.deepEqual([answer.results, answer.failed], [[], true])
  assert.match(answer.warnings.join(), /Unhandled Errors/)
  // Beside a failed test only the text tells.
  vitest(report([one('a', 'passed'), one('b', 'failed')]), 1, '     Errors  1 error')
  assert.deepEqual(statuses(run('vitest-run', 'src/a.test.ts', ['a', 'b'])), { b: 'failed' })
})

test('Vitest: a repeated name gets no result and an unlisted failure is said', () => {
  vitest(report([one('a', 'passed'), one('a', 'failed'), one('z', 'failed')]), 1)
  const answer = run('vitest-run', 'src/a.test.ts', ['a'])
  assert.deepEqual([answer.results, answer.failed], [[], true])
  assert.match(answer.warnings.join('\n'), /a broke[^]*z broke/)
})

test('Vitest: a report that contradicts itself is no evidence', () => {
  const good = [one('a', 'passed')]
  const failedFile = report(good)
  failedFile.testResults[0].status = 'failed'
  const cases = [
    [failedFile, 0],
    [report(good, { numPassedTests: 2 }), 0],
    [report(good, { testResults: [] }), 0],
    [report([one('a', 'failed')]), 0],
    [report(good), 3],
    [report([{ ...one('a', 'skipped'), failureMessages: ['x'] }]), 0],
    [report([{ ...one('a', 'failed'), failureMessages: [] }]), 1],
  ]
  for (const [value, code] of cases) {
    vitest(value, code)
    const answer = run('vitest-run', 'src/a.test.ts', ['a'])
    assert.ok(answer.error && !answer.results, JSON.stringify(answer))
  }
})

test('Vitest: a file whose name another one continues is refused', () => {
  write('twins/a.test.ts', '')
  write('twins/a.test.tsx', '')
  vitest(report([one('a', 'passed')]), 0)
  assert.match(run('vitest-run', 'twins/a.test.ts', ['a']).error, /a\.test\.tsx/)
})

// ---- TLA-ts ----

write('src/m.tla.ts', '')
write('node_modules/tla-ts/package.json', '{"name":"tla-ts","bin":{"tla":"./cli.js"},"main":"./index.js"}')
/** A TLA-ts that says `said`, and takes `invariants` from any model. */
function tla(said, code, invariants, edit = false) {
  write(
    'node_modules/tla-ts/cli.js',
    `if (!process.argv.includes('-noGenerateSpecTE')) process.exit(9)
     if (${edit}) require('node:fs').appendFileSync(process.argv.at(-1), '// edited')
     process.stdout.write(${JSON.stringify(said)}); process.exitCode = ${code}`,
  )
  const config = invariants?.map((name) => `INVARIANT ${name}`).join('\n')
  write(
    'node_modules/tla-ts/index.js',
    config === undefined
      ? 'exports.compile = () => { throw new Error("no") }'
      : `exports.compile = async () => ({ config: ${JSON.stringify(`SPECIFICATION Spec\n${config}\n`)} })`,
  )
}

test('TLA-ts: exported functions without parameters that say true or false are listed', () => {
  const text = `let n = 0
export const inc = () => { n += 1 }
export const low = () => n < 3
export const long = (): boolean => n >= 0 &&
  n < 9
export function block() { return n !== 4 }
export const next = () => n + 1
export const above = (x: number) => n > x
`
  const { declarations } = list('tla-ts-run', 'src/m.tla.ts', text)
  assert.deepEqual(
    declarations.map(({ label, line }) => [label, line]),
    [['low · n < 3', 3], ['long · n >= 0 && n < 9', 4], ['block · n !== 4', 6]],
  )
})

test('TLA-ts: a complete check passes only the invariants it says it checked', () => {
  tla(captured('tla-pass.txt'), 0, ['small', 'unlisted'])
  const answer = run('tla-ts-run', 'src/m.tla.ts', ['small', 'ignored'])
  assert.deepEqual(statuses(answer), { small: 'passed' })
  assert.match(answer.warnings.join(), /unlisted/)
  tla(captured('tla-pass.txt'), 0, undefined)
  assert.deepEqual(run('tla-ts-run', 'src/m.tla.ts', ['small']).results, [])
})

test('TLA-ts: the violated invariant fails with its steps and the others have no result', () => {
  const said = captured('tla-invariant-violated.txt')
  const name = said.match(/Invariant (\S+) is violated/)[1]
  tla(said, 12, [name, 'other'])
  const answer = run('tla-ts-run', 'src/m.tla.ts', [name, 'other'])
  assert.deepEqual(statuses(answer), { [name]: 'failed' })
  assert.match(answer.results[0].detail, /State 2/)
  assert.equal(answer.failed, true)
})

test('TLA-ts: a violation before an edit is diagnostic only', () => {
  const said = captured('tla-invariant-violated.txt')
  const name = said.match(/Invariant (\S+) is violated/)[1]
  const file = 'src/edited.tla.ts'
  write(file, `export const ${name} = () => false\n`)
  tla(said, 12, [name], true)
  const answer = run('tla-ts-run', file, [name])
  assert.deepEqual(answer.results, [])
  assert.equal(answer.failed, true)
  assert.match(answer.warnings.join(), /model changed/)
  assert.match(answer.warnings.join(), /State 2/)
})

test('TLA-ts: what is not a complete check passes nothing', () => {
  const pass = captured('tla-pass.txt')
  const cases = [
    [captured('tla-inconclusive.txt'), 75],
    [captured('tla-tool-error.txt'), 255],
    [pass, 12],
    [captured('tla-invariant-violated.txt'), 0],
    [pass.replace(' 0 states left', ' 2 states left'), 0],
    [pass.split('\n').slice(0, 6).join('\n'), 0],
    ['', 0],
  ]
  for (const [said, code] of cases) {
    tla(said, code, ['small'])
    const answer = run('tla-ts-run', 'src/m.tla.ts', ['small'])
    assert.deepEqual(answer.results, [], `exit ${code}: ${said.slice(0, 200)}`)
    assert.ok(answer.warnings.length > 0)
  }
})
