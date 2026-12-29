/**
 * Generated from the authoritative Rust protocol schema.
 * Do not edit by hand; run `npm run generate`.
 */

/**
 * A 64-character lowercase hexadecimal SHA-256 digest.
 */
type Sha256Digest = string;
/**
 * Actor kind responsible for an audited action.
 */
type AuditActorKind = ("user" | "daemon" | "system") | "unknown";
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
/**
 * An opaque, stable keyset pagination cursor.
 */
type PageCursor = string;
/**
 * Stable identity of a paired daemon instance.
 */
type DaemonId = string;
/**
 * Publication class hierarchy. Defines how far data may be synchronized or shared.
 */
type PublicationClass =
  "private-local" | "metadata-shared" | "content-shared" | "organization-knowledge" | "public-marketplace" | "unknown";
/**
 * Stable identity of a human user in the control plane.
 */
type UserId = string;
/**
 * Lifecycle state of a paired daemon instance.
 */
type DaemonState = ("pending" | "active" | "revoked" | "expired") | "unknown";
/**
 * State of an organization membership.
 */
type MembershipState = ("invited" | "active" | "suspended") | "unknown";
/**
 * A validated URL-safe slug for organizations.
 */
type OrganizationSlug = string;
/**
 * Encryption mode for stored objects.
 */
type ObjectEncryption = ("none" | "envelope") | "unknown";
/**
 * Stable identity of an object in published object storage.
 */
type PublishedObjectId = string;
/**
 * Stable identity of a registered repository in the control plane.
 */
type RepositoryId = string;
/**
 * Lifecycle state of a published object in object storage.
 */
type ObjectState = "uploading" | "available" | "tombstoned" | "unknown";
/**
 * A 64-character lowercase hexadecimal SHA-256 digest representing a repository's
 * cross-machine identity. The control plane never sees local paths.
 */
type FederatedRepositoryId = string;
/**
 * Data sensitivity classification hierarchy.
 */
type DataClassification = "public" | "internal" | "confidential" | "secret" | "unknown";
/**
 * Stable identity of an RBAC role grant.
 */
type GrantId = string;
/**
 * Standard control-plane roles.
 *
 * Ordering is by privilege, ascending, with `Unknown` lowest — but it is
 * implemented via [`ControlPlaneRole::privilege_rank`] rather than derived.
 * `#[serde(other)]` must sit on the **last** variant, while the fail-closed
 * invariant needs `Unknown` to rank **below** every named role; a derived `Ord`
 * cannot satisfy both, and deriving it after moving `Unknown` last would
 * silently invert the ranking into "unknown outranks everything".
 */
type ControlPlaneRole =
  "observer" | "contributor" | "approver" | "maintainer" | "organization-admin" | "unknown";
/**
 * Stable identity of a team (or workspace) within an organization.
 */
type TeamId = string;
/**
 * Stable identity of a projected shared session.
 */
type SharedSessionId = string;
/**
 * Lifecycle state of a shared session projection.
 */
type SharedSessionState = ("running" | "completed" | "failed" | "pending-approval" | "cancelled") | "unknown";
/**
 * Structured payload for stream events.
 */
type StreamEventPayload =
  | (NotificationEvent & {
      type: "notification";
    })
  | (ApprovalRequestEvent & {
      type: "approval-request";
    })
  | (ScheduleTriggerEvent & {
      type: "schedule-trigger";
    })
  | (RunnerStatusEvent & {
      type: "runner-status";
    })
  | (PolicyUpdateEvent & {
      type: "policy-update";
    })
  | (SyncDeltaEvent & {
      type: "sync-delta";
    })
  | {
      type: "unknown";
    };
/**
 * Stable identity of a remote runner job.
 */
type RunnerJobId = string;
/**
 * Kind of delta payload contained in an outbound synchronization batch.
 */
type SyncDeltaKind =
  | (
      | "session-summary"
      | "run-summary"
      | "artifact-summary"
      | "inbox-entry"
      | "graph-batch"
      | "tombstone"
      | "approval-decision"
      | "usage-aggregate"
    )
  | "unknown";
