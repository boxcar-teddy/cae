/**
 * CAE (Continuous Autonomous Execution) — OpenCode client plugin.
 *
 * The server part of the plugin: it runs inside the OpenCode server and
 * connects the session to the project's CAE controller (design: the
 * repository's docs/opencode-integration-notes.md and specification/).
 *
 * T-026: the controller client lives — connect/reconnect with backoff,
 * token auth from .cae/controller.json, heartbeat (client.ping responder),
 * and the directive dispatch loop. The plugin registers honestly: with no
 * execution features implemented yet (T-027..T-031), it advertises no
 * capabilities, so the controller keeps it connected but dispatches
 * nothing. Event forwarding and directive execution land in later tasks.
 */
import { Plugin } from "@opencode/plugin"

import { PLUGIN_CAPABILITIES } from "./capabilities.ts"
import { ControllerClient } from "./controller-client.ts"
import { PLUGIN_VERSION } from "./version.ts"

export default Plugin.define({
  id: "cae",
  async setup(ctx) {
    const projectDir = ctx.location.project.canonical
    console.log(
      `[cae] plugin v${PLUGIN_VERSION} loaded (OpenCode ${ctx.app.version}) for ${projectDir}`,
    )

    const client = new ControllerClient({
      projectDir,
      clientId: "opencode",
      clientVersion: ctx.app.version,
      pluginVersion: PLUGIN_VERSION,
      capabilities: PLUGIN_CAPABILITIES,
      onRegistered: (result) => {
        // T-027: report the session's current state (ExecutionStarted if
        // active, else SessionIdle) once session identity is bound.
        console.log(
          `[cae] connected to controller v${result.controller_version}` +
            (result.notes.length > 0 ? ` — ${result.notes.join("; ")}` : ""),
        )
      },
      onDisconnected: (reason) => {
        console.log(`[cae] controller connection lost: ${reason}`)
      },
    })
    client.start()

    return () => {
      client.stop()
      console.log(`[cae] plugin v${PLUGIN_VERSION} unloaded`)
    }
  },
})