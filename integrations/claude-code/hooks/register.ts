/**
 * /read [spec]: pass transcript messages to the Rust reader, then open its page.
 * /read ?: index the whole conversation, then open Limpid's turn picker over it.
 */
import type { EngineInterface, Register } from 'claude-code'

const ARGUMENT_HINT = '[? | 0 | 0..2 | 1..=3 | 2.. | ..4]'
// The /read argument that opens the turn picker instead of a page.
const PICKER_SPEC = '?'
const TIMEOUT_MS = 30_000
// How long a frame waits for its own submit before the plugin acknowledges it
// as queued. It stays well under the listener's 9 s ack wait, which in turn
// stays under the viewer's 10 s send wait.
const QUEUED_ACK_MS = 6_000

// `limpid-core listen SOCKET` binds the wake socket. Each frame is printed with
// an id and answered only after the plugin acknowledges it on a second
// connection, `{"ack": id, "ok": bool, "queued": bool}` (`limpid-core ack
// SOCKET ID 0|1 [queued]`), once `$.prompt.submit` has accepted or refused the
// prompt, or once the plugin holds it queued behind a running turn. A frame
// nobody acknowledges within 9 s is dropped without an answer, so the viewer
// reports the result as uncertain instead of claiming a prompt that may not
// exist. A listener whose session is gone fails to connect and the viewer falls
// back.
const LIMPID_CORE = 'limpid-core'

// Where the installer puts limpid's binaries, tried when PATH has none.
function installedBinary(home: string, binary: string): string {
  return `${home}/.local/bin/${binary}`
}

type ListenerStream = ReturnType<EngineInterface['process']['spawn']>
type Listener = { stream: AsyncGenerator<unknown, unknown>, socket: string }

// One listener per session id this process has had. A /clear moves the
// process to a new session id but leaves the pages opened before it pointing
// at the old socket, so older listeners keep running, and every listener
// submits through `$.prompt.submit`, which enters the current conversation.
// They all die with the Claude Code process.
const listeners = new Map<string, Listener>()
// The current session's socket, the one /read hands to new pages.
let feedbackSock: string | undefined
// Every frame, from any listener, submits after the one before it settles.
let submissions: Promise<unknown> = Promise.resolve()

function stopListeners(): void {
  for (const { stream } of listeners.values()) void stream.return(undefined)
  listeners.clear()
  feedbackSock = undefined
}

// A /clear ends the session and starts no new one, so /read binds a socket for
// the current session id when none is bound for it yet.
async function ensureListener($: EngineInterface): Promise<void> {
  let sessionId: string | undefined
  try { sessionId = await $.session.id() } catch { sessionId = undefined }
  if (!sessionId) { feedbackSock = undefined; return }
  const existing = listeners.get(sessionId)
  if (existing) { feedbackSock = existing.socket; return }
  const runtime = await $.env.get('XDG_RUNTIME_DIR')
  const home = (await $.env.get('HOME')) ?? '~'
  const windows = (await $.env.get('OS')) === 'Windows_NT'
  const directory = runtime ? `${runtime}/limpid` : `${home}/.cache/limpid/run`
  // On Windows the listener serves a named pipe instead of a socket file.
  const socket = windows
    ? `\\\\.\\pipe\\limpid-claude-${sessionId.replace(/[^A-Za-z0-9_.-]/g, '-')}`
    : `${directory}/claude-${sessionId}.sock`
  // `$.process.spawn` takes the executable as given, so the listener is tried
  // from PATH, then from ~/.local/bin, the order `runLimpid` uses. Whichever
  // one starts also acknowledges that listener's frames.
  const first = spawnListener($, LIMPID_CORE, socket)
  const entry: Listener = { stream: first, socket }
  listeners.set(sessionId, entry)
  feedbackSock = socket
  // Inside herdr-app, Alt-R finds this terminal's session here.
  const terminal = await $.env.get('HC_TERMINAL_ID')
  if (terminal) {
    const record = JSON.stringify({ agent: 'claude', session_id: sessionId })
    void $.process.run(['sh', '-c', 'mkdir -p "$1" && printf %s "$2" > "$1/$3.session"', 'sh', `${home}/.cache/limpid/herdr`, record, terminal]).catch(() => {})
  }
  const owner = sessionId
  void (async () => {
    const outcome = await readListener($, first, LIMPID_CORE, socket)
    if (outcome === 'unstarted' && listeners.get(owner) === entry) {
      const installed = installedBinary(home, LIMPID_CORE)
      const second = spawnListener($, installed, socket)
      entry.stream = second
      await readListener($, second, installed, socket)
    }
    if (listeners.get(owner) !== entry) return
    listeners.delete(owner)
    if (feedbackSock === socket) feedbackSock = undefined
  })()
}

