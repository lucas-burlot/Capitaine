#!/usr/bin/env node
// Stand-in for `claude -p --input-format stream-json …` in the smoke test: answers `initialize` and
// `set_model`, and plays back the frames Claude Code 2.1 sends for `/context`, `/help`, `/clear`
// and a plain message (recorded from the real CLI, trimmed to the fields the chat reads).
import { randomUUID } from 'node:crypto'
import { readdirSync, readFileSync } from 'node:fs'
import { createInterface } from 'node:readline'

const MODELS = { default: 'claude-opus-5-5', opus: 'claude-opus-5-5', sonnet: 'claude-sonnet-5-5', haiku: 'claude-haiku-5-5' }
const NAMES = { default: 'Default (recommended)', opus: 'Opus 5.5', sonnet: 'Sonnet 5.5', haiku: 'Haiku 5.5' }
let model = MODELS.default
let sessionId = randomUUID()

const send = (frame) => process.stdout.write(`${JSON.stringify({ ...frame, session_id: sessionId })}\n`)
const state = (value) => send({ type: 'system', subtype: 'session_state_changed', state: value })
const init = () => send({ type: 'system', subtype: 'init', model, permissionMode: 'default' })
const synthetic = (text) => send({ type: 'assistant', message: { id: randomUUID(), model: '<synthetic>', role: 'assistant', content: [{ type: 'text', text }] } })
const result = (numTurns, durationMs) => send({ type: 'result', subtype: 'success', is_error: false, num_turns: numTurns, duration_ms: durationMs, total_cost_usd: 0 })
const commandEcho = (uuid, name, args = '') =>
  send({
    type: 'user',
    uuid,
    isReplay: true,
    parent_tool_use_id: null,
    message: { role: 'user', content: `<command-name>/${name}</command-name>\n            <command-message>${name}</command-message>\n            <command-args>${args}</command-args>` }
  })

/** Ends the turn waiting on it (`Tâche longue`) when the chat asks to interrupt. */
let stopWaiting = null

function control(message) {
  const { request_id: requestId, request } = message
  const reply = (response) => send({ type: 'control_response', response: { subtype: 'success', request_id: requestId, response } })
  if (request.subtype === 'interrupt') {
    stopWaiting?.()
    return reply({})
  }
  if (request.subtype === 'initialize') {
    return reply({
      commands: [
        { name: 'clear', description: 'Start a new conversation', argumentHint: '' },
        { name: 'context', description: 'Show context usage', argumentHint: '' },
        { name: 'model', description: 'Set the AI model', argumentHint: '[model]' }
      ],
      models: Object.keys(MODELS).map((value) => ({ value, displayName: NAMES[value], description: '', supportedEffortLevels: ['low', 'high'] })),
      account: { tokenSource: 'claude.ai' },
      capabilities: []
    })
  }
  if (request.subtype === 'set_model') {
    if (!MODELS[request.model]) {
      return send({ type: 'control_response', response: { subtype: 'error', request_id: requestId, error: `Model '${request.model}' not found` } })
    }
    model = MODELS[request.model]
    return reply({ model })
  }
  reply({})
}

