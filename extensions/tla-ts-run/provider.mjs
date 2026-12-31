#!/usr/bin/env node
// Pr00fview provider, protocol 1: lists the invariants of TLA-ts models (`*.tla.ts`) and checks
// them with the TLA-ts of the project. Listing reads text and starts nothing.
import { spawnSync } from 'node:child_process'
import { readFileSync, realpathSync } from 'node:fs'
import { dirname, join, relative } from 'node:path'
import { stripVTControlCharacters } from 'node:util'

const workspace = realpathSync(process.cwd())

const clipped = (text, size = 4000) => {
  const plain = stripVTControlCharacters(text).trim()
  return plain.length > size ? `${plain.slice(0, size)}…` : plain
}

// ---- Listing ----

/** Whether an expression reads as true or false: what a run then checks decides for real. */
function isBoolean(expression) {
  if (/^(true|false)$/.test(expression)) return true
  const rest = expression.replace(/[=!]==?|[<>]=|=>/g, ' ')
  if (/[={;]/.test(rest)) return false
  return expression.startsWith('!') || /[=!]==?|[<>]|&&|\|\|/.test(expression)
}

/** The expression a body returns: up to the end of its first statement. */
function returned(body) {
  const block = body.match(/^\{\s*return\s([^{}]*?);?\s*\}/)
  if (block) return block[1].trim()
  if (body.startsWith('{')) return ''
  let text = ''
  for (const line of body.split('\n')) {
    const code = line.replace(/\/\/.*/, '').trim()
    if (!code && !text) continue
    text += ` ${code}`
    if (!/(&&|\|\||=>)$/.test(code)) break
  }
  return text.trim().replace(/;$/, '').trim()
}

/** The exported functions without parameters that return true or false. */
function discover({ files }) {
  const declarations = []
  const constant = /^export\s+const\s+([\p{L}_$][\p{L}\p{N}_$]*)\s*=\s*\(\s*\)\s*(?::\s*boolean\s*)?=>\s*/u
  const named = /^export\s+function\s+([\p{L}_$][\p{L}\p{N}_$]*)\s*\(\s*\)\s*(?::\s*boolean\s*)?(?=\{)/u
  for (const { path, text } of files) {
    const lines = text.split(/\r?\n/)
    lines.forEach((line, index) => {
      if (!line.startsWith('export')) return
      const next = lines.findIndex((other, at) => at > index && other.startsWith('export'))
      const chunk = lines.slice(index, next < 0 ? undefined : next).join('\n')
      const head = chunk.match(constant) ?? chunk.match(named)
      if (!head) return
      const expression = returned(chunk.slice(head[0].length)).replace(/\s+/g, ' ')
      if (!isBoolean(expression)) return
      const label = expression.length <= 40 ? `${head[1]} · ${expression}` : head[1]
      declarations.push({ path, key: head[1], label, line: index + 1 })
    })
  }
  return { declarations, warnings: [] }
}

// ---- Running ----

/** The TLA-ts installed for a file, under either of its two names, no further than the workspace. */
function installed(file) {
  for (let folder = dirname(file); ; folder = dirname(folder)) {
    for (const name of ['tla-ts', 'tla']) {
      const at = join(folder, 'node_modules', name)
      try {
        const { bin } = JSON.parse(readFileSync(join(at, 'package.json'), 'utf8'))
        const entry = typeof bin === 'string' ? bin : bin?.tla
        if (entry) return { name, at, folder, entry: join(at, entry) }
      } catch {
        // Not here: it may be further up.
      }
    }
    if (folder === workspace || folder === dirname(folder))
      throw new Error('TLA-ts is not installed in this project: install its dependencies first')
  }
}

function node(args, cwd) {
  const child = spawnSync(process.execPath, args, {
    cwd,
    encoding: 'utf8',
    env: { ...process.env, NO_COLOR: '1' },
    maxBuffer: 64 * 1024 * 1024,
    windowsHide: true,
  })
  if (child.error) throw child.error
  return child
}

const MARK = 'pr00fview-invariants:'
// Runs apart: what the package or the model print cannot mix with the answer.
const COMPILE = `
const [at, name, fileName, mark] = process.argv.slice(1)
const { compile } = require('node:module').createRequire(at)(name)
const source = require('node:fs').readFileSync(fileName, 'utf8')
Promise.resolve(compile({ source, fileName })).then(({ config }) => {
  const names = [...config.matchAll(/^INVARIANT (\\S+)$/gm)].map((found) => found[1])
  require('node:fs').writeSync(1, '\\n' + mark + JSON.stringify(names) + '\\n')
  process.exit(0)
})`

/** The invariants TLA-ts takes from the model, as it says them; nothing when it does not. */
function invariants(tool, file) {
  const args = ['-e', COMPILE, join(tool.at, 'package.json'), tool.name, file, MARK]
  const child = node(args, tool.folder)
  const said = child.stdout.split('\n').findLast((line) => line.startsWith(MARK))
  return child.status === 0 && said ? JSON.parse(said.slice(MARK.length)) : undefined
}

const COMPLETE = 'Model checking completed. No error has been found.'
const VIOLATED = /^Error: Invariant (\S+) is violated(?:\.| by the initial state:)$/
const COUNTS = /^(\d+) states generated, (\d+) distinct states found, (\d+) states left on queue\.$/

function run({ root, file, tests }) {
  const path = realpathSync(join(workspace, root, file))
  const tool = installed(path)
  const asked = new Set(tests)
  const before = readFileSync(path, 'utf8')
  // Relative, so that no part of the path reads as an option. It writes no trace files.
  const model = relative(tool.folder, path)
  const argument = model.startsWith('-') ? `./${model}` : model
  const child = node([tool.entry, '-noGenerateSpecTE', argument], tool.folder)
  const lines = child.stdout.split(/\r?\n/)
  const errors = lines.filter((line) => line.startsWith('Error: '))
  const completed = lines.filter((line) => line === COMPLETE).length
  const counts = lines.map((line) => line.match(COUNTS)).filter(Boolean)
  const said = clipped(`${child.stderr}\n${child.stdout}`)
  const unclear = (why) => ({ results: [], failed: true, warnings: [`${why}: ${said}`] })

  if (child.status === 0) {
    const [, generated, distinct, queued] = counts.length === 1 ? counts[0].map(Number) : []
    const whole = completed === 1 && distinct > 0 && generated >= distinct && queued === 0
    if (!whole || errors.length || child.stderr.trim())
      return unclear('TLA-ts ended well, but its output does not show a complete check')
    const checked = invariants(tool, path)
    if (readFileSync(path, 'utf8') !== before) return unclear('The model changed during the check')
    if (!checked)
      return {
        results: [],
        warnings: ['The whole model was explored without errors, but not which invariants it has'],
      }
    const states = `Holds in the ${distinct} distinct states of the model`
    const results = checked.filter((name) => asked.has(name))
    const others = checked.filter((name) => !asked.has(name))
    return {
      results: results.map((key) => ({ key, status: 'passed', detail: states })),
      warnings: others.length ? [`Also checked, not listed: ${others.join(', ')}`] : [],
    }
  }
  if (child.status === 12) {
    const violated = errors.map((line) => line.match(VIOLATED)?.[1]).filter(Boolean)
    if (violated.length !== 1 || completed || child.stderr.trim())
      return unclear('TLA-ts found a violation, but its output does not show which one')
    const [key] = violated
    const start = lines.findIndex((line) => VIOLATED.test(line))
    const end = lines.findIndex((line, at) => at > start && /^(\d+ states generated|Finished in )/.test(line))
    const detail = clipped(lines.slice(start, end < 0 ? undefined : end).join('\n'), 20_000)
    if (readFileSync(path, 'utf8') !== before)
      return { results: [], failed: true, warnings: ['The model changed during the check', detail] }
    const known = asked.has(key)
    return {
      results: known ? [{ key, status: 'failed', detail }] : [],
      failed: true,
      warnings: [
        ...(known ? [] : [detail]),
        'TLA-ts stops at the first violation: the other invariants have no result',
      ],
    }
  }
  if (child.status === 75)
    return { results: [], warnings: [`TLA-ts could not explore every state: ${clipped(errors.join('\n'))}`] }
  // Seen in 0.0.24, with the file in place.
  if (process.platform === 'win32' && said.includes("Can't read"))
    return unclear('This version of TLA-ts cannot read files on Windows, update it to 0.0.25 or later')
  return unclear(`TLA-ts did not check the model (exit ${child.status})`)
}

let answer
try {
  const request = JSON.parse(readFileSync(0, 'utf8'))
  answer = request.method === 'run' ? run(request) : discover(request)
} catch (error) {
  answer = { error: clipped(error.message) }
}
process.stdout.write(JSON.stringify({ protocol: 1, ...answer }))