function spawnListener($: EngineInterface, limpidCore: string, socket: string): ListenerStream {
  return $.process.spawn({ argv: [limpidCore, 'listen', socket] })
}

// Reads a listener's frames until it ends, submitting each. A spawn that
// cannot start rejects its first pull: that is 'unstarted', and so is any
// other failure before the first piece of output.
async function readListener($: EngineInterface, stream: ListenerStream, limpidCore: string, socket: string): Promise<'unstarted' | 'ended'> {
  let buffer = ''
  let started = false
  try {
    for await (const chunk of stream) {
      started = true
      if (chunk.stream !== 'stdout') continue
      buffer += chunk.text
      let newline
      while ((newline = buffer.indexOf('\n')) >= 0) {
        const line = buffer.slice(0, newline)
        buffer = buffer.slice(newline + 1)
        try {
          const signal = JSON.parse(line)
          if (typeof signal.message === 'string') void submitAndAcknowledge($, limpidCore, socket, signal)
        } catch { /* ignore malformed frames */ }
      }
    }
  } catch { return started ? 'ended' : 'unstarted' }
  return 'ended'
}

type SubmitVerdict = { accepted: true } | { accepted: false, reason: string }

// Puts the prompt on the submit chain and resolves with whether it entered
// the session. A `{ drop }` result means it did not, the same as a rejection,
// and either one carries its reason.
function enqueueSubmit($: EngineInterface, text: string): Promise<SubmitVerdict> {
  const submitted = submissions.then(async (): Promise<SubmitVerdict> => {
    const result = await $.prompt.submit({ text })
    if (result.drop === undefined) return { accepted: true }
    return { accepted: false, reason: String(result.drop) || 'the prompt was dropped' }
  }).catch((error: unknown): SubmitVerdict => ({
    accepted: false,
    reason: (error instanceof Error ? error.message : String(error)) || 'the submit failed',
  }))
  submissions = submitted
  return submitted
}

type RunResult = Awaited<ReturnType<EngineInterface['process']['run']>>
type RunInit = Parameters<EngineInterface['process']['run']>[1]

// Runs one of limpid's binaries from PATH, else from ~/.local/bin, where the
// installer puts them. Resolves undefined when neither could start.
async function runLimpid($: EngineInterface, binary: string, args: string[], init?: RunInit): Promise<RunResult | undefined> {
  try { return await $.process.run([binary, ...args], init) } catch { /* not on PATH */ }
  const home = (await $.env.get('HOME')) ?? '~'
  try { return await $.process.run([installedBinary(home, binary), ...args], init) } catch { return undefined }
}

// The user-facing failure of a run that started: its first stderr line, else
// its exit code. Undefined when it succeeded.
function runFailure(binary: string, result: RunResult): string | undefined {
  if (result.exitCode === 0) return undefined
  return result.stderr.trim().split(/\r?\n/)[0] || `${binary} exited with ${result.exitCode}`
}

// The stdin limpid-core's Claude commands read: the transcript and the
// socket feedback comes back on.
async function sessionInput($: EngineInterface): Promise<Record<string, unknown>> {
  const messages = await $.session.messages()
  let model: string | undefined
  try { model = (await $.session.model()) || undefined } catch { model = undefined }
  let sessionId: string | undefined
  try { sessionId = await $.session.id() } catch { sessionId = undefined }
  return { model, session_id: sessionId, messages, feedback_sock: feedbackSock }
}

