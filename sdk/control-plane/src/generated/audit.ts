/**
 * Generated from the authoritative Rust protocol schema.
 * Do not edit by hand; run `npm run generate`.
 */

/**
 * Actor kind responsible for an audited action.
 */
export type AuditActorKind = ("user" | "daemon" | "system") | "unknown";
/**
 * An opaque, stable keyset pagination cursor.
 */
export type PageCursor = string;
/**
 * A 64-character lowercase hexadecimal SHA-256 digest.
 */
type Sha256Digest = string;
/**
 * Distributed correlation identity for tracing actions across daemons and control plane.
 */
type CorrelationId = string;
/**
 * Stable identity of an immutable audit record.
 */
type AuditRecordId = string;
/**
 * Stable identity of an organization.
 */
type OrganizationId = string;

export interface AuditCatalog {
  actor_kind: AuditActorKind;
  query: AuditQuery;
  record: AuditRecord;
}
/**
 * Query parameters for filtering audit logs.
 */
export interface AuditQuery {
  action?: string | null;
  actor_id?: string | null;
  cursor?: PageCursor | null;
  from_time?: string | null;
  limit?: number | null;
  target_id?: string | null;
  target_kind?: string | null;
  to_time?: string | null;
}
/**
 * Immutable audit record with tamper-evident cryptographic hash chaining.
 */
export interface AuditRecord {
  action: string;
  action_digest: Sha256Digest;
  actor_id?: string | null;
  actor_kind: AuditActorKind;
  correlation_id?: CorrelationId | null;
  detail?: JsonValue;
  id: AuditRecordId;
  occurred_at: string;
  organization_id: OrganizationId;
  prev_hash?: Sha256Digest | null;
  record_hash: Sha256Digest;
  target_id: string;
  target_kind: string;
}

type JsonValue = null | boolean | number | string | JsonValue[] | { [key: string]: JsonValue };
