-- opencode 1.18.32, macOS. Throwaway TUI session, turn 1: bash permission prompt on screen. Tool part running, no state.metadata.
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
INSERT INTO project (id, worktree, vcs, name, icon_url, icon_color, time_created, time_updated, time_initialized, sandboxes, commands, icon_url_override) VALUES ('global', '/', NULL, NULL, NULL, NULL, 1779458034739, 1791406632537, NULL, '[]', NULL, NULL);
INSERT INTO session (id, project_id, parent_id, slug, directory, title, version, share_url, summary_additions, summary_deletions, summary_files, summary_diffs, revert, permission, time_created, time_updated, time_compacting, time_archived, workspace_id, path, agent, model, cost, tokens_input, tokens_output, tokens_reasoning, tokens_cache_read, tokens_cache_write, metadata) VALUES ('ses_ee8332ecbffeu076APcF1p0Qhk', 'global', NULL, 'eager-tiger', '{{CWD}}', 'Creating hello.txt with echo command', '1.18.32', NULL, 0, 0, 0, NULL, NULL, NULL, 1791400661300, 1791400661415, NULL, NULL, NULL, '{{CWD_REL}}', 'build', '{"id":"big-pickle","providerID":"opencode"}', 0, 0, 0, 0, 0, 0, NULL);
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_117ccd1520012et3pRuWm7fVMm', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400661330, 1791400661330, '{"role":"user","time":{"created":1791400661330},"summary":{"diffs":[]},"agent":"build","model":{"providerID":"opencode","modelID":"big-pickle"}}');
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_117ccd173001rQ7pInlSZjYyLu', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400661363, 1791400661363, '{"role":"assistant","time":{"created":1791400661363},"parentID":"msg_117ccd1520012et3pRuWm7fVMm","modelID":"big-pickle","providerID":"opencode","mode":"build","agent":"build","path":{"cwd":"{{CWD}}","root":"/"},"cost":0,"tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}}}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117ccd155001EZ3QGCGjSjrv5R', 'msg_117ccd1520012et3pRuWm7fVMm', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400661341, 1791400661341, '{"type":"text","text":"Use the bash tool to run exactly: echo hello > hello.txt"}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117cce399001pwOmmwK6KPidBE', 'msg_117ccd173001rQ7pInlSZjYyLu', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400666009, 1791400666009, '{"type":"step-start"}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117cce3a2001YcEoR4245f4XFQ', 'msg_117ccd173001rQ7pInlSZjYyLu', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400666018, 1791400666094, '{"type":"reasoning","text":"The user wants me to run a bash command exactly.","time":{"start":1791400666018,"end":1791400666094}}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117cce3f1001lJ59NB3wEKJPlF', 'msg_117ccd173001rQ7pInlSZjYyLu', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400666097, 1791400666225, '{"type":"tool","callID":"call_3fcc66c5564f4987a40a1bb8","tool":"bash","state":{"status":"running","input":{"command":"echo hello > hello.txt"},"time":{"start":1791400666225}}}');
INSERT INTO event_sequence (aggregate_id, seq, owner_id) VALUES ('ses_ee8332ecbffeu076APcF1p0Qhk', 12, NULL);
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_117ccd135001mP1AYDIvB2nAje', 'ses_ee8332ecbffeu076APcF1p0Qhk', 0, 'session.created.1', '{"sessionID":"ses_ee8332ecbffeu076APcF1p0Qhk","info":{"id":"ses_ee8332ecbffeu076APcF1p0Qhk","slug":"eager-tiger","projectID":"global","directory":"{{CWD}}","path":"{{CWD_REL}}","cost":0,"tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}},"title":"New session - 2026-10-07T19:17:41.300Z","agent":"build","model":{"id":"big-pickle","providerID":"opencode"},"version":"1.18.32","time":{"created":1791400661300,"updated":1791400661300}}}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_117ccd156001ROo9Bu52gXQRjN', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1, 'message.updated.1', '{"sessionID":"ses_ee8332ecbffeu076APcF1p0Qhk","info":{"id":"msg_117ccd1520012et3pRuWm7fVMm","sessionID":"ses_ee8332ecbffeu076APcF1p0Qhk","role":"user","time":{"created":1791400661330},"agent":"build","model":{"providerID":"opencode","modelID":"big-pickle"}}}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_117ccd15d001jml0Iwy9KSIUXJ', 'ses_ee8332ecbffeu076APcF1p0Qhk', 2, 'message.part.updated.1', '{"sessionID":"ses_ee8332ecbffeu076APcF1p0Qhk","part":{"id":"prt_117ccd155001EZ3QGCGjSjrv5R","sessionID":"ses_ee8332ecbffeu076APcF1p0Qhk","messageID":"msg_117ccd1520012et3pRuWm7fVMm","type":"text","text":"Use the bash tool to run exactly: echo hello > hello.txt"},"time":1791400661341}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_117ccd165001ahK61eFCaljfRV', 'ses_ee8332ecbffeu076APcF1p0Qhk', 3, 'session.updated.1', '{"sessionID":"ses_ee8332ecbffeu076APcF1p0Qhk","info":{"id":"ses_ee8332ecbffeu076APcF1p0Qhk","slug":"eager-tiger","projectID":"global","directory":"{{CWD}}","path":"{{CWD_REL}}","cost":0,"tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}},"title":"New session - 2026-10-07T19:17:41.300Z","agent":"build","model":{"id":"big-pickle","providerID":"opencode"},"version":"1.18.32","time":{"created":1791400661300,"updated":1791400661348}}}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_117ccd173001zm6jXRmDWHhTEf', 'ses_ee8332ecbffeu076APcF1p0Qhk', 4, 'message.updated.1', '{"sessionID":"ses_ee8332ecbffeu076APcF1p0Qhk","info":{"id":"msg_117ccd173001rQ7pInlSZjYyLu","sessionID":"ses_ee8332ecbffeu076APcF1p0Qhk","role":"assistant","time":{"created":1791400661363},"parentID":"msg_117ccd1520012et3pRuWm7fVMm","modelID":"big-pickle","providerID":"opencode","mode":"build","agent":"build","path":{"cwd":"{{CWD}}","root":"/"},"cost":0,"tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}}}}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_117ccd1a8001YCNNZKuHiHsy3d', 'ses_ee8332ecbffeu076APcF1p0Qhk', 5, 'session.updated.1', '{"sessionID":"ses_ee8332ecbffeu076APcF1p0Qhk","info":{"id":"ses_ee8332ecbffeu076APcF1p0Qhk","slug":"eager-tiger","projectID":"global","directory":"{{CWD}}","path":"{{CWD_REL}}","summary":{"additions":0,"deletions":0,"files":0},"cost":0,"tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}},"title":"New session - 2026-10-07T19:17:41.300Z","agent":"build","model":{"id":"big-pickle","providerID":"opencode"},"version":"1.18.32","time":{"created":1791400661300,"updated":1791400661415}}}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_117ccd1b0001MT4mcFGjL72sHi', 'ses_ee8332ecbffeu076APcF1p0Qhk', 6, 'message.updated.1', '{"sessionID":"ses_ee8332ecbffeu076APcF1p0Qhk","info":{"id":"msg_117ccd1520012et3pRuWm7fVMm","sessionID":"ses_ee8332ecbffeu076APcF1p0Qhk","role":"user","time":{"created":1791400661330},"summary":{"diffs":[]},"agent":"build","model":{"providerID":"opencode","modelID":"big-pickle"}}}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_117ccd970001ITllbhG2YXaryE', 'ses_ee8332ecbffeu076APcF1p0Qhk', 7, 'session.updated.1', '{"sessionID":"ses_ee8332ecbffeu076APcF1p0Qhk","info":{"id":"ses_ee8332ecbffeu076APcF1p0Qhk","slug":"eager-tiger","projectID":"global","directory":"{{CWD}}","path":"{{CWD_REL}}","summary":{"additions":0,"deletions":0,"files":0},"cost":0,"tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}},"title":"Creating hello.txt with echo command","agent":"build","model":{"id":"big-pickle","providerID":"opencode"},"version":"1.18.32","time":{"created":1791400661300,"updated":1791400661415}}}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_117cce399001maBu76Ta71fLT8', 'ses_ee8332ecbffeu076APcF1p0Qhk', 8, 'message.part.updated.1', '{"sessionID":"ses_ee8332ecbffeu076APcF1p0Qhk","part":{"id":"prt_117cce399001pwOmmwK6KPidBE","sessionID":"ses_ee8332ecbffeu076APcF1p0Qhk","messageID":"msg_117ccd173001rQ7pInlSZjYyLu","type":"step-start"},"time":1791400666009}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_117cce3a20015qNkEivRPnwEg3', 'ses_ee8332ecbffeu076APcF1p0Qhk', 9, 'message.part.updated.1', '{"sessionID":"ses_ee8332ecbffeu076APcF1p0Qhk","part":{"id":"prt_117cce3a2001YcEoR4245f4XFQ","sessionID":"ses_ee8332ecbffeu076APcF1p0Qhk","messageID":"msg_117ccd173001rQ7pInlSZjYyLu","type":"reasoning","text":"","time":{"start":1791400666018}},"time":1791400666018}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_117cce3ee001Wo4VfaiRXlv700', 'ses_ee8332ecbffeu076APcF1p0Qhk', 10, 'message.part.updated.1', '{"sessionID":"ses_ee8332ecbffeu076APcF1p0Qhk","part":{"id":"prt_117cce3a2001YcEoR4245f4XFQ","sessionID":"ses_ee8332ecbffeu076APcF1p0Qhk","messageID":"msg_117ccd173001rQ7pInlSZjYyLu","type":"reasoning","text":"The user wants me to run a bash command exactly.","time":{"start":1791400666018,"end":1791400666094}},"time":1791400666094}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_117cce3f1001uInHsF6o7wi58V', 'ses_ee8332ecbffeu076APcF1p0Qhk', 11, 'message.part.updated.1', '{"sessionID":"ses_ee8332ecbffeu076APcF1p0Qhk","part":{"id":"prt_117cce3f1001lJ59NB3wEKJPlF","sessionID":"ses_ee8332ecbffeu076APcF1p0Qhk","messageID":"msg_117ccd173001rQ7pInlSZjYyLu","type":"tool","callID":"call_3fcc66c5564f4987a40a1bb8","tool":"bash","state":{"status":"pending","input":{},"raw":""}},"time":1791400666097}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_117cce471001W6GR05RWFaAhMy', 'ses_ee8332ecbffeu076APcF1p0Qhk', 12, 'message.part.updated.1', '{"sessionID":"ses_ee8332ecbffeu076APcF1p0Qhk","part":{"id":"prt_117cce3f1001lJ59NB3wEKJPlF","sessionID":"ses_ee8332ecbffeu076APcF1p0Qhk","messageID":"msg_117ccd173001rQ7pInlSZjYyLu","type":"tool","callID":"call_3fcc66c5564f4987a40a1bb8","tool":"bash","state":{"status":"running","input":{"command":"echo hello > hello.txt"},"time":{"start":1791400666225}}},"time":1791400666225}');
