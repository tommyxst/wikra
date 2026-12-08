export type ClipScope = 'full' | 'selection' | 'url_only'

export type ThemePreference = 'auto' | 'slate' | 'paper'

export interface ExtensionConfig {
  port: number
  token: string
  theme: ThemePreference
  defaultTags: string[]
  silentByDefault: boolean
}

export interface PublicExtensionConfig {
  port: number
  hasToken: boolean
  theme: ThemePreference
  defaultTags: string[]
  silentByDefault: boolean
}

export const DEFAULT_CONFIG: ExtensionConfig = {
  port: 39812,
  token: '',
  theme: 'auto',
  defaultTags: ['clippings'],
  silentByDefault: false,
}

export interface HealthResult {
  reachable: boolean
  paired: boolean
  workspaceOpen: boolean
  boundPort: number | null
  vaultName: string | null
  vaultRoot: string | null
  clipsDir: string | null
}

export interface ExtractionResult {
  ok: boolean
  restricted?: boolean
  restrictedReason?: string
  url: string
  domain: string
  title: string
  author: string | null
  published: string | null
  fullMarkdown: string
  selectionMarkdown: string
  selectionPreview: string
  fullWordCount: number
  selectionWordCount: number
  hasSelection: boolean
}

export interface ClipRequestPayload {
  requestId: string
  url: string
  title: string
  markdown: string
  author: string | null
  published: string | null
  tags: string[]
  note: string | null
  scope: ClipScope
  openWikra: boolean
  expectedVault: string | null
}

export interface ClipReceipt {
  itemId: string
  rawPath: string
  duplicated: boolean
  stubCompleted: boolean
  previousClipDate: string | null
  opened: boolean
  focusDeferredReason: string | null
}

export type ActiveJobStage =
  | 'sending'
  | 'waking'
  | 'waiting_ready'
  | 'replaying'
  | 'succeeded'
  | 'failed'

export interface ActiveClipJob {
  requestId: string
  title: string
  payload: ClipRequestPayload
  stage: ActiveJobStage
  errorCode?: string
  errorMessage?: string
  receipt?: ClipReceipt
  startedAt: number
}

export interface PendingPairSession {
  pairId: string
  code: string
  boundPort: number
  expiresAt: number
}

export interface PairStartResponse {
  ok: boolean
  pairId?: string
  code?: string
  expiresInSec?: number
  boundPort?: number
  errorCode?: string
  errorMessage?: string
}

export interface PairPollResponse {
  ok: boolean
  status?: 'pending' | 'approved' | 'rejected' | 'expired'
  errorCode?: string
  errorMessage?: string
}

export interface SendClipResponse {
  ok: boolean
  receipt?: ClipReceipt
  errorCode?: string
  errorMessage?: string
  wokeWikra?: boolean
}

export type BackgroundMessage =
  | { type: 'GET_CONFIG' }
  | { type: 'SAVE_CONFIG'; patch: Partial<ExtensionConfig> }
  | { type: 'CHECK_HEALTH'; portOverride?: number; tokenOverride?: string }
  | { type: 'START_PAIRING'; portOverride?: number }
  | { type: 'POLL_PAIRING'; pairId: string; port: number }
  | { type: 'GET_PENDING_PAIR' }
  | { type: 'CLEAR_PENDING_PAIR' }
  | { type: 'SEND_CLIP'; payload: ClipRequestPayload }
  | { type: 'GET_ACTIVE_JOB' }
  | { type: 'CLEAR_ACTIVE_JOB'; requestId?: string }
