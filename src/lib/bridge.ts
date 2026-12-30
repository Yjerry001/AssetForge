import { invoke } from '@tauri-apps/api/core'

export type BridgeOperation = 'ping' | 'import' | 'export'

export type BridgeCommand = {
  schemaVersion: '1'
  requestId: string
  operation: BridgeOperation
  [key: string]: unknown
}

export function createBridgeRequestId(operation: BridgeOperation) {
  return `assetforge-${operation}-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`
}

export function registerBridgeRoot(bridgeRoot: string) {
  return invoke<Record<string, unknown>>('register_bridge_root', { bridgeRoot })
}

export function sendBridgeCommand(command: BridgeCommand) {
  return invoke<string>('bridge_send_command', { command })
}

export function readBridgeStatus() {
  return invoke<Record<string, unknown>>('bridge_read_status')
}

export function readBridgeResponse(requestId: string) {
  return invoke<Record<string, unknown> | null>('bridge_read_response', { requestId })
}