function user(message) {
  const text = (message.message.content ?? []).map((block) => (block.type === 'text' ? block.text : '')).join('').trim()
  state('running')
  init()
  if (text === '/context') {
    synthetic('## Context Usage\n\n**Tokens:** 14.9k / 1m (1%)\n\n| Category | Tokens |\n|----------|--------|\n| System prompt | 2.7k |\n| Messages | 8 |')
    commandEcho(message.uuid, 'context')
    result(0, 557)
  } else if (text === '/help') {
    synthetic("/help isn't available in this environment.")
    result(0, 14)
  } else if (text === '/clear') {
    send({ type: 'conversation_reset', trigger: 'clear', user_message_uuid: message.uuid })
    sessionId = randomUUID()
    init()
    commandEcho(message.uuid, 'clear')
    result(0, 20)
  } else if (text === 'Cherche le bug') {
    return toolTurn(message)
  } else if (text === 'Tâche longue') {
    return longTurn(message)
  } else if (text === 'Lance les tests') {
    return permissionTurn(message)
  } else if (text === 'Longue conversation') {
    // As many answers as a long session holds: the chat draws its last ones only.
    send({ type: 'user', uuid: message.uuid, isReplay: true, parent_tool_use_id: null, message: message.message })
    for (let n = 1; n <= 260; n++) {
      const label = `Message n°${String(n).padStart(3, '0')}`
      send({ type: 'assistant', parent_tool_use_id: null, message: { id: `msg_${randomUUID()}`, model, role: 'assistant', content: [{ type: 'text', text: label }] } })
    }
    result(1, 900)
  } else {
    send({ type: 'user', uuid: message.uuid, isReplay: true, parent_tool_use_id: null, message: message.message })
    const id = `msg_${randomUUID()}`
    const answer = `Réponse à : ${text}`
    send({ type: 'stream_event', parent_tool_use_id: null, event: { type: 'message_start', message: { id } } })
    send({ type: 'stream_event', parent_tool_use_id: null, event: { type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } } })
    for (const word of answer.split(/(?= )/)) {
      send({ type: 'stream_event', parent_tool_use_id: null, event: { type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: word } } })
    }
    send({ type: 'assistant', parent_tool_use_id: null, message: { id, model, role: 'assistant', content: [{ type: 'text', text: answer }], usage: { input_tokens: 9000, output_tokens: 20 } } })
    send({ type: 'stream_event', parent_tool_use_id: null, event: { type: 'content_block_stop', index: 0 } })
    send({ type: 'stream_event', parent_tool_use_id: null, event: { type: 'message_stop' } })
    result(1, 2300)
  }
  state('idle')
}

/** Answers to permission prompts, by request id. */
const permissionAnswers = new Map()

/** A turn that asks before running a command, then runs it or not depending on the answer. */
async function permissionTurn(message) {
  send({ type: 'user', uuid: message.uuid, isReplay: true, parent_tool_use_id: null, message: message.message })
  send({ type: 'assistant', parent_tool_use_id: null, message: { id: `msg_${randomUUID()}`, model, role: 'assistant', content: [{ type: 'text', text: 'Je lance la suite de tests.' }] } })
  const toolId = `toolu_${randomUUID()}`
  const input = { command: 'npm test -- --coverage', description: 'Lance les tests' }
  send({ type: 'assistant', parent_tool_use_id: null, message: { id: `msg_${randomUUID()}`, model, role: 'assistant', content: [{ type: 'tool_use', id: toolId, name: 'Bash', input }] } })
  const requestId = randomUUID()
  state('requires_action')
  const answer = await new Promise((resolve) => {
    permissionAnswers.set(requestId, resolve)
    send({
      type: 'control_request',
      request_id: requestId,
      request: {
        subtype: 'can_use_tool',
        tool_name: 'Bash',
        input,
        tool_use_id: toolId,
        permission_suggestions: [{ type: 'addRules', rules: [{ toolName: 'Bash', ruleContent: 'npm test:*' }], behavior: 'allow', destination: 'localSettings' }]
      }
    })
  })
  state('running')
  const allowed = answer?.behavior === 'allow'
  send({ type: 'user', parent_tool_use_id: null, message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: toolId, content: allowed ? '42 tests, 0 échec' : answer?.message ?? 'refusé', is_error: !allowed }] } })
  send({ type: 'assistant', parent_tool_use_id: null, message: { id: `msg_${randomUUID()}`, model, role: 'assistant', content: [{ type: 'text', text: allowed ? 'Les **42 tests** passent.' : 'D’accord, je ne lance pas les tests.' }] } })
  result(1, 3100)
  state('idle')
}