/**
 * The distinct event streams supported by the control plane.
 */
type StreamKind =
  ("notifications" | "approvals" | "schedules" | "runner-events" | "policy") | "sessions" | "sync" | "unknown";
/**
 * Stable identity of a synchronization delta receipt.
 */
type SyncReceiptId = string;
/**
 * A validated URL-safe slug for teams and workspaces.
 */
type TeamSlug = string;
/**
 * Stable identity of a tombstone record.
 */
type TombstoneId = string;
/**
 * Reason for a durable tombstone.
 */
type TombstoneReason = ("deleted" | "narrowed" | "revoked") | "unknown";
/**
 * Lifecycle state of a user account.
 */
type UserState = ("active" | "suspended" | "deleted") | "unknown";

/**
 * Every paginated response the control plane returns. `Page<T>` is generic, so it is
 * unreachable from any other catalog: each list endpoint must be named here explicitly or
 * a client has no type for the envelope it actually receives.
 */
export interface PageCatalog {
  audit_record_page: AuditRecordPage;
  cursor: PageCursor;
  daemon_page: DaemonPage;
  membership_page: OrganizationMembershipPage;
  organization_page: OrganizationSummaryPage;
  published_object_page: PublishedObjectPage;
  repository_page: RepositorySummaryPage;
  request: PageRequest;
  role_grant_page: RoleGrantPage;
  shared_session_page: SharedSessionPage;
  stream_event_page: StreamEventPage;
  sync_receipt_page: SyncReceiptPage;
  team_member_page: TeamMemberPage;
  team_page: TeamPage;
  tombstone_page: TombstonePage;
  user_page: UserSummaryPage;
}
/**
 * Standard paginated response envelope.
 *
 * The schema name is `<T>Page` (e.g. `AuditRecordPage`) rather than schemars' default
 * `Page_for_AuditRecord`, because that default becomes `PageFor_AuditRecord` in the
 * generated TypeScript — a name no client author would type.
 */
export interface AuditRecordPage {
  has_more: boolean;
  items: AuditRecord[];
  next_cursor?: PageCursor | null;
  /**
   * Bounded count computed strictly inside the authorized set.
   */
  total_count?: number | null;
}
/**
 * Immutable audit record with tamper-evident cryptographic hash chaining.
 */
