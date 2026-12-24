#!/usr/bin/env node
// Example Pr00fview panel, protocol 1: a checklist kept in memory while the program runs.
// Each message is one line of JSON: events arrive on stdin and what to draw leaves on stdout.
import { createInterface } from 'node:readline'

const items = []
let revision = 0

const send = (message) => process.stdout.write(`${JSON.stringify(message)}\n`)

function render() {
  revision += 1
  const left = items.filter((item) => !item.done).length
  send({
    type: 'render',
    place: 'side',
    title: 'Checklist',
    revision,
    blocks: [
      // A new id is an empty field; the same id keeps what the user is writing.
      { kind: 'input', id: `new-${items.length}`, label: 'New item', placeholder: 'Enter adds it' },
      { kind: 'button', id: 'add', label: 'Add', primary: true },
      { kind: 'text', text: `${left} left`, tone: 'muted' },
      {
        kind: 'list',
        id: 'items',
        items: items.map((item, index) => ({
          id: String(index),
          label: item.text,
          detail: item.done ? 'done' : '',
        })),
      },
    ],
  })
}

createInterface({ input: process.stdin }).on('line', (line) => {
  const message = JSON.parse(line)
  if (message.type === 'open') return render()
  // An event about a view that is no longer on screen says nothing about this one.
  if (message.type !== 'event' || message.revision !== revision) return
  if (message.action === 'item') {
    const item = items[Number(message.item)]
    item.done = !item.done
  } else if (message.action === 'submit' || message.id === 'add') {
    const text = (message.fields[`new-${items.length}`] ?? '').trim()
    if (!text) return send({ type: 'notice', text: 'Write something first' })
    items.push({ text, done: false })
  }
  render()
})
