/**
 * Generated from the authoritative Rust protocol schema.
 * Do not edit by hand; run `npm run generate`.
 */

/**
 * A 64-character lowercase hexadecimal SHA-256 digest.
 */
type Sha256Digest = string;
/**
 * Stable identity of an object in published object storage.
 */
type PublishedObjectId = string;
/**
 * Encryption mode for stored objects.
 */
export type ObjectEncryption = ("none" | "envelope") | "unknown";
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
 * Stable identity of a registered repository in the control plane.
 */
type RepositoryId = string;
/**
 * Lifecycle state of a published object in object storage.
 */
export type ObjectState = "uploading" | "available" | "tombstoned" | "unknown";
/**
 * Stable identity of a paired daemon instance.
 */
type DaemonId = string;

export interface ObjectStorageCatalog {
  complete_upload_request: CompleteUploadRequest;
  encryption: ObjectEncryption;
  object: PublishedObject;
  presigned_download_request: PresignedDownloadRequest;
  presigned_download_response: PresignedDownloadResponse;
  presigned_upload_request: PresignedUploadRequest;
  presigned_upload_response: PresignedUploadResponse;
  state: ObjectState;
}
/**
 * Confirmation that an upload has finished and is ready for verification.
 */
export interface CompleteUploadRequest {
  actual_byte_length: number;
  content_hash: Sha256Digest;
  object_id: PublishedObjectId;
}
/**
 * Published object metadata record.
 */
export interface PublishedObject {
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
 * Request for a presigned download URL.
 */
export interface PresignedDownloadRequest {
  object_id: PublishedObjectId;
}
/**
 * Response containing a presigned download URL.
 */
export interface PresignedDownloadResponse {
  byte_length: number;
  content_hash: Sha256Digest;
  download_url: string;
  expires_at: string;
  headers?: {
    [k: string]: string | undefined;
  };
  media_type: string;
}
/**
 * Request for a presigned upload URL.
 */
export interface PresignedUploadRequest {
  byte_length: number;
  class: PublicationClass;
  content_hash: Sha256Digest;
  encryption?: ObjectEncryption & string;
  media_type: string;
  repository_id?: RepositoryId | null;
}
/**
 * Response containing a presigned direct upload URL and required headers.
 */
export interface PresignedUploadResponse {
  expires_at: string;
  headers?: {
    [k: string]: string | undefined;
  };
  object_id: PublishedObjectId;
  upload_url: string;
}
