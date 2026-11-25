/** /read [spec]: pass transcript messages to the Rust reader, then open its page. */
import type { EngineInterface, Register } from 'claude-code'

const ARGUMENT_HINT = '[0 | 0..2 | 1..=3 | 2.. | ..4]'
const TIMEOUT_MS = 30_000

// Binds the wake socket. Each frame is printed with an id and answered only
// after the plugin acknowledges it on a second connection, `{"ack": id, "ok":
// bool}`, once `$.prompt.submit` has accepted or refused the prompt. A frame
// nobody acknowledges is dropped without an answer, so the host reports the
// result as uncertain instead of claiming a prompt that may not exist. A
// listener whose session is gone fails to connect and the host falls back.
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
                    entry["done"].set()
                return
            with lock:
                counter += 1
                ident = str(counter)
                entry = {"done": threading.Event(), "ok": False}
                pending[ident] = entry
            try:
                frame["id"] = ident
                sys.stdout.write(json.dumps(frame) + "\\n")
                sys.stdout.flush()
                confirmed = entry["done"].wait(1.5)
            finally:
                with lock: pending.pop(ident, None)
            if not confirmed: return
            if entry["ok"]: answer(connection, {"ok": True})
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
                entry["done"].set()
            return
        with lock:
            counter += 1
            ident = str(counter)
            entry = {"done": threading.Event(), "ok": False}
            pending[ident] = entry
        try:
            frame["id"] = ident
            sys.stdout.write(json.dumps(frame) + "\\n")
            sys.stdout.flush()
            confirmed = entry["done"].wait(1.5)
        finally:
            with lock: pending.pop(ident, None)
        if not confirmed: return
        if entry["ok"]: answer(handle, {"ok": True})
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
connection.sendall(json.dumps({"ack": sys.argv[2], "ok": sys.argv[3] == "1"}).encode() + b"\\n")
`

const WINDOWS_ACKNOWLEDGER = `
import json, sys
with open(sys.argv[1], 'r+b', buffering=0) as connection:
    connection.write(json.dumps({"ack": sys.argv[2], "ok": sys.argv[3] == "1"}).encode() + b"\\n")
`

let feedbackSock: string | undefined
let listenerSession: string | undefined
let listener: AsyncGenerator<unknown, unknown> | undefined

function stopListener(): void {
  void listener?.return(undefined)
  listener = undefined
  listenerSession = undefined
  feedbackSock = undefined
}

// A /clear ends the session and starts no new one, so /read binds the socket
// for the current session id when the one it has belongs to another.
async function ensureListener($: EngineInterface): Promise<void> {
  let sessionId: string | undefined
  try { sessionId = await $.session.id() } catch { sessionId = undefined }
  if (!sessionId) { stopListener(); return }
  if (listener && listenerSession === sessionId) return
  stopListener()
  const runtime = await $.env.get('XDG_RUNTIME_DIR')
  const home = (await $.env.get('HOME')) ?? '~'
  const windows = (await $.env.get('OS')) === 'Windows_NT'
  const directory = runtime ? `${runtime}/limpid` : `${home}/.cache/limpid/run`
  const socket = windows
    ? `\\\\.\\pipe\\limpid-claude-${sessionId.replace(/[^A-Za-z0-9_.-]/g, '-')}`
    : `${directory}/claude-${sessionId}.sock`
  const stream = $.process.spawn({ argv: ['python3', '-c', windows ? WINDOWS_LISTENER : LISTENER, socket] })
  listener = stream
  listenerSession = sessionId
  feedbackSock = socket
  // Inside herdr-app, Alt-R finds this terminal's session here.
  const terminal = await $.env.get('HC_TERMINAL_ID')
  if (terminal) {
    const record = JSON.stringify({ agent: 'claude', session_id: sessionId })
    void $.process.run(['sh', '-c', 'mkdir -p "$1" && printf %s "$2" > "$1/$3.session"', 'sh', `${home}/.cache/limpid/herdr`, record, terminal]).catch(() => {})
  }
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
    if (listener === stream) {
      listener = undefined
      listenerSession = undefined
      feedbackSock = undefined
    }
  })()
}

// Submit the prompt, then tell the listener how it went. The acknowledgment is
// what lets a remote host report success: without it the listener stays silent.
async function submitAndAcknowledge($: EngineInterface, socket: string, signal: { id?: unknown, message: string }): Promise<void> {
  let accepted = false
  try {
    await $.prompt.submit({ text: signal.message })
    accepted = true
  } catch { accepted = false }
  if (typeof signal.id !== 'string') return
  const acknowledger = socket.startsWith('\\\\.\\pipe\\') ? WINDOWS_ACKNOWLEDGER : ACKNOWLEDGER
  try { await $.process.run(['python3', '-c', acknowledger, socket, signal.id, accepted ? '1' : '0'], { timeoutMs: 5_000 }) } catch { /* the listener reports the lost acknowledgment */ }
}

export const register: Register = on => {
  on('session.start', async ($, e, next) => {
    await $.command.register({
      name: 'read',
      description: 'Read assistant responses (0 = latest, 1 = previous), or a Rust-style range, in Limpid',
      argumentHint: ARGUMENT_HINT,
    })
    await ensureListener($)
    return next(e)
  })

  on('session.end', async ($, e, next) => {
    stopListener()
    return next(e)
  })

  on('command.run', { command: 'read' }, async ($, e) => {
    await ensureListener($)
    const messages = await $.session.messages()
    let model: string | undefined
    try { model = (await $.session.model()) || undefined } catch { model = undefined }
    let sessionId: string | undefined
    try { sessionId = await $.session.id() } catch { sessionId = undefined }
    const home = (await $.env.get('HOME')) ?? '~'
    const spec = (e.args ?? '').trim() || '0'
    const init = { stdin: JSON.stringify({ model, session_id: sessionId, messages, feedback_sock: feedbackSock }), timeoutMs: TIMEOUT_MS }

    let rendered
    try {
      rendered = await $.process.run(['limpid-core', 'claude', spec], init)
    } catch {
      try { rendered = await $.process.run([`${home}/.local/bin/limpid-core`, 'claude', spec], init) }
      catch { return { text: 'limpid-core was not found' } }
    }
    if (rendered.exitCode !== 0) {
      return { text: rendered.stderr.trim().split(/\r?\n/)[0] || `limpid-core exited with ${rendered.exitCode}` }
    }
    const path = rendered.stdout.trim()
    if (!path) return { text: 'limpid-core did not return a page path' }

    let opened
    try { opened = await $.process.run(['limpid', '--source-backed', path], { timeoutMs: TIMEOUT_MS }) }
    catch {
      try { opened = await $.process.run([`${home}/.local/bin/limpid`, '--source-backed', path], { timeoutMs: TIMEOUT_MS }) }
      catch { return { text: 'limpid was not found' } }
    }
    if (opened.exitCode !== 0) return { text: opened.stderr.trim().split(/\r?\n/)[0] || `limpid exited with ${opened.exitCode}` }
    const note = `The user opened limpid page ${path}. Answers and comments arrive complete; only run \`limpid-core feedback ${path}\` if something is unclear.`
    return { context: [note] }
  })
}
