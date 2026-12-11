import { execFile } from "node:child_process"
import fs from "node:fs"
import os from "node:os"
import path from "node:path"

/** Run the installed CLI without a shell, scoped to this plugin's project. */
export function runCae(projectDir: string, args: string[]): Promise<string> {
  const defaultDir = process.platform === "win32"
    ? path.join(process.env["LOCALAPPDATA"] ?? path.join(os.homedir(), "AppData", "Local"), "cae", "bin")
    : path.join(os.homedir(), ".local", "bin")
  const installed = path.join(defaultDir, process.platform === "win32" ? "cae.exe" : "cae")
  return new Promise((resolve, reject) => {
    const execute = (executable: string, fallback: boolean): void => {
      execFile(executable, ["--project", projectDir, ...args], {
        timeout: 60_000,
        maxBuffer: 1024 * 1024,
        windowsHide: true,
      }, (error, stdout, stderr) => {
        if (error?.code === "ENOENT" && fallback && fs.existsSync(installed)) {
          execute(installed, false)
          return
        }
        const output = [stdout.trim(), stderr.trim()].filter(Boolean).join("\n")
        if (error !== null && args[0] === "doctor" &&
            (error.code === 1 || error.code === 2) && output !== "") {
          resolve(`${output}\n(exit ${error.code})`)
          return
        }
        if (error !== null) {
          reject(new Error(`${output || error.message} (exit: ${error.code ?? "unknown"})`))
        } else {
          resolve(output || "CAE command completed.")
        }
      })
    }
    execute("cae", true)
  })
}
