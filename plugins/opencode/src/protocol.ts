/**
 * TypeScript mirror of the CAE client integration interface.
 *
 * Mirrors `crates/cae-protocol` (the authoritative Rust definitions):
 * JSON-RPC 2.0 over newline-delimited TCP, snake_case on the wire.
 * Only the client-facing surface is mirrored here (register/events/
 * reports/directives + `.cae/controller.json`); the operator `ctl.*`
 * types are the CLI's concern and are not needed by the plugin.
 *
 * If the Rust protocol changes, change it here in the same commit.
 */

/** Protocol version the plugin speaks; must match cae-protocol PROTOCOL_VERSION. */
export const PROTOCOL_VERSION = 1

/** JSON-RPC error codes (mirrors cae-protocol::rpc). */
export const RPC_ERROR = {
  PARSE_ERROR: -32700,
  INVALID_REQUEST: -32600,
  METHOD_NOT_FOUND: -32601,
  INVALID_PARAMS: -32602,
  INTERNAL_ERROR: -32603,
  UNAUTHORIZED: -32001,
  PROTOCOL_MISMATCH: -32002,
  STATE_CONFLICT: -32003,
  MODEL_NOT_FOUND: -32004,
  CAPABILITY_UNSUPPORTED: -32005,
} as const

// ---------------------------------------------------------------------------
// Envelopes
// ---------------------------------------------------------------------------

export interface RpcRequest {
  jsonrpc: "2.0"
  id: number
  method: string
  params?: unknown
}

export interface RpcError {
  code: number
  message: string
  data?: unknown
}

export interface RpcResponse {
  jsonrpc: "2.0"
  id: number | null
  result?: unknown
  error?: RpcError
}

/** Anything received on the wire: a request (directive), response, or junk. */
export type IncomingMessage =
  | (RpcRequest & { method: string })
  | (RpcResponse & { id?: number | null })

// ---------------------------------------------------------------------------
// Shared vocabulary
// ---------------------------------------------------------------------------

/** What the plugin says it can do; the controller adapts to missing flags. */
export interface Capabilities {
  /** Accept `client.continue` directives (automatic continuation). */
  continuation: boolean
  /** Support `client.cancel` (native interruption of active execution). */
  cancellation: boolean
  /** Support `client.selectModel` (model switching). */
  model_switch: boolean
  /** Support `client.listModels` (availability verification). */
  model_list: boolean
  /** Report pending user approvals via events. */
  approval_state: boolean
  /** Offer in-client user commands routed to the controller. */
  in_client_commands: boolean
  /** Report task progress / completion via `client.report`. */
  task_reporting: boolean
}

/** A reference to a model, optionally via a registry alias. */
export interface ModelRef {
  provider_id: string
  model_id: string
  alias?: string
  display_name?: string
}

/** A model as reported by a client (client-specific identifiers). */
export interface RemoteModel {
  provider_id: string
  model_id: string
  name?: string
}

// ---------------------------------------------------------------------------
// client.register (client -> controller)
// ---------------------------------------------------------------------------

export interface RegisterParams {
  protocol_version: number
  /** Token from `.cae/controller.json`; authenticates this connection. */
  token: string
  /** Plugin family, e.g. "opencode". */
  client_id: string
  client_version?: string
  plugin_version?: string
  /** Unique per plugin instance; used to detect stale registrations. */
  instance_id: string
  project_dir: string
  session_id?: string
  session_title?: string
  capabilities: Capabilities
}

export interface RegisterResult {
  accepted: boolean
  controller_version: string
  protocol_version: number
  /** Echo of the client-supplied session binding (may be unset). */
  session_id?: string
  /** Human-readable notes (e.g. disabled features due to missing capabilities). */
  notes: string[]
}

// ---------------------------------------------------------------------------
// client.event / client.report (client -> controller, notifications)
// ---------------------------------------------------------------------------

