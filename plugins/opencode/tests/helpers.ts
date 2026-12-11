/**
 * Shared test helpers (not a test file — the Node test runner only picks up
 * `*.test.ts`).
 */
import fs from "node:fs"
import os from "node:os"
import path from "node:path"

export const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms))

/** Poll `predicate` until true or the deadline; throws on timeout. */
export async function waitFor(
  what: string,
  predicate: () => boolean,
  timeoutMs = 5_000,
): Promise<void> {
  const deadline = Date.now() + timeoutMs
  while (Date.now() < deadline) {
    if (predicate()) return
    await sleep(15)
  }
  throw new Error(`timed out waiting for: ${what}`)
}

/** A fresh temp directory for `.cae/` fixtures; callers remove it when done. */
export function tempProject(prefix: string): string {
  return fs.mkdtempSync(path.join(os.tmpdir(), prefix))
}

/** Write `.cae/controller.json` pointing at the given port/token. */
export function writeControllerFile(
  projectDir: string,
  port: number,
  token: string,
  pid = process.pid,
): void {
  const caeDir = path.join(projectDir, ".cae")
  fs.mkdirSync(caeDir, { recursive: true })
  fs.writeFileSync(
    path.join(caeDir, "controller.json"),
    JSON.stringify({
      pid,
      port,
      token,
      started_at: new Date().toISOString(),
      controller_version: "0.0.0-test",
    }),
  )
}