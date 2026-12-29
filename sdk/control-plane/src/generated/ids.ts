/**
 * Generated from the authoritative Rust protocol schema.
 * Do not edit by hand; run `npm run generate`.
 */

/**
 * Stable identity of an immutable audit record.
 */
export type AuditRecordId = string;
/**
 * Stable identity of a pairing challenge.
 */
export type ChallengeId = string;
/**
 * Distributed correlation identity for tracing actions across daemons and control plane.
 */
export type CorrelationId = string;
/**
 * Stable identity of a paired daemon instance.
 */
export type DaemonId = string;
/**
 * A 64-character lowercase hexadecimal SHA-256 digest representing a repository's
 * cross-machine identity. The control plane never sees local paths.
 */
export type FederatedRepositoryId = string;
/**
 * Stable identity of an RBAC role grant.
 */
export type GrantId = string;
/**
 * Stable identity of a linked external identity (e.g. GitHub, OIDC).
 */
export type IdentityId = string;
/**
 * Stable identity of an organization.
 */
export type OrganizationId = string;
/**
 * Stable identity of an object in published object storage.
 */
export type PublishedObjectId = string;
/**
 * Stable identity of a user refresh token credential.
 */
export type RefreshTokenId = string;
/**
 * Stable identity of a registered repository in the control plane.
 */
export type RepositoryId = string;
/**
 * Stable identity of a remote runner job.
 */
export type RunnerJobId = string;
/**
 * Stable identity of a runner execution lease.
 */
export type RunnerLeaseId = string;
/**
 * A 64-character lowercase hexadecimal SHA-256 digest.
 */
export type Sha256Digest = string;
/**
 * Stable identity of a projected shared session.
 */
export type SharedSessionId = string;
/**
 * Stable identity of a synchronization delta receipt.
 */
export type SyncReceiptId = string;
/**
 * Stable identity of a team (or workspace) within an organization.
 */
export type TeamId = string;
/**
 * Stable identity of a tombstone record.
 */
export type TombstoneId = string;
/**
 * Stable identity of a human user in the control plane.
 */
export type UserId = string;
/**
 * Stable identity of a workload credential.
 */
export type WorkloadCredentialId = string;
/**
 * Stable identity of a workspace within an organization (alias/equivalent to TeamId).
 */
export type WorkspaceId = string;

export interface ControlPlaneIdCatalog {
  audit_record_id: AuditRecordId;
  challenge_id: ChallengeId;
  correlation_id: CorrelationId;
  daemon_id: DaemonId;
  federated_repository_id: FederatedRepositoryId;
  grant_id: GrantId;
  identity_id: IdentityId;
  organization_id: OrganizationId;
  published_object_id: PublishedObjectId;
  refresh_token_id: RefreshTokenId;
  repository_id: RepositoryId;
  runner_job_id: RunnerJobId;
  runner_lease_id: RunnerLeaseId;
  sha256_digest: Sha256Digest;
  shared_session_id: SharedSessionId;
  sync_receipt_id: SyncReceiptId;
  team_id: TeamId;
  timestamp: string;
  tombstone_id: TombstoneId;
  user_id: UserId;
  workload_credential_id: WorkloadCredentialId;
  workspace_id: WorkspaceId;
}

export type Timestamp = ControlPlaneIdCatalog["timestamp"];

export type JsonValue = null | boolean | number | string | JsonValue[] | { [key: string]: JsonValue };
