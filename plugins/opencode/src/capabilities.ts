/**
 * What this plugin version actually implements, declared honestly to the
 * controller at registration. The controller adapts: a missing capability
 * disables the corresponding feature instead of failing.
 *
 * Each flag flips on in the task that implements it — never before.
 * (T-026: connection/auth/heartbeat/dispatch only; nothing is executed yet.)
 */
import type { Capabilities } from "./protocol.ts"

export const PLUGIN_CAPABILITIES: Capabilities = {
  continuation: false, // T-028: continuation execution via ctx.session.prompt
  cancellation: false, // T-029: cancellation via ctx.session.interrupt
  model_switch: false, // T-030: model selection via ctx.session.switchModel
  model_list: false, // T-030: availability via ctx.model.list
  approval_state: true, // T-027: permission.asked/replied event forwarding
  in_client_commands: false, // T-031: /cae-* in-client commands
  task_reporting: false, // later: client.report task lifecycle
}