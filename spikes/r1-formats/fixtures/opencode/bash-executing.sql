-- opencode 1.18.32, macOS. Throwaway TUI session, turn 1: bash approved and executing (state.metadata.output present).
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
INSERT INTO session (id, project_id, parent_id, slug, directory, title, version, share_url, summary_additions, summary_deletions, summary_files, summary_diffs, revert, permission, time_created, time_updated, time_compacting, time_archived, workspace_id, path, agent, model, cost, tokens_input, tokens_output, tokens_reasoning, tokens_cache_read, tokens_cache_write, metadata) VALUES ('ses_ee7fff2b7ffec3KUxgT7CMk3D0', 'global', NULL, 'sunny-cactus', '{{CWD}}', 'Sleep 40 seconds delay', '1.18.32', NULL, 0, 0, 0, NULL, NULL, NULL, 1791404019017, 1791404019340, NULL, NULL, NULL, '{{CWD_REL}}', 'build', '{"id":"big-pickle","providerID":"opencode"}', 0, 0, 0, 0, 0, 0, NULL);
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_118000d97001FkUs9E7gu4mFar', 'ses_ee7fff2b7ffec3KUxgT7CMk3D0', 1791404019095, 1791404019095, '{"role":"user","time":{"created":1791404019095},"summary":{"diffs":[]},"agent":"build","model":{"providerID":"opencode","modelID":"big-pickle"}}');
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_118000df9001eRdwCNoYqkHZqc', 'ses_ee7fff2b7ffec3KUxgT7CMk3D0', 1791404019193, 1791404019193, '{"role":"assistant","time":{"created":1791404019193},"parentID":"msg_118000d97001FkUs9E7gu4mFar","modelID":"big-pickle","providerID":"opencode","mode":"build","agent":"build","path":{"cwd":"{{CWD}}","root":"/"},"cost":0,"tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}}}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_118000d9f001M7ln1s1yy6hNQz', 'msg_118000d97001FkUs9E7gu4mFar', 'ses_ee7fff2b7ffec3KUxgT7CMk3D0', 1791404019128, 1791404019128, '{"type":"text","text":"Run exactly this one shell command with the bash tool: sleep 40 ; then reply with the single word done."}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_1180077c3001sLR2YpyP0R4SH3', 'msg_118000df9001eRdwCNoYqkHZqc', 'ses_ee7fff2b7ffec3KUxgT7CMk3D0', 1791404046275, 1791404046275, '{"type":"step-start"}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_1180077d4001aiMY5knyJs7Enb', 'msg_118000df9001eRdwCNoYqkHZqc', 'ses_ee7fff2b7ffec3KUxgT7CMk3D0', 1791404046292, 1791404073655, '{"type":"tool","callID":"13ac79f6-7a5a-473d-a883-27f3c9158ca7","tool":"bash","state":{"status":"running","input":{"command":"sleep 40 && echo done"},"metadata":{"output":""},"time":{"start":1791404046330}}}');
INSERT INTO event_sequence (aggregate_id, seq, owner_id) VALUES ('ses_ee7fff2b7ffec3KUxgT7CMk3D0', 11, NULL);
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_118000d4b001ifQBxsxMj5zeNQ', 'ses_ee7fff2b7ffec3KUxgT7CMk3D0', 0, 'session.created.1', '{"sessionID":"ses_ee7fff2b7ffec3KUxgT7CMk3D0","info":{"id":"ses_ee7fff2b7ffec3KUxgT7CMk3D0","slug":"sunny-cactus","projectID":"global","directory":"{{CWD}}","path":"{{CWD_REL}}","cost":0,"tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}},"title":"New session - 2026-10-07T20:13:39.017Z","agent":"build","model":{"id":"big-pickle","providerID":"opencode"},"version":"1.18.32","time":{"created":1791404019017,"updated":1791404019017}}}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_118000da3001N5LmCz1O2wklha', 'ses_ee7fff2b7ffec3KUxgT7CMk3D0', 1, 'message.updated.1', '{"sessionID":"ses_ee7fff2b7ffec3KUxgT7CMk3D0","info":{"id":"msg_118000d97001FkUs9E7gu4mFar","sessionID":"ses_ee7fff2b7ffec3KUxgT7CMk3D0","role":"user","time":{"created":1791404019095},"agent":"build","model":{"providerID":"opencode","modelID":"big-pickle"}}}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_118000db900145Cru0dmh3Oqdu', 'ses_ee7fff2b7ffec3KUxgT7CMk3D0', 2, 'message.part.updated.1', '{"sessionID":"ses_ee7fff2b7ffec3KUxgT7CMk3D0","part":{"id":"prt_118000d9f001M7ln1s1yy6hNQz","sessionID":"ses_ee7fff2b7ffec3KUxgT7CMk3D0","messageID":"msg_118000d97001FkUs9E7gu4mFar","type":"text","text":"Run exactly this one shell command with the bash tool: sleep 40 ; then reply with the single word done."},"time":1791404019128}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_118000dca0014GfbZq4ir3yB69', 'ses_ee7fff2b7ffec3KUxgT7CMk3D0', 3, 'session.updated.1', '{"sessionID":"ses_ee7fff2b7ffec3KUxgT7CMk3D0","info":{"id":"ses_ee7fff2b7ffec3KUxgT7CMk3D0","slug":"sunny-cactus","projectID":"global","directory":"{{CWD}}","path":"{{CWD_REL}}","cost":0,"tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}},"title":"New session - 2026-10-07T20:13:39.017Z","agent":"build","model":{"id":"big-pickle","providerID":"opencode"},"version":"1.18.32","time":{"created":1791404019017,"updated":1791404019143}}}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_118000df9001pFpgeLd2gPhl1e', 'ses_ee7fff2b7ffec3KUxgT7CMk3D0', 4, 'message.updated.1', '{"sessionID":"ses_ee7fff2b7ffec3KUxgT7CMk3D0","info":{"id":"msg_118000df9001eRdwCNoYqkHZqc","sessionID":"ses_ee7fff2b7ffec3KUxgT7CMk3D0","role":"assistant","time":{"created":1791404019193},"parentID":"msg_118000d97001FkUs9E7gu4mFar","modelID":"big-pickle","providerID":"opencode","mode":"build","agent":"build","path":{"cwd":"{{CWD}}","root":"/"},"cost":0,"tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}}}}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_118000e8f001ZJUImweNi3wKdU', 'ses_ee7fff2b7ffec3KUxgT7CMk3D0', 5, 'session.updated.1', '{"sessionID":"ses_ee7fff2b7ffec3KUxgT7CMk3D0","info":{"id":"ses_ee7fff2b7ffec3KUxgT7CMk3D0","slug":"sunny-cactus","projectID":"global","directory":"{{CWD}}","path":"{{CWD_REL}}","summary":{"additions":0,"deletions":0,"files":0},"cost":0,"tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}},"title":"New session - 2026-10-07T20:13:39.017Z","agent":"build","model":{"id":"big-pickle","providerID":"opencode"},"version":"1.18.32","time":{"created":1791404019017,"updated":1791404019340}}}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_118000e9e0015G1S3PFbCVxnwG', 'ses_ee7fff2b7ffec3KUxgT7CMk3D0', 6, 'message.updated.1', '{"sessionID":"ses_ee7fff2b7ffec3KUxgT7CMk3D0","info":{"id":"msg_118000d97001FkUs9E7gu4mFar","sessionID":"ses_ee7fff2b7ffec3KUxgT7CMk3D0","role":"user","time":{"created":1791404019095},"summary":{"diffs":[]},"agent":"build","model":{"providerID":"opencode","modelID":"big-pickle"}}}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_11800512f001hmsC4B1XkqGznV', 'ses_ee7fff2b7ffec3KUxgT7CMk3D0', 7, 'session.updated.1', '{"sessionID":"ses_ee7fff2b7ffec3KUxgT7CMk3D0","info":{"id":"ses_ee7fff2b7ffec3KUxgT7CMk3D0","slug":"sunny-cactus","projectID":"global","directory":"{{CWD}}","path":"{{CWD_REL}}","summary":{"additions":0,"deletions":0,"files":0},"cost":0,"tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}},"title":"Sleep 40 seconds delay","agent":"build","model":{"id":"big-pickle","providerID":"opencode"},"version":"1.18.32","time":{"created":1791404019017,"updated":1791404019340}}}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_1180077c3001841DyJPioO1IyI', 'ses_ee7fff2b7ffec3KUxgT7CMk3D0', 8, 'message.part.updated.1', '{"sessionID":"ses_ee7fff2b7ffec3KUxgT7CMk3D0","part":{"id":"prt_1180077c3001sLR2YpyP0R4SH3","sessionID":"ses_ee7fff2b7ffec3KUxgT7CMk3D0","messageID":"msg_118000df9001eRdwCNoYqkHZqc","type":"step-start"},"time":1791404046275}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_1180077d4001FnEussYNyyNC9T', 'ses_ee7fff2b7ffec3KUxgT7CMk3D0', 9, 'message.part.updated.1', '{"sessionID":"ses_ee7fff2b7ffec3KUxgT7CMk3D0","part":{"id":"prt_1180077d4001aiMY5knyJs7Enb","sessionID":"ses_ee7fff2b7ffec3KUxgT7CMk3D0","messageID":"msg_118000df9001eRdwCNoYqkHZqc","type":"tool","callID":"13ac79f6-7a5a-473d-a883-27f3c9158ca7","tool":"bash","state":{"status":"pending","input":{},"raw":""}},"time":1791404046292}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_1180077fa001w8meFv9iUH4iRH', 'ses_ee7fff2b7ffec3KUxgT7CMk3D0', 10, 'message.part.updated.1', '{"sessionID":"ses_ee7fff2b7ffec3KUxgT7CMk3D0","part":{"id":"prt_1180077d4001aiMY5knyJs7Enb","sessionID":"ses_ee7fff2b7ffec3KUxgT7CMk3D0","messageID":"msg_118000df9001eRdwCNoYqkHZqc","type":"tool","callID":"13ac79f6-7a5a-473d-a883-27f3c9158ca7","tool":"bash","state":{"status":"running","input":{"command":"sleep 40 && echo done"},"time":{"start":1791404046330}}},"time":1791404046330}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_11800e2b8001JKcD0sEJNR3npv', 'ses_ee7fff2b7ffec3KUxgT7CMk3D0', 11, 'message.part.updated.1', '{"sessionID":"ses_ee7fff2b7ffec3KUxgT7CMk3D0","part":{"id":"prt_1180077d4001aiMY5knyJs7Enb","sessionID":"ses_ee7fff2b7ffec3KUxgT7CMk3D0","messageID":"msg_118000df9001eRdwCNoYqkHZqc","type":"tool","callID":"13ac79f6-7a5a-473d-a883-27f3c9158ca7","tool":"bash","state":{"status":"running","input":{"command":"sleep 40 && echo done"},"metadata":{"output":""},"time":{"start":1791404046330}}},"time":1791404073655}');
