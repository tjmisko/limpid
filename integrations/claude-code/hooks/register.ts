/**
 * /read [spec]: pass transcript messages to the Rust reader, then open its page.
 * /fread: index the whole conversation, then open Limpid's turn picker over it.
 */
import type { EngineInterface, Register } from 'claude-code'

const ARGUMENT_HINT = '[0 | 0..2 | 1..=3 | 2.. | ..4]'
const TIMEOUT_MS = 30_000
// How long a frame waits for its own submit before the plugin acknowledges it
// as queued. It stays well under the listener's 9 s ack wait, which in turn
// stays under the viewer's 10 s send wait.
const QUEUED_ACK_MS = 6_000

// Binds the wake socket. Each frame is printed with an id and answered only
// after the plugin acknowledges it on a second connection, `{"ack": id, "ok":
// bool, "queued": bool}`, once `$.prompt.submit` has accepted or refused the
// prompt, or once the plugin holds it queued behind a running turn. A frame
// nobody acknowledges within 9 s is dropped without an answer, so the host
// reports the result as uncertain instead of claiming a prompt that may not
// exist. A listener whose session is gone fails to connect and the host falls
// back.
const LISTENER = `
import json, os, socket, sys, threading
path = sys.argv[1]
os.makedirs(os.path.dirname(path), mode=0o700, exist_ok=True)
try: os.unlink(path)
except FileNotFoundError: pass
server = socket.socket(socket.AF_UNIX)
server.bind(path)
os.chmod(path, 0o600)
server.listen()
lock = threading.Lock()
pending = {}
counter = 0

def read_line(connection):
    buffer = b""
    while b"\\n" not in buffer:
        chunk = connection.recv(65536)
        if not chunk: return None
        buffer += chunk
    return buffer.split(b"\\n", 1)[0]

def answer(connection, body):
    connection.sendall(json.dumps(body).encode() + b"\\n")

def serve(connection):
    global counter
    with connection:
        connection.settimeout(5)
        try:
            line = read_line(connection)
            if line is None: return
            try: frame = json.loads(line)
            except ValueError: frame = None
            if not isinstance(frame, dict):
                answer(connection, {"ok": False, "error": "malformed frame"})
                return
            if "ack" in frame:
                with lock: entry = pending.get(frame["ack"])
                if entry:
                    entry["ok"] = frame.get("ok") is True
                    entry["queued"] = frame.get("queued") is True
                    entry["done"].set()
                return
            with lock:
                counter += 1
                ident = str(counter)
                entry = {"done": threading.Event(), "ok": False, "queued": False}
                pending[ident] = entry
            try:
                frame["id"] = ident
                sys.stdout.write(json.dumps(frame) + "\\n")
                sys.stdout.flush()
                confirmed = entry["done"].wait(9)
            finally:
                with lock: pending.pop(ident, None)
            if not confirmed: return
            if entry["ok"] and entry["queued"]: answer(connection, {"ok": True, "queued": True})
            elif entry["ok"]: answer(connection, {"ok": True})
            else: answer(connection, {"ok": False, "error": "the agent did not accept the prompt"})
        except OSError: return

while True:
    connection, _ = server.accept()
    threading.Thread(target=serve, args=(connection,), daemon=True).start()
`

const WINDOWS_LISTENER = `
import ctypes, json, sys, threading
from ctypes import wintypes

name = sys.argv[1]
kernel32 = ctypes.WinDLL('kernel32', use_last_error=True)
PIPE_ACCESS_DUPLEX = 0x00000003
PIPE_UNLIMITED_INSTANCES = 255
ERROR_PIPE_CONNECTED = 535
INVALID_HANDLE_VALUE = ctypes.c_void_p(-1).value

kernel32.CreateNamedPipeW.restype = wintypes.HANDLE
kernel32.CreateNamedPipeW.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, wintypes.DWORD, wintypes.DWORD, wintypes.DWORD, wintypes.DWORD, wintypes.LPVOID]
kernel32.ConnectNamedPipe.argtypes = [wintypes.HANDLE, wintypes.LPVOID]
kernel32.DisconnectNamedPipe.argtypes = [wintypes.HANDLE]
kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
kernel32.ReadFile.argtypes = [wintypes.HANDLE, wintypes.LPVOID, wintypes.DWORD, ctypes.POINTER(wintypes.DWORD), wintypes.LPVOID]
kernel32.WriteFile.argtypes = [wintypes.HANDLE, wintypes.LPCVOID, wintypes.DWORD, ctypes.POINTER(wintypes.DWORD), wintypes.LPVOID]

lock = threading.Lock()
pending = {}
counter = 0

def read_line(handle):
    buffer = b""
    while b"\\n" not in buffer:
        chunk = ctypes.create_string_buffer(65536)
        read = wintypes.DWORD()
        if not kernel32.ReadFile(handle, chunk, 65536, ctypes.byref(read), None) or read.value == 0: return None
        buffer += chunk.raw[:read.value]
    return buffer.split(b"\\n", 1)[0]

def answer(handle, body):
    data = json.dumps(body).encode() + b"\\n"
    written = wintypes.DWORD()
    kernel32.WriteFile(handle, data, len(data), ctypes.byref(written), None)

def serve(handle):
    global counter
    try:
        line = read_line(handle)
        if line is None: return
        try: frame = json.loads(line)
        except ValueError: frame = None
        if not isinstance(frame, dict):
            answer(handle, {"ok": False, "error": "malformed frame"})
            return
        if "ack" in frame:
            with lock: entry = pending.get(frame["ack"])
            if entry:
                entry["ok"] = frame.get("ok") is True
                entry["queued"] = frame.get("queued") is True
                entry["done"].set()
            return
        with lock:
            counter += 1
            ident = str(counter)
            entry = {"done": threading.Event(), "ok": False, "queued": False}
            pending[ident] = entry
        try:
            frame["id"] = ident
            sys.stdout.write(json.dumps(frame) + "\\n")
            sys.stdout.flush()
            confirmed = entry["done"].wait(9)
        finally:
            with lock: pending.pop(ident, None)
        if not confirmed: return
        if entry["ok"] and entry["queued"]: answer(handle, {"ok": True, "queued": True})
        elif entry["ok"]: answer(handle, {"ok": True})
        else: answer(handle, {"ok": False, "error": "the agent did not accept the prompt"})
    except OSError: return
    finally:
        kernel32.DisconnectNamedPipe(handle)
        kernel32.CloseHandle(handle)

while True:
    handle = kernel32.CreateNamedPipeW(name, PIPE_ACCESS_DUPLEX, 0, PIPE_UNLIMITED_INSTANCES, 65536, 65536, 0, None)
    if handle in (None, INVALID_HANDLE_VALUE): break
    connected = kernel32.ConnectNamedPipe(handle, None)
    if not connected and ctypes.get_last_error() != ERROR_PIPE_CONNECTED:
        kernel32.CloseHandle(handle)
        continue
    threading.Thread(target=serve, args=(handle,), daemon=True).start()
`

