-- opencode 1.18.32, macOS. SYNTHESIZED: throwaway 'opencode run' session (empty git repo, project global) cut after the assistant message was created, then the
-- assistant message was given the APIError shape seen in 9 real messages (keys name/data.{message,statusCode,isRetryable,responseHeaders,responseBody,metadata}; no finish; no parts).
-- Tables, DDL and indexes copied verbatim from opencode.db; rows scrubbed ({{CWD}}, {{HOME}}, {{USER}}).
CREATE TABLE `project` (
	`id` text PRIMARY KEY,
	`worktree` text NOT NULL,
	`vcs` text,
	`name` text,
	`icon_url` text,
	`icon_color` text,
	`time_created` integer NOT NULL,
	`time_updated` integer NOT NULL,
	`time_initialized` integer,
	`sandboxes` text NOT NULL
, `commands` text, `icon_url_override` text);
CREATE TABLE `session` (
	`id` text PRIMARY KEY,
	`project_id` text NOT NULL,
	`parent_id` text,
	`slug` text NOT NULL,
	`directory` text NOT NULL,
	`title` text NOT NULL,
	`version` text NOT NULL,
	`share_url` text,
	`summary_additions` integer,
	`summary_deletions` integer,
	`summary_files` integer,
	`summary_diffs` text,
	`revert` text,
	`permission` text,
	`time_created` integer NOT NULL,
	`time_updated` integer NOT NULL,
	`time_compacting` integer,
	`time_archived` integer, `workspace_id` text, `path` text, `agent` text, `model` text, `cost` real DEFAULT 0 NOT NULL, `tokens_input` integer DEFAULT 0 NOT NULL, `tokens_output` integer DEFAULT 0 NOT NULL, `tokens_reasoning` integer DEFAULT 0 NOT NULL, `tokens_cache_read` integer DEFAULT 0 NOT NULL, `tokens_cache_write` integer DEFAULT 0 NOT NULL, `metadata` text,
	CONSTRAINT `fk_session_project_id_project_id_fk` FOREIGN KEY (`project_id`) REFERENCES `project`(`id`) ON DELETE CASCADE
);
CREATE INDEX `session_project_idx` ON `session` (`project_id`);
CREATE INDEX `session_parent_idx` ON `session` (`parent_id`);
CREATE INDEX `session_workspace_idx` ON `session` (`workspace_id`);
CREATE TABLE `message` (
	`id` text PRIMARY KEY,
	`session_id` text NOT NULL,
	`time_created` integer NOT NULL,
	`time_updated` integer NOT NULL,
	`data` text NOT NULL,
	CONSTRAINT `fk_message_session_id_session_id_fk` FOREIGN KEY (`session_id`) REFERENCES `session`(`id`) ON DELETE CASCADE
);
CREATE INDEX `message_session_time_created_id_idx` ON `message` (`session_id`,`time_created`,`id`);
CREATE TABLE `part` (
	`id` text PRIMARY KEY,
	`message_id` text NOT NULL,
	`session_id` text NOT NULL,
	`time_created` integer NOT NULL,
	`time_updated` integer NOT NULL,
	`data` text NOT NULL,
	CONSTRAINT `fk_part_message_id_message_id_fk` FOREIGN KEY (`message_id`) REFERENCES `message`(`id`) ON DELETE CASCADE
);
CREATE INDEX `part_session_idx` ON `part` (`session_id`);
CREATE INDEX `part_message_id_id_idx` ON `part` (`message_id`,`id`);
CREATE TABLE `event_sequence` (
	`aggregate_id` text PRIMARY KEY,
	`seq` integer NOT NULL
, `owner_id` text);
CREATE TABLE `event` (
	`id` text PRIMARY KEY,
	`aggregate_id` text NOT NULL,
	`seq` integer NOT NULL,
	`type` text NOT NULL,
	`data` text NOT NULL,
	CONSTRAINT `fk_event_aggregate_id_event_sequence_aggregate_id_fk` FOREIGN KEY (`aggregate_id`) REFERENCES `event_sequence`(`aggregate_id`) ON DELETE CASCADE
);
CREATE INDEX `event_aggregate_type_seq_idx` ON `event` (`aggregate_id`,`type`,`seq`);
CREATE UNIQUE INDEX `event_aggregate_seq_idx` ON `event` (`aggregate_id`,`seq`);
INSERT INTO project (id, worktree, vcs, name, icon_url, icon_color, time_created, time_updated, time_initialized, sandboxes, commands, icon_url_override) VALUES ('global', '/', NULL, NULL, NULL, NULL, 1779458034739, 1791404636072, NULL, '[]', NULL, NULL);
INSERT INTO session (id, project_id, parent_id, slug, directory, title, version, share_url, summary_additions, summary_deletions, summary_files, summary_diffs, revert, permission, time_created, time_updated, time_compacting, time_archived, workspace_id, path, agent, model, cost, tokens_input, tokens_output, tokens_reasoning, tokens_cache_read, tokens_cache_write, metadata) VALUES ('ses_ee7f9e2b9ffeTEPYOrXLbqcLcA', 'global', NULL, 'gentle-harbor', '{{CWD}}', 'New session - 2026-10-07T20:20:16.327Z', '1.18.32', NULL, 0, 0, 0, NULL, NULL, '[{"permission":"question","pattern":"*","action":"deny"},{"permission":"plan_enter","pattern":"*","action":"deny"},{"permission":"plan_exit","pattern":"*","action":"deny"}]', 1791404416327, 1791404424114, NULL, NULL, NULL, '', 'plan', '{"id":"big-pickle","providerID":"opencode","variant":"default"}', 0, 0, 0, 0, 0, 0, NULL);
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_118061ebc001M2bRJ9Hk87xvyT', 'ses_ee7f9e2b9ffeTEPYOrXLbqcLcA', 1791404416700, 1791404416700, '{"role":"user","time":{"created":1791404416700},"summary":{"diffs":[]},"agent":"plan","model":{"providerID":"opencode","modelID":"big-pickle"}}');
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_118062482001T2eNmF9U9lPo7O', 'ses_ee7f9e2b9ffeTEPYOrXLbqcLcA', 1791404418178, 1791404419500, '{"role":"assistant","time":{"created":1791404418178,"completed":1791404419500},"parentID":"msg_118061ebc001M2bRJ9Hk87xvyT","modelID":"big-pickle","providerID":"opencode","mode":"plan","agent":"plan","path":{"cwd":"{{CWD}}","root":"{{CWD}}"},"cost":0,"tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}},"error":{"name":"APIError","data":{"message":"Not Found","statusCode":404,"isRetryable":false,"responseHeaders":{"content-type":"application/json"},"responseBody":"{}","metadata":{}}}}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_118061ed8001a2vMtoCiDmC20H', 'msg_118061ebc001M2bRJ9Hk87xvyT', 'ses_ee7f9e2b9ffeTEPYOrXLbqcLcA', 1791404418140, 1791404418140, '{"type":"text","text":"\"Reply with the single word ok.\""}');
INSERT INTO event_sequence (aggregate_id, seq, owner_id) VALUES ('ses_ee7f9e2b9ffeTEPYOrXLbqcLcA', 7, NULL);
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_118061d4b001wMH6T6zelRdeL3', 'ses_ee7f9e2b9ffeTEPYOrXLbqcLcA', 0, 'session.created.1', '{"sessionID":"ses_ee7f9e2b9ffeTEPYOrXLbqcLcA","info":{"id":"ses_ee7f9e2b9ffeTEPYOrXLbqcLcA","slug":"gentle-harbor","projectID":"global","directory":"{{CWD}}","path":"","cost":0,"tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}},"title":"New session - 2026-10-07T20:20:16.327Z","version":"1.18.32","time":{"created":1791404416327,"updated":1791404416327},"permission":[{"permission":"question","pattern":"*","action":"deny"},{"permission":"plan_enter","pattern":"*","action":"deny"},{"permission":"plan_exit","pattern":"*","action":"deny"}]}}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_118061ec2001yMCqypzvP1Fi3T', 'ses_ee7f9e2b9ffeTEPYOrXLbqcLcA', 1, 'session.updated.1', '{"sessionID":"ses_ee7f9e2b9ffeTEPYOrXLbqcLcA","info":{"id":"ses_ee7f9e2b9ffeTEPYOrXLbqcLcA","slug":"gentle-harbor","projectID":"global","directory":"{{CWD}}","path":"","cost":0,"tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}},"title":"New session - 2026-10-07T20:20:16.327Z","agent":"plan","model":{"id":"big-pickle","providerID":"opencode","variant":"default"},"version":"1.18.32","time":{"created":1791404416327,"updated":1791404416700},"permission":[{"permission":"question","pattern":"*","action":"deny"},{"permission":"plan_enter","pattern":"*","action":"deny"},{"permission":"plan_exit","pattern":"*","action":"deny"}]}}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_118061edc001ygInvkmaV5tBRo', 'ses_ee7f9e2b9ffeTEPYOrXLbqcLcA', 2, 'message.updated.1', '{"sessionID":"ses_ee7f9e2b9ffeTEPYOrXLbqcLcA","info":{"id":"msg_118061ebc001M2bRJ9Hk87xvyT","sessionID":"ses_ee7f9e2b9ffeTEPYOrXLbqcLcA","role":"user","time":{"created":1791404416700},"agent":"plan","model":{"providerID":"opencode","modelID":"big-pickle"}}}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_11806245c001so7z9Y4TebViiY', 'ses_ee7f9e2b9ffeTEPYOrXLbqcLcA', 3, 'message.part.updated.1', '{"sessionID":"ses_ee7f9e2b9ffeTEPYOrXLbqcLcA","part":{"id":"prt_118061ed8001a2vMtoCiDmC20H","sessionID":"ses_ee7f9e2b9ffeTEPYOrXLbqcLcA","messageID":"msg_118061ebc001M2bRJ9Hk87xvyT","type":"text","text":"\"Reply with the single word ok.\""},"time":1791404418140}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_118062467001Gyn5dWr5jkfu5y', 'ses_ee7f9e2b9ffeTEPYOrXLbqcLcA', 4, 'session.updated.1', '{"sessionID":"ses_ee7f9e2b9ffeTEPYOrXLbqcLcA","info":{"id":"ses_ee7f9e2b9ffeTEPYOrXLbqcLcA","slug":"gentle-harbor","projectID":"global","directory":"{{CWD}}","path":"","cost":0,"tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}},"title":"New session - 2026-10-07T20:20:16.327Z","agent":"plan","model":{"id":"big-pickle","providerID":"opencode","variant":"default"},"version":"1.18.32","time":{"created":1791404416327,"updated":1791404418149},"permission":[{"permission":"question","pattern":"*","action":"deny"},{"permission":"plan_enter","pattern":"*","action":"deny"},{"permission":"plan_exit","pattern":"*","action":"deny"}]}}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_118062482001dreffzPRWTnXeX', 'ses_ee7f9e2b9ffeTEPYOrXLbqcLcA', 5, 'message.updated.1', '{"sessionID":"ses_ee7f9e2b9ffeTEPYOrXLbqcLcA","info":{"id":"msg_118062482001T2eNmF9U9lPo7O","sessionID":"ses_ee7f9e2b9ffeTEPYOrXLbqcLcA","role":"assistant","time":{"created":1791404418178},"parentID":"msg_118061ebc001M2bRJ9Hk87xvyT","modelID":"big-pickle","providerID":"opencode","mode":"plan","agent":"plan","path":{"cwd":"{{CWD}}","root":"{{CWD}}"},"cost":0,"tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}}}}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_118063bb50011Q4BQadAiNX1rY', 'ses_ee7f9e2b9ffeTEPYOrXLbqcLcA', 6, 'session.updated.1', '{"sessionID":"ses_ee7f9e2b9ffeTEPYOrXLbqcLcA","info":{"id":"ses_ee7f9e2b9ffeTEPYOrXLbqcLcA","slug":"gentle-harbor","projectID":"global","directory":"{{CWD}}","path":"","summary":{"additions":0,"deletions":0,"files":0},"cost":0,"tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}},"title":"New session - 2026-10-07T20:20:16.327Z","agent":"plan","model":{"id":"big-pickle","providerID":"opencode","variant":"default"},"version":"1.18.32","time":{"created":1791404416327,"updated":1791404424114},"permission":[{"permission":"question","pattern":"*","action":"deny"},{"permission":"plan_enter","pattern":"*","action":"deny"},{"permission":"plan_exit","pattern":"*","action":"deny"}]}}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_118063bc8001B3lwPVjzE1dThS', 'ses_ee7f9e2b9ffeTEPYOrXLbqcLcA', 7, 'message.updated.1', '{"sessionID":"ses_ee7f9e2b9ffeTEPYOrXLbqcLcA","info":{"id":"msg_118061ebc001M2bRJ9Hk87xvyT","sessionID":"ses_ee7f9e2b9ffeTEPYOrXLbqcLcA","role":"user","time":{"created":1791404416700},"summary":{"diffs":[]},"agent":"plan","model":{"providerID":"opencode","modelID":"big-pickle"}}}');
