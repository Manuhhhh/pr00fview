#!/usr/bin/env node
// Pr00fview provider, protocol 1: lists the Vitest cases written with a literal name, and runs
// them with the Vitest of the project. Listing reads text and starts nothing.
import { spawnSync } from 'node:child_process'
import { existsSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { basename, dirname, join, relative } from 'node:path'
import { stripVTControlCharacters } from 'node:util'

const workspace = realpathSync(process.cwd())
const SEPARATOR = ' > '
const CONFIG = /^(vite|vitest)\.(config|workspace)\.[cm]?[jt]s$/

/** `folder` and those above it, up to the workspace. */
function* upwards(folder) {
  for (;; folder = dirname(folder)) {
    yield folder
    if (folder === workspace || folder === dirname(folder)) return
  }
}

const readJson = (path) => {
  try {
    return JSON.parse(readFileSync(path, 'utf8'))
  } catch {
    return undefined
  }
}

/** The package of a file, when it uses Vitest: a dependency on it, or a configuration of it. */
function packageOf(file) {
  for (const folder of upwards(dirname(file))) {
    let configs = []
    try {
      configs = readdirSync(folder).filter((name) => CONFIG.test(name))
    } catch {
      // A folder that cannot be read has no signal.
    }
    if (!configs.length && !existsSync(join(folder, 'package.json'))) continue
    const manifest = readJson(join(folder, 'package.json'))
    const sections = ['dependencies', 'devDependencies', 'peerDependencies']
    const uses =
      sections.some((section) => manifest?.[section]?.vitest !== undefined) ||
      configs.some(
        (name) =>
          name.startsWith('vitest.') || readFileSync(join(folder, name), 'utf8').includes('test:'),
      )
    return uses ? folder : undefined
  }
}

// ---- Listing ----

const isName = (c) => c !== undefined && /[\w$\u0080-\uffff]/.test(c)

function skipSpace(text, at) {
  while (/\s/.test(text[at] ?? '')) at += 1
  return at
}

/** Past the closing quote; one that is not closed ends with its line. */
function skipString(text, at) {
  const quote = text[at]
  for (at += 1; at < text.length; at += 1) {
    if (text[at] === '\\') at += 1
    else if (text[at] === quote) return at + 1
    else if (text[at] === '\n') return at
  }
  return text.length
}

function skipTemplate(text, at) {
  for (at += 1; at < text.length; at += 1) {
    if (text[at] === '\\') at += 1
    else if (text[at] === '`') return at + 1
    else if (text[at] === '$' && text[at + 1] === '{') at = skipPair(text, at + 1, '{', '}') - 1
  }
  return text.length
}

/** Past the `close` that ends the `open` at `at`. */
function skipPair(text, at, open, close) {
  let depth = 0
  while (at < text.length) {
    const c = text[at]
    if (c === "'" || c === '"') at = skipString(text, at)
    else if (c === '`') at = skipTemplate(text, at)
    else {
      at += 1
      if (c === open) depth += 1
      if (c === close && (depth -= 1) === 0) return at
    }
  }
  return text.length
}

/** The text of the literal at `at`, when the argument is only that and has no `${}`. */
function literal(text, at) {
  const quote = text[at]
  if (!['"', "'", '`'].includes(quote)) return undefined
  let value = ''
  for (at += 1; at < text.length && text[at] !== quote; at += 1) {
    if (text[at] === '\n' && quote !== '`') return undefined
    if (quote === '`' && text[at] === '$' && text[at + 1] === '{') return undefined
    if (text[at] === '\\') {
      at += 1
      // Other escapes say a character that is not the one written.
      if (!['"', "'", '`', '\\', '$'].includes(text[at])) return undefined
    }
    value += text[at]
  }
  return [',', ')'].includes(text[skipSpace(text, at + 1)]) ? value : undefined
}

/** The name given to `describe`, `it` or `test`, whose word ends at `at`; nothing if not a call. */
function callAt(text, at) {
  let each = false
  while (text[at] === '.') {
    const start = (at += 1)
    while (isName(text[at])) at += 1
    const member = text.slice(start, at)
    if (member === 'extend') return undefined
    if (['each', 'for'].includes(member)) each = true
    if (['each', 'for', 'skipIf', 'runIf'].includes(member)) {
      if (text[at] === '`') at = skipTemplate(text, at)
      else if (text[at] === '(') at = skipPair(text, at, '(', ')')
      else return undefined
    }
  }
  const open = skipSpace(text, at)
  if (text[open] !== '(') return undefined
  return { open, title: each ? undefined : literal(text, skipSpace(text, open + 1)) }
}

/** The cases with a literal name, and the lines of those that have another. */
function cases(text) {
  const found = []
  const unread = []
  // Each open block: the name of its suite, `null` when it is not known or repeats what it holds.
  const blocks = []
  let depth = 0
  let pending // what the next `{` opens, and at which depth it was called
  let before = '' // the last character of code, neither space nor comment
  let loop // the depth of the head of a `for` or `while`
  let line = 1
  let counted = 0
  const lineOf = (at) => {
    for (; counted < at; counted += 1) if (text[counted] === '\n') line += 1
    return line
  }
  for (let at = 0; at < text.length; ) {
    const c = text[at]
    const comment = c === '/' && ['/', '*'].includes(text[at + 1])
    const previous = before
    if (!comment && c.trim()) before = c
    if (c === '/' && text[at + 1] === '/') {
      const end = text.indexOf('\n', at)
      at = end < 0 ? text.length : end
    } else if (c === '/' && text[at + 1] === '*') {
      const end = text.indexOf('*/', at + 2)
      at = end < 0 ? text.length : end + 2
    } else if (c === "'" || c === '"') at = skipString(text, at)
    else if (c === '`') at = skipTemplate(text, at)
    else if (c === '(' || c === '[') {
      depth += 1
      at += 1
    } else if (c === ')' || c === ']') {
      depth -= 1
      if (pending && depth <= pending.depth) pending = undefined
      if (c === ')' && loop === depth) {
        loop = undefined
        // The body follows the head, at its same depth.
        pending = { name: null, depth: depth - 1 }
      }
      at += 1
    } else if (c === ';') {
      // A loop without a block ends with its only statement.
      if (pending && depth === pending.depth + 1) pending = undefined
      at += 1
    } else if (c === '{') {
      // After a comma it is an argument, such as the options of a suite, and not a body.
      if (pending && depth === pending.depth + 1 && previous !== ',') {
        blocks.push({ name: pending.name, depth: depth + 1 })
        pending = undefined
      }
      depth += 1
      at += 1
    } else if (c === '}') {
      depth -= 1
      while (blocks.length && blocks.at(-1).depth > depth) blocks.pop()
      at += 1
    } else if (isName(c)) {
      const start = at
      while (isName(text[at])) at += 1
      const word = text.slice(start, at)
      if (text[start - 1] === '.') {
        if (['forEach', 'map', 'flatMap'].includes(word) && text[at] === '(')
          pending = { name: null, depth }
      } else if (word === 'for' || word === 'while') {
        if (text[skipSpace(text, at)] === '(') loop = depth
      } else if (['describe', 'suite', 'it', 'test'].includes(word)) {
        const call = callAt(text, at)
        if (!call) continue
        at = call.open
        const named = call.title !== undefined && call.title !== ''
        if (word === 'describe' || word === 'suite')
          pending = { name: named ? call.title : null, depth }
        const known = named && blocks.every((block) => block.name !== null)
        if (!known) unread.push(lineOf(start))
        else if (word === 'it' || word === 'test')
          found.push({
            key: [...blocks.map((block) => block.name), call.title].join(SEPARATOR),
            label: call.title,
            line: lineOf(start),
          })
      }
    } else at += 1
  }
  return { found, unread }
}

function discover({ root, files }) {
  const declarations = []
  const warnings = []
  let used = false
  for (const { path, text } of files) {
    if (path.split('/').includes('node_modules')) continue
    if (!packageOf(join(workspace, root ?? '', path))) continue
    used = true
    const { found, unread } = cases(text)
    for (const one of found) declarations.push({ path, ...one })
    if (unread.length)
      warnings.push(`${path}: not listed, their names are not literal: line ${unread.join(', ')}`)
  }
  if (!used) warnings.push('No package with these files depends on Vitest or configures it')
  return { declarations, warnings }
}

// ---- Running ----

const clipped = (text, size = 4000) => {
  const plain = stripVTControlCharacters(text).trim()
  return plain.length > size ? `${plain.slice(0, size)}…` : plain
}

/** Vitest takes part of a path as a filter: another file it would also run is refused. */
function refuseOthers(file) {
  for (let path = file; path !== workspace; path = dirname(path)) {
    const name = basename(path)
    const folded = name.toLowerCase()
    const other = readdirSync(dirname(path)).find((entry) => {
      const candidate = entry.toLowerCase()
      return entry !== name && (candidate === folded || (path === file && candidate.startsWith(folded)))
    })
    if (other) throw new Error(`Vitest would also run ${other}, whose name starts the same`)
  }
}

function entryOf(folder) {
  for (const above of upwards(folder)) {
    const installed = join(above, 'node_modules', 'vitest')
    const bin = readJson(join(installed, 'package.json'))?.bin
    const entry = typeof bin === 'string' ? bin : bin?.vitest
    if (entry) return join(installed, entry)
  }
  throw new Error('Vitest is not installed in this project: install its dependencies first')
}

const STATUS = { passed: 'passed', failed: 'failed', skipped: 'skipped', todo: 'pending' }

/** What the report says of `file`. One that contradicts itself is no evidence at all. */
function readReport(report, file, asked, code, said) {
  const files = report?.testResults
  if (!Array.isArray(files) || files.length !== 1)
    throw new Error('Vitest did not report exactly the selected file')
  const [result] = files
  if (relative(realpathSync(result.name), file) !== '')
    throw new Error('Vitest reported another file')
  const counts = { passed: 0, failed: 0, skipped: 0, todo: 0 }
  const found = new Map()
  const repeated = new Set()
  const warnings = []
  const failures = []
  for (const test of result.assertionResults) {
    const status = STATUS[test.status]
    if (!status) throw new Error(`Vitest reported an unknown status: ${test.status}`)
    counts[test.status] += 1
    const key = [...test.ancestorTitles, test.title].join(SEPARATOR)
    const detail = clipped(test.failureMessages.join('\n'))
    if ((status === 'failed') !== (detail !== ''))
      throw new Error(`the status of ${key} contradicts its messages`)
    if (found.has(key)) repeated.add(key)
    found.set(key, { key, status, detail })
    if (status === 'failed') failures.push([key, detail])
  }
  // Two tests with one name cannot be told apart, so neither gets a result.
  for (const key of repeated) {
    found.delete(key)
    warnings.push(`${key}: more than one test has this name`)
  }
  for (const [key, detail] of failures)
    if (!found.has(key) || !asked.has(key)) warnings.push(`${key}: ${detail}`)
  const told = [report.numPassedTests, report.numFailedTests, report.numPendingTests, report.numTodoTests]
  if (told.join() !== Object.values(counts).join() || report.numTotalTests !== result.assertionResults.length)
    throw new Error('the counts of the Vitest report do not match its tests')
  if (![0, 1].includes(code) || (code === 0 && (counts.failed > 0 || !report.success)))
    throw new Error(`the exit of Vitest (${code}) contradicts its report`)
  if (result.message) warnings.push(`${basename(file)}: ${clipped(result.message)}`)
  // An error outside the tests only shows in the exit and the text: the report may still say
  // success, and Vitest warns that what passed may not have.
  const outside =
    (code !== 0 && counts.failed === 0 && result.status === 'passed') ||
    /^\s*Errors\s+\d+ errors?\s*$/m.test(said)
  if (outside) warnings.push(`Vitest failed outside the tests, so none counts as passed: ${clipped(said)}`)
  const results = [...found.values()].filter(
    (one) => asked.has(one.key) && !(outside && one.status === 'passed'),
  )
  return { results, failed: code !== 0, warnings }
}

function run({ root, file, tests }) {
  const path = realpathSync(join(workspace, root, file))
  const folder = packageOf(path)
  if (!folder) throw new Error('the package of this file does not use Vitest')
  const entry = entryOf(folder)
  refuseOthers(path)
  const scratch = mkdtempSync(join(tmpdir(), 'pr00fview-vitest-'))
  try {
    const output = join(scratch, 'result.json')
    const reporters = ['--reporter=default', '--reporter=json', `--outputFile.json=${output}`]
    const child = spawnSync(process.execPath, [entry, 'run', ...reporters, path], {
      cwd: folder,
      encoding: 'utf8',
      env: { ...process.env, NO_COLOR: '1' },
      maxBuffer: 64 * 1024 * 1024,
      windowsHide: true,
    })
    if (child.error) throw child.error
    const said = stripVTControlCharacters(`${child.stderr}\n${child.stdout}`)
    const report = readJson(output)
    if (!report) throw new Error(`Vitest left no report (exit ${child.status}): ${clipped(said)}`)
    return readReport(report, path, new Set(tests), child.status, said)
  } finally {
    rmSync(scratch, { recursive: true, force: true })
  }
}

let answer
try {
  const request = JSON.parse(readFileSync(0, 'utf8'))
  answer = request.method === 'run' ? run(request) : discover(request)
} catch (error) {
  answer = { error: clipped(error.message) }
}
let text = JSON.stringify({ protocol: 1, ...answer })
// Pr00fview takes up to 1 MiB: with very many failures each one is told shorter.
if (Buffer.byteLength(text) > 1_000_000)
  text = JSON.stringify({ protocol: 1, ...answer }, (key, value) =>
    key === 'detail' ? clipped(value, 200) : value,
  )
process.stdout.write(text)
