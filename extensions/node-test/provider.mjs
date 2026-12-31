#!/usr/bin/env node
// Example Pr00fview provider, protocol 1: lists literal `test('name')` and `it('name')` calls,
// and runs them. One request arrives on stdin and one response leaves on stdout, both as JSON.
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { run } from 'node:test'

function discover({ files }) {
  const call = /^\s*(?:test|it)(?:\.\w+)?\(\s*(['"])((?:\\(?:x[\da-fA-F]{2}|[\\'"])|(?!\1)[^\\])*)\1\s*[,)]/
  const declarations = []
  for (const { path, text } of files) {
    text.split('\n').forEach((line, index) => {
      const raw = line.match(call)?.[2]
      if (!raw) return
      // Events use the value of the string. Never match an undecoded escape as a name.
      const name = raw.replace(/\\(x[\da-fA-F]{2}|.)/g, (_, escape) =>
        escape.length === 1 ? escape : String.fromCharCode(parseInt(escape.slice(1), 16)),
      )
      declarations.push({ path, key: name, label: name, line: index + 1 })
    })
  }
  return { declarations, warnings: ['Only literal names on the call line with supported escapes are listed.'] }
}

// It starts in the workspace. A failed test is a result, not a failure of this program.
async function results({ root, file, tests }) {
  const asked = new Set(tests)
  const found = new Map()
  const repeated = new Set()
  const warnings = []
  const message = (details) => details?.error?.cause?.message ?? details?.error?.message ?? ''
  const record = (event, status) => {
    const { name, details } = event
    if (details?.type === 'suite' || !asked.has(name)) {
      // A hook, or a test that is not listed: the file did not pass, whatever the others say.
      if (status === 'failed') warnings.push(`${name}: ${message(details)}`)
      return
    }
    if (found.has(name)) repeated.add(name)
    if (event.skip !== undefined && event.skip !== false) status = 'skipped'
    else if (event.todo !== undefined && event.todo !== false) status = 'pending'
    found.set(name, { key: name, status, detail: message(details) })
  }
  const events = run({ files: [join(process.cwd(), root, file)] })
  for await (const { type, data } of events) {
    if (type === 'test:pass') record(data, 'passed')
    if (type === 'test:fail') record(data, 'failed')
  }
  // Two tests with one name cannot be told apart, so neither gets a result.
  for (const name of repeated) found.delete(name)
  return { results: [...found.values()], failed: warnings.length > 0, warnings }
}

const request = JSON.parse(readFileSync(0, 'utf8'))
const answer = request.method === 'run' ? await results(request) : discover(request)
process.stdout.write(JSON.stringify({ protocol: 1, ...answer }))
