-- Freeze the checkout and effective policy on the first node, including
-- when an older client supplied no explicit repository.
ALTER TABLE workflow_runs ADD COLUMN environment_identity TEXT;

-- The board is a shared agent communication channel. Only the executor can
-- attest to an exported patch, its source attempt and the tree it reproduced.
CREATE TABLE workflow_patch_receipts (
    workflow_run_id TEXT NOT NULL REFERENCES workflow_runs(id) ON DELETE CASCADE,
    node_id TEXT NOT NULL,
    producer_run_id TEXT NOT NULL,
    artifact_id TEXT NOT NULL REFERENCES artifacts(id),
    sha256 TEXT NOT NULL,
    base_commit TEXT NOT NULL,
    final_tree TEXT NOT NULL,
    PRIMARY KEY (workflow_run_id, node_id, producer_run_id)
);
