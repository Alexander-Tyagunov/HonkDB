// Stops the programs of one test run and removes its directories. The run starts this process and
// tells it each program and directory. The standard input closes when the run ends, also when
// somebody kills it, so nothing stays on the disk. It touches only what the run named.

import fs from "node:fs";
import readline from "node:readline";

const programs = new Set();
const dirs = [];

// Ctrl-C in a terminal goes to all processes, and this one still has work then.
for (const signal of ["SIGINT", "SIGTERM", "SIGHUP"]) process.on(signal, () => {});

for await (const line of readline.createInterface({ input: process.stdin })) {
  const { dir, start, stop } = JSON.parse(line);
  if (dir) dirs.push(dir);
  if (start) programs.add(start);
  // The system can give the number of a program that ended to another one.
  if (stop) programs.delete(stop);
}

/** Sends a signal, and returns whether the program still runs. */
function send(pid, signal) {
  try {
    return process.kill(pid, signal);
  } catch {
    return false;
  }
}

for (const pid of programs) send(pid, "SIGTERM");
for (let i = 0; i < 100 && [...programs].some((pid) => send(pid, 0)); i++) {
  if (i === 40) for (const pid of programs) send(pid, "SIGKILL");
  await new Promise((done) => setTimeout(done, 50));
}

/** Chrome has more processes, which can write to its profile for a moment. `maxRetries` of Node only
 *  tries to remove the folder again, and never the new file in it, so this starts from the beginning. */
async function remove(dir) {
  for (let left = 50; ; left--) {
    try {
      return fs.rmSync(dir, { recursive: true, force: true });
    } catch (error) {
      if (!left) throw error;
      await new Promise((done) => setTimeout(done, 100));
    }
  }
}

for (const dir of dirs) await remove(dir);
