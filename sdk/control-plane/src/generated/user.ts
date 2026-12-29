/**
 * Generated from the authoritative Rust protocol schema.
 * Do not edit by hand; run `npm run generate`.
 */

/**
 * Stable identity of a linked external identity (e.g. GitHub, OIDC).
 */
type IdentityId = string;
/**
 * Stable identity of an immutable audit record.
 */
type AuditRecordId = string;
/**
 * Supported external authentication identity providers.
 */
export type IdentityProvider = ("github" | "oidc") | "unknown";
/**
 * Stable identity of a human user in the control plane.
 */
type UserId = string;
/**
 * Lifecycle state of a user account.
 */
export type UserState = ("active" | "suspended" | "deleted") | "unknown";

export interface UserCatalog {
  identity: UserIdentity;
  link_request: IdentityLinkRequest;
  link_result: IdentityLinkResult;
  provider: IdentityProvider;
  state: UserState;
  summary: UserSummary;
  update_request: UpdateUserRequest;
  user: User;
}
/**
 * External identity linked to a control-plane user account.
 */
export interface UserIdentity {
  email_at_link?: string | null;
  id: IdentityId;
  issuer: string;
  link_audit_id: AuditRecordId;
  linked_at: string;
  provider: IdentityProvider;
  subject: string;
  user_id: UserId;
}
/**
 * Request to link a new external identity to the current authenticated account.
 */
export interface IdentityLinkRequest {
  auth_code: string;
  code_verifier: string;
  issuer: string;
  provider: IdentityProvider;
  redirect_uri: string;
}
/**
 * Result of an identity linking operation.
 */
export interface IdentityLinkResult {
  identity_id: IdentityId;
  linked_at: string;
  provider: IdentityProvider;
  user_id: UserId;
}
/**
 * Compact user summary for team listings and mentions.
 */
export interface UserSummary {
  display_name: string;
  id: UserId;
  primary_email?: string | null;
  state: UserState;
}
/**
 * Request to update a user's details.
 */
export interface UpdateUserRequest {
  display_name?: string | null;
  primary_email?: string | null;
}
/**
 * User entity in the control plane.
 */
export interface User {
  created_at: string;
  display_name: string;
  id: UserId;
  primary_email?: string | null;
  state: UserState;
  updated_at: string;
}