// What `$.prompt.submit` does while the agent is mid-turn, per the plugin
// types (`.claude-plugin/types/claude-code/index.d.ts`: the docs on
// `EngineInterface.prompt.submit`, `PromptSubmitInput.turnId`,
// `PromptSubmitArgs` and `PromptSubmitResult`): a plugin's prompt is "a turn
// of its own, once the session is idle"; its `prompt.submit` chain carries no
// `turnId` because it "runs once it is idle"; and the result "resolves once
// the prompt entered the session and its turn started, or it was queued behind
// the running one; not when the turn ends". A refusal resolves as
// `{ drop: reason }` rather than rejecting. The types do not say outright
// whether the promise stays pending for the rest of a running turn, and that
// is unverified at runtime, so this code assumes it may block until the
// running turn ends.
//
// So each frame submits in order through one chain and is acknowledged after
// its own submit settles, with the real verdict, when that happens within
// QUEUED_ACK_MS. Past that, the plugin has taken the frame and holds it on the
// chain, so it acknowledges `{"ok":true,"queued":true}` instead of letting the
// listener's wait run out and the viewer fall back to typing a duplicate.
//
// A queued acknowledgment makes the viewer record the page's feedback as
// delivered. When that submit later drops or rejects, the plugin runs
// `limpid-core undeliver PAGE --reason TEXT`, so the page is unsent again and
// the failure is logged. A frame acknowledged `ok:false` needs none of that:
// the viewer already fell back on its side.
//
// `limpidCore` is the binary the frame's listener runs from, so the
// acknowledgment needs no second search for it.
async function submitAndAcknowledge($: EngineInterface, limpidCore: string, socket: string, signal: { id?: unknown, page?: unknown, message: string }): Promise<void> {
  const submitted = enqueueSubmit($, signal.message)
  if (typeof signal.id !== 'string') return
  const deadline = new AbortController()
  // A clock that fails leaves the frame to its submit.
  const waited = $.clock.sleep(QUEUED_ACK_MS, { signal: deadline.signal }).then(() => 'queued' as const, () => submitted)
  const verdict = await Promise.race([submitted, waited])
  deadline.abort()
  const refused = verdict !== 'queued' && !verdict.accepted
  const argv = [limpidCore, 'ack', socket, signal.id, refused ? '0' : '1']
  if (verdict === 'queued') argv.push('queued')
  try { await $.process.run(argv, { timeoutMs: 5_000 }) } catch { /* the listener reports the lost acknowledgment */ }
  if (verdict !== 'queued') return
  const late = await submitted
  if (late.accepted) return
  if (typeof signal.page !== 'string' || !signal.page) return
  // Nothing is left to tell when limpid-core is missing or fails.
  await runLimpid($, 'limpid-core', ['undeliver', signal.page, '--reason', late.reason], { timeoutMs: 5_000 })
}

// The whole conversation, indexed by limpid-core and shown in Limpid's turn
// picker; the page for a turn is written only once the user picks it.
async function openPicker($: EngineInterface): Promise<{ text: string } | { context: string[] }> {
  const input = await sessionInput($)
  let cwd: string | undefined
  try { cwd = await $.session.cwd() } catch { cwd = undefined }
  const indexed = await runLimpid($, 'limpid-core', ['claude-index'], { stdin: JSON.stringify({ ...input, cwd }), timeoutMs: TIMEOUT_MS })
  if (!indexed) return { text: 'limpid-core was not found' }
  const indexFailure = runFailure('limpid-core', indexed)
  if (indexFailure) return { text: indexFailure }
  const index = indexed.stdout.trim()
  if (!index) return { text: 'limpid-core did not return an index path' }

  const opened = await runLimpid($, 'limpid', ['--turns', index], { timeoutMs: TIMEOUT_MS })
  if (!opened) return { text: 'limpid was not found' }
  const openFailure = runFailure('limpid', opened)
  if (openFailure) return { text: openFailure }
  const note = 'The user opened the Limpid response picker over this conversation. Feedback on a response they pick arrives as its own prompt, linked to that response\'s page.'
  return { context: [note] }
}

export const register: Register = on => {
  on('session.start', async ($, e, next) => {
    await $.command.register({
      name: 'read',
      description: 'Read assistant responses (0 = latest, 1 = previous), a Rust-style range, or pick one (?), in Limpid',
      argumentHint: ARGUMENT_HINT,
    })
    await ensureListener($)
    return next(e)
  })

  // A /clear or an in-process resume fires this too, and the process goes on
  // under another session id with no session.start. Pages opened before it
  // still name the old socket, so its listener stays up and submits into the
  // conversation that follows. Any other end is the process leaving.
  on('session.end', async ($, e, next) => {
    if (e.reason === 'clear' || e.reason === 'resume') {
      feedbackSock = undefined
      return next(e)
    }
    stopListeners()
    return next(e)
  })

  on('command.run', { command: 'read' }, async ($, e) => {
    await ensureListener($)
    const spec = (e.args ?? '').trim() || '0'
    if (spec === PICKER_SPEC) return openPicker($)
    const input = await sessionInput($)
    const rendered = await runLimpid($, 'limpid-core', ['claude', spec], { stdin: JSON.stringify(input), timeoutMs: TIMEOUT_MS })
    if (!rendered) return { text: 'limpid-core was not found' }
    const renderFailure = runFailure('limpid-core', rendered)
    if (renderFailure) return { text: renderFailure }
    const path = rendered.stdout.trim()
    if (!path) return { text: 'limpid-core did not return a page path' }

    const opened = await runLimpid($, 'limpid', ['--source-backed', path], { timeoutMs: TIMEOUT_MS })
    if (!opened) return { text: 'limpid was not found' }
    const openFailure = runFailure('limpid', opened)
    if (openFailure) return { text: openFailure }
    const note = `The user opened limpid page ${path}. Answers and comments arrive complete; only run \`limpid-core feedback ${path}\` if something is unclear.`
    return { context: [note] }
  })
}
