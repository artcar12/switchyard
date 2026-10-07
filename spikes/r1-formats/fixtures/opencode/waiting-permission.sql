-- opencode 1.18.32, macOS. Throwaway TUI session, first turn, bash permission prompt on screen (event rowid cutoff).
-- Expected with a live owning process and no child shell: status=waiting. Same rows with a live child `zsh -c` under the process: busy. No live process: idle (interrupted/crashed turn).
-- Tables and DDL copied verbatim from opencode.db; rows scrubbed ({{CWD}}, {{HOME}}, {{USER}}).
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
CREATE TABLE `message` (
	`id` text PRIMARY KEY,
	`session_id` text NOT NULL,
	`time_created` integer NOT NULL,
	`time_updated` integer NOT NULL,
	`data` text NOT NULL,
	CONSTRAINT `fk_message_session_id_session_id_fk` FOREIGN KEY (`session_id`) REFERENCES `session`(`id`) ON DELETE CASCADE
);
CREATE TABLE `part` (
	`id` text PRIMARY KEY,
	`message_id` text NOT NULL,
	`session_id` text NOT NULL,
	`time_created` integer NOT NULL,
	`time_updated` integer NOT NULL,
	`data` text NOT NULL,
	CONSTRAINT `fk_part_message_id_message_id_fk` FOREIGN KEY (`message_id`) REFERENCES `message`(`id`) ON DELETE CASCADE
);
INSERT INTO project (id, worktree, vcs, name, icon_url, icon_color, time_created, time_updated, time_initialized, sandboxes, commands, icon_url_override) VALUES ('global', '/', NULL, NULL, NULL, NULL, 1779458034739, 1791400939506, NULL, '[]', NULL, NULL);
INSERT INTO session (id, project_id, parent_id, slug, directory, title, version, share_url, summary_additions, summary_deletions, summary_files, summary_diffs, revert, permission, time_created, time_updated, time_compacting, time_archived, workspace_id, path, agent, model, cost, tokens_input, tokens_output, tokens_reasoning, tokens_cache_read, tokens_cache_write, metadata) VALUES ('ses_ee8332ecbffeu076APcF1p0Qhk', 'global', NULL, 'eager-tiger', '{{CWD}}', 'Creating hello.txt with echo command', '1.18.32', NULL, 0, 0, 0, NULL, NULL, NULL, 1791400661300, 1791400661415, NULL, NULL, NULL, '{{CWD_REL}}', 'build', '{"id":"big-pickle","providerID":"opencode"}', 0, 0, 0, 0, 0, 0, NULL);
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_117ccd1520012et3pRuWm7fVMm', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400661330, 1791400661330, '{"role":"user","time":{"created":1791400661330},"summary":{"diffs":[]},"agent":"build","model":{"providerID":"opencode","modelID":"big-pickle"}}');
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_117ccd173001rQ7pInlSZjYyLu', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400661363, 1791400661363, '{"role":"assistant","time":{"created":1791400661363},"parentID":"msg_117ccd1520012et3pRuWm7fVMm","modelID":"big-pickle","providerID":"opencode","mode":"build","agent":"build","path":{"cwd":"{{CWD}}","root":"/"},"cost":0,"tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}}}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117ccd155001EZ3QGCGjSjrv5R', 'msg_117ccd1520012et3pRuWm7fVMm', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400661341, 1791400661341, '{"type":"text","text":"Use the bash tool to run exactly: echo hello > hello.txt"}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117cce399001pwOmmwK6KPidBE', 'msg_117ccd173001rQ7pInlSZjYyLu', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400666009, 1791400666009, '{"type":"step-start"}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117cce3a2001YcEoR4245f4XFQ', 'msg_117ccd173001rQ7pInlSZjYyLu', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400666018, 1791400666094, '{"type":"reasoning","text":"The user wants me to run a bash command exactly.","time":{"start":1791400666018,"end":1791400666094}}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117cce3f1001lJ59NB3wEKJPlF', 'msg_117ccd173001rQ7pInlSZjYyLu', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400666097, 1791400666225, '{"type":"tool","callID":"call_3fcc66c5564f4987a40a1bb8","tool":"bash","state":{"status":"running","input":{"command":"echo hello > hello.txt"},"time":{"start":1791400666225}}}');
