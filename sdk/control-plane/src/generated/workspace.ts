/**
 * Generated from the authoritative Rust protocol schema.
 * Do not edit by hand; run `npm run generate`.
 */

/**
 * Stable identity of a human user in the control plane.
 */
type UserId = string;
/**
 * A validated URL-safe slug for teams and workspaces.
 */
export type TeamSlug = string;
/**
 * Stable identity of an organization.
 */
type OrganizationId = string;
/**
 * State of an organization membership.
 */
export type MembershipState = ("invited" | "active" | "suspended") | "unknown";
/**
 * Stable identity of a team (or workspace) within an organization.
 */
type TeamId = string;
/**
 * Stable identity of a workspace within an organization (alias/equivalent to TeamId).
 */
type WorkspaceId = string;

export interface WorkspaceCatalog {
  add_member: AddTeamMemberRequest;
  create_team: CreateTeamRequest;
  membership: OrganizationMembership;
  membership_state: MembershipState;
  team: Team;
  team_member: TeamMember;
  update_team: UpdateTeamRequest;
  workspace: Workspace;
}
/**
 * Add member to team request.
 */
export interface AddTeamMemberRequest {
  user_id: UserId;
}
/**
 * Request to create a new team or workspace.
 */
export interface CreateTeamRequest {
  display_name: string;
  slug: TeamSlug;
}
/**
 * Organization membership binding a user to an organization.
 */
export interface OrganizationMembership {
  created_at: string;
  joined_at?: string | null;
  organization_id: OrganizationId;
  state: MembershipState;
  user_id: UserId;
}
/**
 * Team or workspace entity within an organization.
 */
export interface Team {
  created_at: string;
  display_name: string;
  id: TeamId;
  organization_id: OrganizationId;
  slug: TeamSlug;
}
/**
 * Team member association.
 */
export interface TeamMember {
  joined_at: string;
  team_id: TeamId;
  user_id: UserId;
}
/**
 * Request to update an existing team or workspace.
 */
export interface UpdateTeamRequest {
  display_name?: string | null;
}
/**
 * Workspace projection (representing team / workspace environment).
 */
export interface Workspace {
  created_at: string;
  display_name: string;
  id: WorkspaceId;
  organization_id: OrganizationId;
  slug: TeamSlug;
}