/** A turn that works until interrupted (or 30 s), then ends the way Claude Code does. */
async function longTurn(message) {
  send({ type: 'user', uuid: message.uuid, isReplay: true, parent_tool_use_id: null, message: message.message })
  send({ type: 'assistant', parent_tool_use_id: null, message: { id: `msg_${randomUUID()}`, model, role: 'assistant', content: [{ type: 'text', text: 'Je commence une longue tâche.' }] } })
  const interrupted = await new Promise((resolve) => {
    stopWaiting = () => resolve(true)
    setTimeout(() => resolve(false), 30_000)
  })
  stopWaiting = null
  if (interrupted) send({ type: 'user', parent_tool_use_id: null, message: { role: 'user', content: [{ type: 'text', text: '[Request interrupted by user]' }] } })
  result(1, 4200)
  state('idle')
}

/** A turn that reads, searches, runs and edits between two answers; its last command takes a while. */
async function toolTurn(message) {
  const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))
  const say = (text) => send({ type: 'assistant', parent_tool_use_id: null, message: { id: `msg_${randomUUID()}`, model, role: 'assistant', content: [{ type: 'text', text }] } })
  const call = (name, input) => {
    const id = `toolu_${randomUUID()}`
    send({ type: 'assistant', parent_tool_use_id: null, message: { id: `msg_${randomUUID()}`, model, role: 'assistant', content: [{ type: 'tool_use', id, name, input }] } })
    return id
  }
  const done = (id, content) => send({ type: 'user', parent_tool_use_id: null, message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: id, content }] } })
  const cwd = process.cwd()
  send({ type: 'user', uuid: message.uuid, isReplay: true, parent_tool_use_id: null, message: message.message })
  say('Je regarde comment le chat gère les messages de Claude.')
  for (const [name, input, output] of [
    ['Read', { file_path: `${cwd}/src/chat-fold.ts` }, '1\texport class ChatFold {}'],
    ['Read', { file_path: `${cwd}/src/chat-store.ts` }, '1\texport const useChats = {}'],
    ['Grep', { pattern: 'conversation_reset', path: `${cwd}/src` }, 'src/chat-fold.ts'],
    ['Bash', { command: 'npm run typecheck', description: 'Vérifie les types' }, 'ok'],
    ['Read', { file_path: `${cwd}/src/ChatView.tsx` }, '1\texport function ChatView() {}'],
    ['Edit', { file_path: `${cwd}/src/chat-fold.ts`, old_string: 'case "system":', new_string: 'case "system":\n  case "conversation_reset":' }, 'The file has been updated.']
  ]) {
    done(call(name, input), output)
  }
  say('Le bug vient du message `conversation_reset`, que le chat ignorait : il vidait la conversation côté Claude mais pas à l’écran.')
  done(call('Bash', { command: 'npm run build', description: 'Compile l’application' }), 'built in 4.2s')
  const slow = call('Bash', { command: 'npm run smoke', description: 'Lance le test de bout en bout' })
  await sleep(Number(process.env.FAKE_CLAUDE_SLOW_MS ?? 2500))
  done(slow, 'OK — screenshots in smoke-shots')
  // A real file of the folder, at its second line, so the chat can make its path a link to that place.
  const file =
    readdirSync(cwd, { withFileTypes: true })
      .filter((entry) => entry.isFile() && !entry.name.startsWith('.') && !entry.name.includes(' '))
      .map((entry) => entry.name)
      .sort()
      .find((name) => readFileSync(`${cwd}/${name}`, 'utf8').split('\n').length > 2) ?? 'package.json'
  say(`Corrigé : \`/clear\` vide maintenant le chat, et le test de bout en bout passe. Voir \`${file}:2\`.\n\n\`\`\`ts\nconst fixed: boolean = true\n\`\`\``)
  result(1, 48_000)
  state('idle')
}

createInterface({ input: process.stdin }).on('line', (line) => {
  if (!line.trim()) return
  const message = JSON.parse(line)
  if (message.type === 'control_request') control(message)
  else if (message.type === 'control_response') permissionAnswers.get(message.response?.request_id)?.(message.response?.response)
  else if (message.type === 'user') user(message)
})
