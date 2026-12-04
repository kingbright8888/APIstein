export interface KV { key: string; value: string; enabled: boolean; desc: string }
export interface AuthDef { type: 'none' | 'bearer' | 'apikey' | 'basic'; token: string; key: string; value: string; location: 'header' | 'query'; username: string; password: string }
export interface BodyReq { mode: 'none' | 'raw' | 'form' | 'urlencoded' | 'binary'; raw: string; raw_type: 'json' | 'xml' | 'text'; form: KV[]; binary_path: string }
export interface Assertion { id: string; name: string; kind: string; target: string; op: string; expected: any; enabled: boolean }
export interface Extractor { id: string; kind: string; source: string; var: string; enabled: boolean }

export interface RequestDef {
  id: string
  folder_id: string | null
  name: string
  method: string
  url: string
  params: KV[]
  headers: KV[]
  auth: AuthDef
  body: BodyReq
  assertions: Assertion[]
  extract: Extractor[]
  description: string
  source_ref: string
  mock_route_id: string | null
  op_key: string
  anomaly_cases: AnomalyCase[]
  stress_config: Record<string, any>
}

export interface AnomalyCase {
  id: string
  group: string
  name: string
  enabled: boolean
  custom?: boolean
  mutation: { kind: string; target: string; value: any }
  expect: Record<string, any>
  concurrency?: number
  barrier_sync?: boolean
  source_dict_id?: string
}

export interface Folder { id: string; parent_id: string | null; name: string; description: string; headers: KV[]; sort: number }
export interface EnvVar { key: string; value: string; secret: boolean }
export interface Environment { id: string; name: string; vars: EnvVar[]; headers: KV[]; is_active: boolean }

export interface ApiParam { name: string; in: string; required: boolean; type: string; default?: any; example?: any; description: string }
export interface ApiOp {
  id: string; module: string; controller: string; method: string; path: string; name: string; summary: string
  doc_source: string; source_ref: string; tags: string[]; params: ApiParam[]
  body: { content_type: string; schema: any; example: any } | null
  auth_required: boolean; auth_scheme: string; success_status: number; response_example: any
  envelope: string; idempotent: boolean; snippet: string; dto_source: string; inferred_req_fields: string[]
  confidence: number; origin: string
}

export interface MockRule {
  id: string; route_id: string; ord: number; name: string; logic: 'AND' | 'OR'
  conditions: { source: string; key: string; op: string; value: string }[]
  headers: KV[]; status: number; body: string
  delay_min: number; delay_max: number; fault_rate: number; fault_status: number
}
export interface MockRoute {
  id: string; service_id: string; name: string; description: string; source_ref: string
  method: string; path: string; enabled: boolean; chaos_preset: string; rules: MockRule[]
}
export interface MockService {
  id: string; name: string; port: number; base_path: string; lan_share: boolean; has_lan_key: boolean
  proxy_enabled: boolean; proxy_upstream: string; running: boolean; active_port: number | null; routes: MockRoute[]
}

export interface HistoryItem {
  id: string; request_id: string | null; request_name: string; method: string; url: string; host: string; path: string
  status: number; dur_ms: number; resp_size: number; run_kind: string; batch_id: string | null; error_category: string
  starred: boolean; archived_folder: string; replay_of: string; error: string; note: string; ts_ms: number; created_at: string; source: string
}

export interface Dataset {
  id: string; name: string; format: string; storage_mode: 'managed' | 'stream_ref'; file_path: string
  size_bytes: number; row_count: number; columns: string[]; sensitive_columns: string[]; sha256: string
}

export interface SendResult {
  history_id: string; status: number; headers: [string, string][]; body: string; body_pretty: string; is_json: boolean
  size: number; dur_ms: number; error: string; error_kind: string; category: string
  assertions: { id: string; name: string; ok: boolean; message: string; actual: any; expected: any }[]
  passed: boolean; extracted: { var: string; ok: boolean; value: any; message?: string }[]; raw_request: string; final_url: string
}

export function blankRequest(): RequestDef {
  return {
    id: '', folder_id: null, name: '', method: 'GET', url: '{{baseUrl}}/', params: [], headers: [],
    auth: { type: 'none', token: '', key: '', value: '', location: 'header', username: '', password: '' },
    body: { mode: 'none', raw: '', raw_type: 'json', form: [], binary_path: '' },
    assertions: [], extract: [], description: '', source_ref: '', mock_route_id: null, op_key: '', anomaly_cases: [], stress_config: {},
  }
}

export function clone<T>(v: T): T {
  return JSON.parse(JSON.stringify(v))
}
