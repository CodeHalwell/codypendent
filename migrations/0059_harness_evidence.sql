-- A correction belongs to the run it was sent to. A finished/unsteerable
-- run leaves the row visible for the normal follow-up path.
ALTER TABLE pending_prompts ADD COLUMN target_run TEXT;

ALTER TABLE execution_observations ADD COLUMN usage_coverage TEXT;
ALTER TABLE execution_observations ADD COLUMN requested_model TEXT;
ALTER TABLE execution_observations ADD COLUMN verification TEXT;
ALTER TABLE execution_observations ADD COLUMN model_version TEXT;
ALTER TABLE model_task_outcomes ADD COLUMN verified INTEGER NOT NULL DEFAULT 0;
-- Only the original, single-attempt facts are safe to attribute retrospectively.
UPDATE execution_observations AS o
   SET (model_id,endpoint,task_class) =
       (SELECT model_id,endpoint,task_class FROM model_task_outcomes WHERE run_id=o.run_id)
 WHERE o.model_id IS NULL AND o.attempt=0 AND o.node_id=''
   AND (SELECT COUNT(*) FROM model_task_outcomes WHERE run_id=o.run_id)=1
   AND (SELECT COUNT(*) FROM execution_observations e WHERE e.run_id=o.run_id)=1;

CREATE TABLE continuation_snapshots (
    session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
    through_seq INTEGER NOT NULL, snapshot TEXT NOT NULL
);
-- Keep per-request subtotals separate from the single billable run total.
CREATE TABLE model_attempts (
    run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    request_no INTEGER NOT NULL, selected_model TEXT NOT NULL,
    serving_model TEXT, endpoint TEXT, task_class TEXT NOT NULL,
    dispatched_at TEXT NOT NULL, outcome TEXT, usage_json TEXT, verification TEXT,
    PRIMARY KEY(run_id, request_no)
);
-- Old success rates measured Finish. Remove only rates learned from those rows.
UPDATE model_profiles AS p SET profile_json = json_set(profile_json, '$.performance.task_class_success',
    COALESCE((SELECT json_group_object(j.key,j.value) FROM json_each(p.profile_json,'$.performance.task_class_success') j
        WHERE NOT EXISTS(SELECT 1 FROM model_task_outcomes t WHERE t.model_id=p.model_id
        AND t.endpoint=p.endpoint AND t.task_class=j.key)), '{}') -> '$')
 WHERE json_valid(profile_json) AND EXISTS(SELECT 1 FROM model_task_outcomes t WHERE t.model_id=p.model_id AND t.endpoint=p.endpoint);
ALTER TABLE model_profiles ADD COLUMN execution_version INTEGER NOT NULL DEFAULT 1;
CREATE TRIGGER version_execution_settings AFTER UPDATE OF profile_json ON model_profiles
WHEN json_extract(OLD.profile_json, '$.execution') IS NOT json_extract(NEW.profile_json, '$.execution')
BEGIN
 UPDATE model_profiles SET execution_version = OLD.execution_version+1
 WHERE model_id=NEW.model_id AND endpoint=NEW.endpoint;
END;
ALTER TABLE eval_suite_reports ADD COLUMN validated_digest TEXT;
ALTER TABLE execution_observations ADD COLUMN settings_digest TEXT;
-- Select the launch cut-off for re-drives without scanning earlier deltas.
CREATE INDEX idx_events_run_started
    ON events (session_id, json_extract(body, '$.run_id'))
    WHERE json_valid(body) AND json_extract(body, '$.type') = 'RunStarted';
ALTER TABLE model_attempts ADD COLUMN settings_digest TEXT;
CREATE INDEX idx_model_attempts_outcomes ON model_attempts(selected_model,endpoint,task_class,outcome);

-- Mark the evaluation cohort when the session is created. Renaming a session
-- later must not import fixtures into production learning or canary traffic.
ALTER TABLE sessions ADD COLUMN evaluation INTEGER NOT NULL DEFAULT 0;
UPDATE sessions SET evaluation = 1 WHERE title LIKE 'eval:%';
CREATE TRIGGER mark_evaluation_session AFTER INSERT ON sessions
WHEN NEW.title LIKE 'eval:%'
BEGIN
 UPDATE sessions SET evaluation=1 WHERE id=NEW.id;
END;
CREATE INDEX idx_verified_tasks ON model_task_outcomes(task_class,model_id,endpoint,success) WHERE verified=1;