// Tells the listener whether the prompt in frame argv[2] was accepted.
const ACKNOWLEDGER = `
import json, socket, sys
connection = socket.socket(socket.AF_UNIX)
connection.settimeout(2)
connection.connect(sys.argv[1])
connection.sendall(json.dumps({"ack": sys.argv[2], "ok": sys.argv[3] == "1", "queued": sys.argv[4:] == ["queued"]}).encode() + b"\\n")
`

const WINDOWS_ACKNOWLEDGER = `
import json, sys
with open(sys.argv[1], 'r+b', buffering=0) as connection:
    connection.write(json.dumps({"ack": sys.argv[2], "ok": sys.argv[3] == "1", "queued": sys.argv[4:] == ["queued"]}).encode() + b"\\n")
`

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
  const socket = windows
    ? `\\\\.\\pipe\\limpid-claude-${sessionId.replace(/[^A-Za-z0-9_.-]/g, '-')}`
    : `${directory}/claude-${sessionId}.sock`
  const stream = $.process.spawn({ argv: ['python3', '-c', windows ? WINDOWS_LISTENER : LISTENER, socket] })
  const entry: Listener = { stream, socket }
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
    let buffer = ''
    try {
      for await (const chunk of stream) {
        if (chunk.stream !== 'stdout') continue
        buffer += chunk.text
        let newline
        while ((newline = buffer.indexOf('\n')) >= 0) {
          const line = buffer.slice(0, newline)
          buffer = buffer.slice(newline + 1)
          try {
            const signal = JSON.parse(line)
            if (typeof signal.message === 'string') void submitAndAcknowledge($, socket, signal)
          } catch { /* ignore malformed frames */ }
        }
      }
    } catch { /* listener could not start */ }
    if (listeners.get(owner) !== entry) return
    listeners.delete(owner)
    if (feedbackSock === socket) feedbackSock = undefined
  })()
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
  try { return await $.process.run([`${home}/.local/bin/${binary}`, ...args], init) } catch { return undefined }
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
// listener's wait run out and the host fall back to typing a duplicate.
//
// A queued acknowledgment makes the viewer record the page's feedback as
// delivered. When that submit later drops or rejects, the plugin runs
// `limpid-core undeliver PAGE --reason TEXT`, so the page is unsent again and
// the failure is logged. A frame acknowledged `ok:false` needs none of that:
// the viewer already fell back on its side.
async function submitAndAcknowledge($: EngineInterface, socket: string, signal: { id?: unknown, page?: unknown, message: string }): Promise<void> {
  const submitted = enqueueSubmit($, signal.message)
  if (typeof signal.id !== 'string') return
  const deadline = new AbortController()
  // A clock that fails leaves the frame to its submit.
  const waited = $.clock.sleep(QUEUED_ACK_MS, { signal: deadline.signal }).then(() => 'queued' as const, () => submitted)
  const verdict = await Promise.race([submitted, waited])
  deadline.abort()
  const acknowledger = socket.startsWith('\\\\.\\pipe\\') ? WINDOWS_ACKNOWLEDGER : ACKNOWLEDGER
  const refused = verdict !== 'queued' && !verdict.accepted
  const argv = ['python3', '-c', acknowledger, socket, signal.id, refused ? '0' : '1']
  if (verdict === 'queued') argv.push('queued')
  try { await $.process.run(argv, { timeoutMs: 5_000 }) } catch { /* the listener reports the lost acknowledgment */ }
  if (verdict !== 'queued') return
  const late = await submitted
  if (late.accepted) return
  if (typeof signal.page !== 'string' || !signal.page) return
  // Nothing is left to tell when limpid-core is missing or fails.
  await runLimpid($, 'limpid-core', ['undeliver', signal.page, '--reason', late.reason], { timeoutMs: 5_000 })
}

export const register: Register = on => {
  on('session.start', async ($, e, next) => {
    await $.command.register({
      name: 'read',
      description: 'Read assistant responses (0 = latest, 1 = previous), or a Rust-style range, in Limpid',
      argumentHint: ARGUMENT_HINT,
    })
    await $.command.register({
      name: 'fread',
      description: 'Pick a response from this conversation to read in Limpid, with a preview',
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

  // The whole conversation, indexed by limpid-core and shown in Limpid's turn
  // picker; the page for a turn is written only once the user picks it.
  on('command.run', { command: 'fread' }, async ($) => {
    await ensureListener($)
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
  })
}