/** Events a client reports to the controller (wire: tagged by `kind`). */
export type ClientEvent =
  | { kind: "session_idle" }
  | { kind: "execution_started" }
  | { kind: "execution_succeeded" }
  | { kind: "execution_failed"; error?: string | null }
  | { kind: "execution_interrupted" }
  | { kind: "permission_asked"; pending: number }
  | { kind: "permission_resolved"; pending: number }
  | { kind: "model_selected"; provider_id: string; model_id: string }
  | { kind: "session_activity" }

/** Wire shape of an event notification (EventParams flattened). */
export type EventParams = ClientEvent & {
  instance_id: string
  session_id: string
}

/** Client-reported task lifecycle information (wire: tagged by `kind`). */
export type ClientReport =
  | { kind: "task_completed"; task: string }
  | { kind: "task_blocked"; task: string; reason: string }
  | { kind: "progress"; note: string }

/** Wire shape of a report notification (ReportParams flattened). */
export type ReportParams = ClientReport & {
  instance_id: string
  session_id: string
}

// ---------------------------------------------------------------------------
// Directives (controller -> client), JSON-RPC requests
// ---------------------------------------------------------------------------

/** `client.continue` — submit a continuation prompt for the session. */
export interface ContinueParams {
  session_id: string
  /** The full prompt text to submit. */
  prompt: string
  /** Task id this continuation targets, if any. */
  task?: string | null
  /** 1-based attempt counter for this task (retry accounting). */
  attempt: number
}

export interface ContinueResult {
  accepted: boolean
  detail?: string
}

/** `client.cancel` — cancel active execution immediately. */
export interface CancelParams {
  session_id: string
  reason: string
}

export interface CancelResult {
  /** True when the client actually interrupted something running. */
  interrupted: boolean
  /** Operations the client could not cancel (empty when fully cancelled). */
  active_operations: string[]
  note?: string
}

/** `client.selectModel` — activate a model for the session. */
export interface SelectModelParams {
  session_id: string
  provider_id: string
  model_id: string
  alias?: string
}

export interface SelectModelResult {
  activated: boolean
  detail?: string
}

/** `client.listModels` — available models snapshot. */
export interface ListModelsResult {
  models: RemoteModel[]
}

/** `client.getStatus` — client-side execution status. */
export interface RemoteStatus {
  /** True while an execution turn is in progress. */
  busy: boolean
  /** Number of pending user approvals. */
  pending_approvals: number
  /** RFC 3339 timestamp of last observed activity, if known. */
  last_activity?: string | null
  detail?: string
}

/** `client.ping` — liveness probe (the protocol's heartbeat). */
export interface PingResult {
  pong: boolean
  instance_id: string
  session_id?: string | null
}

// ---------------------------------------------------------------------------
// .cae/controller.json (written by the live controller)
// ---------------------------------------------------------------------------

export interface ControllerInfo {
  pid: number
  port: number
  token: string
  started_at: string
  controller_version: string
}

// ---------------------------------------------------------------------------
// Operator results (ctl.* — issued by in-client commands, T-031).
// Mirrors cae-protocol messages.rs AckResult / HaltResult / StatusResult;
// only the fields the commands display are typed, and every field is treated
// as potentially missing when formatting.
// ---------------------------------------------------------------------------

/** Response to `ctl.stop` (Rust: AckResult). */
export interface CtlAckResult {
  state: string
  detail: string
}

/** Response to `ctl.halt` (Rust: HaltResult). */
export interface CtlHaltResult {
  state: string
  /** null/missing when there was nothing active to cancel or no client. */
  interrupted?: boolean | null
  active_operations?: string[]
  detail: string
}

/** Response to `ctl.status` (Rust: StatusResult); display-relevant subset. */
export interface CtlStatusResult {
  state: string
  state_reason?: string
  state_since?: string
  stop_requested?: boolean
  halt_requested?: boolean
  client?: { client_id?: string; session_id?: string | null } | null
  current_task?: string | null
  last_completed_task?: string | null
  tasks_total?: number
  tasks_done?: number
  next_task?: string | null
  pending_commands?: string[]
  blockers?: Array<{ reason?: string } | string>
  continuation_count?: number
  no_progress_count?: number
  failure_count?: number
}