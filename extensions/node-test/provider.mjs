#!/usr/bin/env node
// Example Proofview provider, protocol 1: lists literal `test('name')` and `it('name')` calls.
// One request arrives on stdin and one response leaves on stdout, both as JSON.
import { readFileSync } from 'node:fs'

const request = JSON.parse(readFileSync(0, 'utf8'))
const call = /^\s*(?:test|it)(?:\.\w+)?\(\s*(['"])((?:\\.|(?!\1).)*)\1/
const declarations = []
for (const { path, text } of request.files) {
  text.split('\n').forEach((line, index) => {
    const name = line.match(call)?.[2]
    if (name) declarations.push({ path, key: name, label: name, line: index + 1 })
  })
}
process.stdout.write(
  JSON.stringify({
    protocol: 1,
    declarations,
    warnings: ['Only literal names on the line of the call are listed.'],
  }),
)
