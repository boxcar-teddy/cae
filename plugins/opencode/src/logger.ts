/**
 * Minimal logger interface for the plugin. The default implementation
 * writes to the console with a `[cae]` prefix; tests can inject a
 * capturing logger. Keeping this dependency-free avoids pulling OpenCode
 * SDK internals into the client and its tests.
 */

export interface Logger {
  info(message: string): void
  warn(message: string): void
  error(message: string): void
}

const PREFIX = "[cae]"

export const consoleLogger: Logger = {
  info: (message) => console.log(`${PREFIX} ${message}`),
  warn: (message) => console.warn(`${PREFIX} ${message}`),
  error: (message) => console.error(`${PREFIX} ${message}`),
}

/** A logger that discards everything (useful for quiet tests). */
export const silentLogger: Logger = {
  info: () => {},
  warn: () => {},
  error: () => {},
}