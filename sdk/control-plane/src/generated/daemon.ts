/**
 * Generated from the authoritative Rust protocol schema.
 * Do not edit by hand; run `npm run generate`.
 */

/**
 * A 64-character lowercase hexadecimal SHA-256 digest representing a repository's
 * cross-machine identity. The control plane never sees local paths.
 */
type FederatedRepositoryId = string;
/**
 * Publication class hierarchy. Defines how far data may be synchronized or shared.
 */
type PublicationClass =
  "private-local" | "metadata-shared" | "content-shared" | "organization-knowledge" | "public-marketplace" | "unknown";
/**
 * Stable identity of an organization.
 */
type OrganizationId = string;
/**
 * A 64-character lowercase hexadecimal SHA-256 digest.
 */
type Sha256Digest = string;
/**
 * Stable identity of a paired daemon instance.
 */
type DaemonId = string;
/**
 * Stable identity of a human user in the control plane.
 */
type UserId = string;
/**
 * Lifecycle state of a paired daemon instance.
 */
export type DaemonState = ("pending" | "active" | "revoked" | "expired") | "unknown";

export interface DaemonCatalog {
  consent_manifest: ConsentManifest;
  daemon: Daemon;
  exchange_request: ExchangePairingCodeRequest;
  exchange_response: ExchangePairingCodeResponse;
  initiate_request: InitiatePairingRequest;
  initiate_response: InitiatePairingResponse;
  pairing_challenge: PairingChallenge;
  pairing_scope: PairingScope;
  revoke_request: RevokeDaemonRequest;
  state: DaemonState;
}
/**
 * Consent manifest presented to the human on the local machine during pairing.
 * A cryptographic digest is verified on every reconnection to prevent scope expansion.
 */
export interface ConsentManifest {
  accepts_remote_approvals: boolean;
  accepts_runner_dispatch: boolean;
  allowed_repositories: FederatedRepositoryId[];
  created_at: string;
  endpoint: string;
  expires_at?: string | null;
  max_publication_class: PublicationClass;
  organization_display_name: string;
  organization_id: OrganizationId;
}
/**
 * Registered daemon instance in the control plane.
 */
export interface Daemon {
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
 * Request sent by a daemon to exchange a verified challenge code for permanent credentials.
 */
export interface ExchangePairingCodeRequest {
  challenge_code: string;
  consent_manifest: ConsentManifest;
  daemon_display_name: string;
}
/**
 * Response returned upon successful challenge code exchange.
 */
export interface ExchangePairingCodeResponse {
  access_token: string;
  daemon_id: DaemonId;
  expires_at: string;
  max_publication_class: PublicationClass;
  organization_id: OrganizationId;
  refresh_token: string;
}
/**
 * Request to initiate a new daemon pairing challenge.
 */
export interface InitiatePairingRequest {
  organization_id: OrganizationId;
  requested_scope: PairingScope;
}
/**
 * Scope requested for a daemon pairing challenge.
 */
export interface PairingScope {
  accepts_remote_approvals: boolean;
  accepts_runner_dispatch: boolean;
  max_publication_class: PublicationClass;
  repositories?: FederatedRepositoryId[];
}
/**
 * Response returned when a pairing challenge is created.
 */
export interface InitiatePairingResponse {
  /**
   * Human-friendly pairing code to enter on the daemon CLI or UI.
   */
  challenge_code: string;
  expires_at: string;
  poll_interval_seconds: number;
  /**
   * Direct pairing verification URL.
   */
  verification_uri: string;
}
/**
 * Single-use short-lived pairing challenge initiated by a user.
 */
export interface PairingChallenge {
  code_hash: Sha256Digest;
  consumed_at?: string | null;
  created_at: string;
  daemon_id?: DaemonId | null;
  expires_at: string;
  initiated_by: UserId;
  organization_id: OrganizationId;
  requested_scope: PairingScope;
}
/**
 * Request to revoke a paired daemon instance.
 */
export interface RevokeDaemonRequest {
  daemon_id: DaemonId;
  reason: string;
}