interface AuditRecord {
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
/**
 * Standard paginated response envelope.
 *
 * The schema name is `<T>Page` (e.g. `AuditRecordPage`) rather than schemars' default
 * `Page_for_AuditRecord`, because that default becomes `PageFor_AuditRecord` in the
 * generated TypeScript — a name no client author would type.
 */
export interface DaemonPage {
  has_more: boolean;
  items: Daemon[];
  next_cursor?: PageCursor | null;
  /**
   * Bounded count computed strictly inside the authorized set.
   */
  total_count?: number | null;
}
/**
 * Registered daemon instance in the control plane.
 */
interface Daemon {
  accepts_remote_approvals: boolean;
  accepts_runner_dispatch: boolean;
  consent_manifest_hash: Sha256Digest;
  created_at: string;
  display_name: string;
  id: DaemonId;
  last_seen_at?: string | null;
  max_publication_class: PublicationClass;
  organization_id: OrganizationId;
  paired_at?: string | null;
  paired_by: UserId;
  revoked_at?: string | null;
  state: DaemonState;
}
/**
 * Standard paginated response envelope.
 *
 * The schema name is `<T>Page` (e.g. `AuditRecordPage`) rather than schemars' default
 * `Page_for_AuditRecord`, because that default becomes `PageFor_AuditRecord` in the
 * generated TypeScript — a name no client author would type.
 */
export interface OrganizationMembershipPage {
  has_more: boolean;
  items: OrganizationMembership[];
  next_cursor?: PageCursor | null;
  /**
   * Bounded count computed strictly inside the authorized set.
   */
  total_count?: number | null;
}
/**
 * Organization membership binding a user to an organization.
 */
interface OrganizationMembership {
  created_at: string;
  joined_at?: string | null;
  organization_id: OrganizationId;
  state: MembershipState;
  user_id: UserId;
}
/**
 * Standard paginated response envelope.
 *
 * The schema name is `<T>Page` (e.g. `AuditRecordPage`) rather than schemars' default
 * `Page_for_AuditRecord`, because that default becomes `PageFor_AuditRecord` in the
 * generated TypeScript — a name no client author would type.
 */
export interface OrganizationSummaryPage {
  has_more: boolean;
  items: OrganizationSummary[];
  next_cursor?: PageCursor | null;
  /**
   * Bounded count computed strictly inside the authorized set.
   */
  total_count?: number | null;
}
/**
 * Compact summary of an organization for listings.
 */
interface OrganizationSummary {
  created_at: string;
  display_name: string;
  id: OrganizationId;
  max_publication_class: PublicationClass;
  member_count: number;
  repository_count: number;
  slug: OrganizationSlug;
}
/**
 * Standard paginated response envelope.
 *
 * The schema name is `<T>Page` (e.g. `AuditRecordPage`) rather than schemars' default
 * `Page_for_AuditRecord`, because that default becomes `PageFor_AuditRecord` in the
 * generated TypeScript — a name no client author would type.
 */
export interface PublishedObjectPage {
  has_more: boolean;
  items: PublishedObject[];
  next_cursor?: PageCursor | null;
  /**
   * Bounded count computed strictly inside the authorized set.
   */
  total_count?: number | null;
}
/**
 * Published object metadata record.
 */
interface PublishedObject {
  byte_length: number;
  class: PublicationClass;
  /**
   * Content address (SHA-256 digest of object bytes).
   */
  content_hash: Sha256Digest;
  created_at: string;
  encryption: ObjectEncryption;
  id: PublishedObjectId;
  media_type: string;
  organization_id: OrganizationId;
  repository_id?: RepositoryId | null;
  state: ObjectState;
  uploaded_by_daemon?: DaemonId | null;
}
/**
 * Standard paginated response envelope.
 *
 * The schema name is `<T>Page` (e.g. `AuditRecordPage`) rather than schemars' default
 * `Page_for_AuditRecord`, because that default becomes `PageFor_AuditRecord` in the
 * generated TypeScript — a name no client author would type.
 */
export interface RepositorySummaryPage {
  has_more: boolean;
  items: RepositorySummary[];
  next_cursor?: PageCursor | null;
  /**
   * Bounded count computed strictly inside the authorized set.
   */
  total_count?: number | null;
}
/**
 * Compact repository summary for listings.
 */
interface RepositorySummary {
  created_at: string;
  display_name: string;
  federated_id: FederatedRepositoryId;
  id: RepositoryId;
  max_classification: DataClassification;
  max_publication_class: PublicationClass;
  organization_id: OrganizationId;
  published_object_count: number;
  shared_session_count: number;
}
/**
 * Standard page query request.
 */
export interface PageRequest {
  cursor?: PageCursor | null;
  limit?: number | null;
}
/**
 * Standard paginated response envelope.
 *
 * The schema name is `<T>Page` (e.g. `AuditRecordPage`) rather than schemars' default
 * `Page_for_AuditRecord`, because that default becomes `PageFor_AuditRecord` in the
 * generated TypeScript — a name no client author would type.
 */
export interface RoleGrantPage {
  has_more: boolean;
  items: RoleGrant[];
  next_cursor?: PageCursor | null;
  /**
   * Bounded count computed strictly inside the authorized set.
   */
  total_count?: number | null;
}
/**
 * Role grant record binding a user or team to a role within an organization (and optional repository scope).
 */
interface RoleGrant {
  /**
   * Required for Approver role; optional for others.
   */
  action_scope?: ActionScope | null;
  expires_at?: string | null;
  granted_at: string;
  granted_by: UserId;
  id: GrantId;
  organization_id: OrganizationId;
  /**
   * Optional repository scope (None = organization-wide).
   */
  repository_id?: RepositoryId | null;
  revoked_at?: string | null;
  role: ControlPlaneRole;
  team_id?: TeamId | null;
  /**
   * Exactly one of user_id or team_id must be set.
   */
  user_id?: UserId | null;
}
/**
 * Explicit scope constraints for scoped grants (e.g. Approver role).
 */
interface ActionScope {
  /**
   * Specific action types permitted (e.g. "ExecuteCommand", "WriteFile").
   */
  action_kinds?: string[] | null;
  /**
   * Maximum risk level allowed for auto-delegated approval.
   */
  max_risk_level?: string | null;
  /**
   * Repositories to which this approval grant is restricted.
   */
  repositories?: RepositoryId[] | null;
}
/**
 * Standard paginated response envelope.
 *
 * The schema name is `<T>Page` (e.g. `AuditRecordPage`) rather than schemars' default
 * `Page_for_AuditRecord`, because that default becomes `PageFor_AuditRecord` in the
 * generated TypeScript — a name no client author would type.
 */
export interface SharedSessionPage {
  has_more: boolean;
  items: SharedSession[];
  next_cursor?: PageCursor | null;
  /**
   * Bounded count computed strictly inside the authorized set.
   */
  total_count?: number | null;
}
/**
 * Shared session projection synchronized from a daemon.
 */
interface SharedSession {
  class: PublicationClass;
  daemon_id: DaemonId;
  id: SharedSessionId;
  last_activity_at?: string | null;
  organization_id: OrganizationId;
  remote_session_key: string;
  repository_id: RepositoryId;
  started_at: string;
  state: SharedSessionState;
  /**
   * Only populated at `content-shared` or wider; redacted to `None` below that.
   */
  title?: string | null;
  tombstoned_at?: string | null;
  updated_at: string;
}
/**
 * Standard paginated response envelope.
 *
 * The schema name is `<T>Page` (e.g. `AuditRecordPage`) rather than schemars' default
 * `Page_for_AuditRecord`, because that default becomes `PageFor_AuditRecord` in the
 * generated TypeScript — a name no client author would type.
 */
export interface StreamEventPage {
  has_more: boolean;
  items: StreamEvent[];
  next_cursor?: PageCursor | null;
  /**
   * Bounded count computed strictly inside the authorized set.
   */
  total_count?: number | null;
}
/**
 * Durable event in a resumable stream.
 */
interface StreamEvent {
  created_at: string;
  /**
   * Monotonic log sequence ID serving as resume cursor.
   */
  id: number;
  organization_id: OrganizationId;
  payload: StreamEventPayload;
  repository_id?: RepositoryId | null;
  stream: StreamKind;
}
/**
 * Notification event.
 */
interface NotificationEvent {
  body: string;
  category: string;
  id: string;
  read: boolean;
  title: string;
}
/**
 * Remote approval request delivery event.
 */
interface ApprovalRequestEvent {
  action_digest: Sha256Digest;
  approval_id: string;
  repository_id: RepositoryId;
  requested_action: string;
  risk_level: string;
}
/**
 * Schedule trigger event.
 */
interface ScheduleTriggerEvent {
  schedule_id: string;
  scheduled_time: string;
  target: string;
}
/**
 * Runner execution status event.
 */
interface RunnerStatusEvent {
  attempt: number;
  details?: string | null;
  job_id: RunnerJobId;
  status: string;
}
/**
 * Organization policy update event.
 */
interface PolicyUpdateEvent {
  max_classification: DataClassification;
  max_publication_class: PublicationClass;
  policy_version: number;
}
/**
 * Redacted synchronization payload replayed to an authorized daemon.
 */
interface SyncDeltaEvent {
  class: PublicationClass;
  delta_kind: SyncDeltaKind;
  payload: JsonValue;
  subject_id: string;
}
/**
 * Standard paginated response envelope.
 *
 * The schema name is `<T>Page` (e.g. `AuditRecordPage`) rather than schemars' default
 * `Page_for_AuditRecord`, because that default becomes `PageFor_AuditRecord` in the
 * generated TypeScript — a name no client author would type.
 */
export interface SyncReceiptPage {
  has_more: boolean;
  items: SyncReceipt[];
  next_cursor?: PageCursor | null;
  /**
   * Bounded count computed strictly inside the authorized set.
   */
  total_count?: number | null;
}
/**
 * Receipt returned by the control plane confirming durable acceptance of a delta.
 */
interface SyncReceipt {
  accepted_at: string;
  /**
   * The class the control plane actually stored, after intersecting the requested class
   * with the daemon's pairing ceiling. May be narrower than the class the daemon sent.
   */
  class: PublicationClass;
  daemon_id: DaemonId;
  daemon_sequence: number;
  delta_kind: SyncDeltaKind;
  /**
   * True when this sequence had already been durably accepted and the delta was replayed.
   */
  duplicate?: boolean;
  id: SyncReceiptId;
  payload_hash: Sha256Digest;
}
/**
 * Standard paginated response envelope.
 *
 * The schema name is `<T>Page` (e.g. `AuditRecordPage`) rather than schemars' default
 * `Page_for_AuditRecord`, because that default becomes `PageFor_AuditRecord` in the
 * generated TypeScript — a name no client author would type.
 */
export interface TeamMemberPage {
  has_more: boolean;
  items: TeamMember[];
  next_cursor?: PageCursor | null;
  /**
   * Bounded count computed strictly inside the authorized set.
   */
  total_count?: number | null;
}
/**
 * Team member association.
 */
interface TeamMember {
  joined_at: string;
  team_id: TeamId;
  user_id: UserId;
}
/**
 * Standard paginated response envelope.
 *
 * The schema name is `<T>Page` (e.g. `AuditRecordPage`) rather than schemars' default
 * `Page_for_AuditRecord`, because that default becomes `PageFor_AuditRecord` in the
 * generated TypeScript — a name no client author would type.
 */
export interface TeamPage {
  has_more: boolean;
  items: Team[];
  next_cursor?: PageCursor | null;
  /**
   * Bounded count computed strictly inside the authorized set.
   */
  total_count?: number | null;
}
/**
 * Team or workspace entity within an organization.
 */
interface Team {
  created_at: string;
  display_name: string;
  id: TeamId;
  organization_id: OrganizationId;
  slug: TeamSlug;
}
/**
 * Standard paginated response envelope.
 *
 * The schema name is `<T>Page` (e.g. `AuditRecordPage`) rather than schemars' default
 * `Page_for_AuditRecord`, because that default becomes `PageFor_AuditRecord` in the
 * generated TypeScript — a name no client author would type.
 */
export interface TombstonePage {
  has_more: boolean;
  items: Tombstone[];
  next_cursor?: PageCursor | null;
  /**
   * Bounded count computed strictly inside the authorized set.
   */
  total_count?: number | null;
}
/**
 * Durable tombstone recording the deletion or revocation of an entity.
 */
interface Tombstone {
  applied_at?: string | null;
  created_at: string;
  id: TombstoneId;
  organization_id: OrganizationId;
  reason: TombstoneReason;
  subject_key: string;
  subject_kind: string;
}
/**
 * Standard paginated response envelope.
 *
 * The schema name is `<T>Page` (e.g. `AuditRecordPage`) rather than schemars' default
 * `Page_for_AuditRecord`, because that default becomes `PageFor_AuditRecord` in the
 * generated TypeScript — a name no client author would type.
 */
export interface UserSummaryPage {
  has_more: boolean;
  items: UserSummary[];
  next_cursor?: PageCursor | null;
  /**
   * Bounded count computed strictly inside the authorized set.
   */
  total_count?: number | null;
}
/**
 * Compact user summary for team listings and mentions.
 */
interface UserSummary {
  display_name: string;
  id: UserId;
  primary_email?: string | null;
  state: UserState;
}

type JsonValue = null | boolean | number | string | JsonValue[] | { [key: string]: JsonValue };
