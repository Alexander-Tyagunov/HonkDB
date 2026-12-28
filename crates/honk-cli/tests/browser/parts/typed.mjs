// A command that asks a person at a terminal.

import { execFileSync } from "node:child_process";

import { HONK } from "../chrome.mjs";

/** Types an answer at each question that ends with a colon and a space. */
const TYPE = `
import os, pty, sys
answers = sys.stdin.read().split("\\n")
child, screen = pty.fork()
if child == 0:
    os.execv(sys.argv[1], sys.argv[1:])
said = b""
while True:
    try:
        more = os.read(screen, 1024)
    except OSError:
        break
    if not more:
        break
    said += more
    if said.endswith(b": ") and answers:
        os.write(screen, answers.pop(0).encode() + b"\\n")
        said += b"\\n"
sys.stdout.buffer.write(said)
sys.exit(os.waitstatus_to_exitcode(os.waitpid(child, 0)[1]))
`;

/** Runs `honk` for a person whose home folder is `dir`. */
export function typed(dir, args, answers) {
  const env = { ...process.env, HOME: dir };
  return execFileSync("python3", ["-c", TYPE, HONK, ...args], { cwd: dir, env, input: answers.join("\n"), stdio: ["pipe", "pipe", "pipe"] }).toString();
}
