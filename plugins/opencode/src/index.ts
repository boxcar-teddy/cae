/**
 * CAE (Continuous Autonomous Execution) — OpenCode client plugin.
 *
 * The server part of the plugin: it runs inside the OpenCode server and
 * connects the session to the project's CAE controller (design: the
 * repository's docs/opencode-integration-notes.md and specification/).
 *
 * T-025 skeleton: the plugin loads, reports its wiring, and cleans up on
 * unload. The controller client — connect/reconnect with backoff, event
 * forwarding, directive execution (continue / cancel / selectModel /
 * listModels) and the /cae-* in-client commands — lands in T-026..T-031.
 */
import { Plugin } from "@opencode/plugin"

import { PLUGIN_VERSION } from "./version.ts"

export default Plugin.define({
  id: "cae",
  async setup(ctx) {
    const projectDir = ctx.location.project.canonical
    console.log(
      `[cae] plugin v${PLUGIN_VERSION} loaded (OpenCode ${ctx.app.version}) for ${projectDir}`,
    )
    // TODO(T-026): read this project's .cae/controller.json, connect to the
    // controller, register the session, forward events and execute
    // directives. Until then the plugin is inert: it never contacts a
    // controller and never influences execution on its own.
    return () => {
      console.log(`[cae] plugin v${PLUGIN_VERSION} unloaded`)
    }
  },
})