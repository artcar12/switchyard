-- opencode 1.18.32, macOS. Throwaway TUI session: the '!sleep 20' user shell finished. Assistant message completed with finish null and no error.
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
INSERT INTO session (id, project_id, parent_id, slug, directory, title, version, share_url, summary_additions, summary_deletions, summary_files, summary_diffs, revert, permission, time_created, time_updated, time_compacting, time_archived, workspace_id, path, agent, model, cost, tokens_input, tokens_output, tokens_reasoning, tokens_cache_read, tokens_cache_write, metadata) VALUES ('ses_ee7db46d0ffegweXRGIoJo7jTc', 'global', NULL, 'happy-eagle', '{{CWD}}', 'New session - 2026-10-07T20:53:42.319Z', '1.18.32', NULL, 0, 0, 0, NULL, NULL, NULL, 1791406422319, 1791406422319, NULL, NULL, NULL, '{{CWD_REL}}', 'build', '{"id":"big-pickle","providerID":"opencode"}', 0, 0, 0, 0, 0, 0, NULL);
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_11824b94b001S2bbQ0ku6k6vy2', 'ses_ee7db46d0ffegweXRGIoJo7jTc', 1791406422347, 1791406422347, '{"role":"user","time":{"created":1791406422347},"agent":"build","model":{"providerID":"opencode","modelID":"big-pickle"}}');
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_11824b955001iDA7Ufw3aRAFzp', 'ses_ee7db46d0ffegweXRGIoJo7jTc', 1791406422357, 1791406445320, '{"role":"assistant","time":{"created":1791406422357,"completed":1791406445320},"parentID":"msg_11824b94b001S2bbQ0ku6k6vy2","modelID":"big-pickle","providerID":"opencode","mode":"build","agent":"build","path":{"cwd":"{{CWD}}","root":"/"},"cost":0,"tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}}}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_11824b951001yjL76rRCvq8D4N', 'msg_11824b94b001S2bbQ0ku6k6vy2', 'ses_ee7db46d0ffegweXRGIoJo7jTc', 1791406422353, 1791406422353, '{"type":"text","text":"The following tool was executed by the user","synthetic":true}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_11824b959001VntAc3bBcnFq99', 'msg_11824b955001iDA7Ufw3aRAFzp', 'ses_ee7db46d0ffegweXRGIoJo7jTc', 1791406422361, 1791406445325, '{"type":"tool","callID":"01M4C29EASHDNWVYW4P9R97WM8","tool":"bash","state":{"status":"completed","input":{"command":"sleep 20"},"output":"","title":"","metadata":{"output":""},"time":{"start":1791406422360,"end":1791406445320}}}');
INSERT INTO event_sequence (aggregate_id, seq, owner_id) VALUES ('ses_ee7db46d0ffegweXRGIoJo7jTc', 6, NULL);
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_11824b92f0028OEg0Nb3jkSJr3', 'ses_ee7db46d0ffegweXRGIoJo7jTc', 0, 'session.created.1', '{"sessionID":"ses_ee7db46d0ffegweXRGIoJo7jTc","info":{"id":"ses_ee7db46d0ffegweXRGIoJo7jTc","slug":"happy-eagle","projectID":"global","directory":"{{CWD}}","path":"{{CWD_REL}}","cost":0,"tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}},"title":"New session - 2026-10-07T20:53:42.319Z","agent":"build","model":{"id":"big-pickle","providerID":"opencode"},"version":"1.18.32","time":{"created":1791406422319,"updated":1791406422319}}}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_11824b94b0014J2Vst7BAiuBvB', 'ses_ee7db46d0ffegweXRGIoJo7jTc', 1, 'message.updated.1', '{"sessionID":"ses_ee7db46d0ffegweXRGIoJo7jTc","info":{"id":"msg_11824b94b001S2bbQ0ku6k6vy2","sessionID":"ses_ee7db46d0ffegweXRGIoJo7jTc","role":"user","time":{"created":1791406422347},"agent":"build","model":{"providerID":"opencode","modelID":"big-pickle"}}}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_11824b951001UXBak79d0Sq5p8', 'ses_ee7db46d0ffegweXRGIoJo7jTc', 2, 'message.part.updated.1', '{"sessionID":"ses_ee7db46d0ffegweXRGIoJo7jTc","part":{"id":"prt_11824b951001yjL76rRCvq8D4N","sessionID":"ses_ee7db46d0ffegweXRGIoJo7jTc","messageID":"msg_11824b94b001S2bbQ0ku6k6vy2","type":"text","text":"The following tool was executed by the user","synthetic":true},"time":1791406422353}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_11824b9550014sNuDZ3dwICmKi', 'ses_ee7db46d0ffegweXRGIoJo7jTc', 3, 'message.updated.1', '{"sessionID":"ses_ee7db46d0ffegweXRGIoJo7jTc","info":{"id":"msg_11824b955001iDA7Ufw3aRAFzp","sessionID":"ses_ee7db46d0ffegweXRGIoJo7jTc","role":"assistant","time":{"created":1791406422357},"parentID":"msg_11824b94b001S2bbQ0ku6k6vy2","modelID":"big-pickle","providerID":"opencode","mode":"build","agent":"build","path":{"cwd":"{{CWD}}","root":"/"},"cost":0,"tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}}}}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_11824b959001W5g8oYugFGLe6F', 'ses_ee7db46d0ffegweXRGIoJo7jTc', 4, 'message.part.updated.1', '{"sessionID":"ses_ee7db46d0ffegweXRGIoJo7jTc","part":{"id":"prt_11824b959001VntAc3bBcnFq99","sessionID":"ses_ee7db46d0ffegweXRGIoJo7jTc","messageID":"msg_11824b955001iDA7Ufw3aRAFzp","type":"tool","callID":"01M4C29EASHDNWVYW4P9R97WM8","tool":"bash","state":{"status":"running","input":{"command":"sleep 20"},"time":{"start":1791406422360}}},"time":1791406422361}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_118251309001aCbRpiQiR2E7d6', 'ses_ee7db46d0ffegweXRGIoJo7jTc', 5, 'message.updated.1', '{"sessionID":"ses_ee7db46d0ffegweXRGIoJo7jTc","info":{"id":"msg_11824b955001iDA7Ufw3aRAFzp","sessionID":"ses_ee7db46d0ffegweXRGIoJo7jTc","role":"assistant","time":{"created":1791406422357,"completed":1791406445320},"parentID":"msg_11824b94b001S2bbQ0ku6k6vy2","modelID":"big-pickle","providerID":"opencode","mode":"build","agent":"build","path":{"cwd":"{{CWD}}","root":"/"},"cost":0,"tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}}}}');
INSERT INTO event (id, aggregate_id, seq, type, data) VALUES ('evt_11825130e001SZFRmU1JrizPzc', 'ses_ee7db46d0ffegweXRGIoJo7jTc', 6, 'message.part.updated.1', '{"sessionID":"ses_ee7db46d0ffegweXRGIoJo7jTc","part":{"id":"prt_11824b959001VntAc3bBcnFq99","sessionID":"ses_ee7db46d0ffegweXRGIoJo7jTc","messageID":"msg_11824b955001iDA7Ufw3aRAFzp","type":"tool","callID":"01M4C29EASHDNWVYW4P9R97WM8","tool":"bash","state":{"status":"completed","input":{"command":"sleep 20"},"output":"","title":"","metadata":{"output":""},"time":{"start":1791406422360,"end":1791406445320}}},"time":1791406445325}');
