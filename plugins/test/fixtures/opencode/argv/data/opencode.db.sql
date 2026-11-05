-- SYNTHETIC: four sessions for the argv classifier and process pairing cases (no captured content).
-- Schema copied from crates/core/tests/fixtures/opencode/api-error.sql.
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
INSERT INTO project (id, worktree, time_created, time_updated, sandboxes) VALUES ('global', '/', 1791400000000, 1791400000000, '[]');
INSERT INTO session (id, project_id, parent_id, slug, directory, title, version, time_created, time_updated, time_archived) VALUES ('ses_pin', 'global', NULL, 'slug', '{{CASE}}/projects/oc-proj', 'Synthetic ses_pin', '1.18.32', 1791400000000, 1791400001000, NULL);
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_ses_pin_1u', 'ses_pin', 1791400000000, 1791400000000, '{"role":"user","time":{"created":1791400000000}}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_ses_pin_1u', 'msg_ses_pin_1u', 'ses_pin', 1791400000000, 1791400000000, '{"type":"text","text":"Synthetic prompt"}');
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_ses_pin_1a', 'ses_pin', 1791400000010, 1791400000500, '{"role":"assistant","time":{"created":1791400000010,"completed":1791400000500},"parentID":"msg_ses_pin_1u","finish":"stop"}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_ses_pin_1a', 'msg_ses_pin_1a', 'ses_pin', 1791400000020, 1791400000020, '{"type":"text","text":"Synthetic reply"}');
INSERT INTO event_sequence (aggregate_id, seq, owner_id) VALUES ('ses_pin', 3, NULL);
INSERT INTO session (id, project_id, parent_id, slug, directory, title, version, time_created, time_updated, time_archived) VALUES ('ses_other', 'global', NULL, 'slug', '{{CASE}}/projects/other', 'Synthetic ses_other', '1.18.32', 1791400100000, 1791400200000, NULL);
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_ses_other_1u', 'ses_other', 1791400199000, 1791400199000, '{"role":"user","time":{"created":1791400199000}}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_ses_other_1u', 'msg_ses_other_1u', 'ses_other', 1791400199000, 1791400199000, '{"type":"text","text":"Synthetic prompt"}');
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_ses_other_1a', 'ses_other', 1791400199010, 1791400199500, '{"role":"assistant","time":{"created":1791400199010,"completed":1791400199500},"parentID":"msg_ses_other_1u","finish":"stop"}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_ses_other_1a', 'msg_ses_other_1a', 'ses_other', 1791400199020, 1791400199020, '{"type":"text","text":"Synthetic reply"}');
INSERT INTO event_sequence (aggregate_id, seq, owner_id) VALUES ('ses_other', 4, NULL);
INSERT INTO session (id, project_id, parent_id, slug, directory, title, version, time_created, time_updated, time_archived) VALUES ('ses_two_a', 'global', NULL, 'slug', '{{CASE}}/projects/two', 'Synthetic ses_two_a', '1.18.32', 1791400000100, 1791400400000, NULL);
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_ses_two_a_1u', 'ses_two_a', 1791400399000, 1791400399000, '{"role":"user","time":{"created":1791400399000}}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_ses_two_a_1u', 'msg_ses_two_a_1u', 'ses_two_a', 1791400399000, 1791400399000, '{"type":"text","text":"Synthetic prompt"}');
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_ses_two_a_1a', 'ses_two_a', 1791400399010, 1791400399500, '{"role":"assistant","time":{"created":1791400399010,"completed":1791400399500},"parentID":"msg_ses_two_a_1u","finish":"stop"}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_ses_two_a_1a', 'msg_ses_two_a_1a', 'ses_two_a', 1791400399020, 1791400399020, '{"type":"text","text":"Synthetic reply"}');
INSERT INTO event_sequence (aggregate_id, seq, owner_id) VALUES ('ses_two_a', 5, NULL);
INSERT INTO session (id, project_id, parent_id, slug, directory, title, version, time_created, time_updated, time_archived) VALUES ('ses_two_b', 'global', NULL, 'slug', '{{CASE}}/projects/two', 'Synthetic ses_two_b', '1.18.32', 1791400000200, 1791400450000, NULL);
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_ses_two_b_1u', 'ses_two_b', 1791400449000, 1791400449000, '{"role":"user","time":{"created":1791400449000}}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_ses_two_b_1u', 'msg_ses_two_b_1u', 'ses_two_b', 1791400449000, 1791400449000, '{"type":"text","text":"Synthetic prompt"}');
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_ses_two_b_1a', 'ses_two_b', 1791400449010, 1791400449500, '{"role":"assistant","time":{"created":1791400449010,"completed":1791400449500},"parentID":"msg_ses_two_b_1u","finish":"stop"}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_ses_two_b_1a', 'msg_ses_two_b_1a', 'ses_two_b', 1791400449020, 1791400449020, '{"type":"text","text":"Synthetic reply"}');
INSERT INTO event_sequence (aggregate_id, seq, owner_id) VALUES ('ses_two_b', 6, NULL);
