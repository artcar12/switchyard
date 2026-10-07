-- opencode 1.18.32, macOS. Same session after turn 2 was interrupted (Esc Esc) while `sleep 30` ran.
-- Last assistant message: time.completed set, finish absent, error.name=MessageAbortedError. Expected: idle (outcome=interrupted).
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
INSERT INTO session (id, project_id, parent_id, slug, directory, title, version, share_url, summary_additions, summary_deletions, summary_files, summary_diffs, revert, permission, time_created, time_updated, time_compacting, time_archived, workspace_id, path, agent, model, cost, tokens_input, tokens_output, tokens_reasoning, tokens_cache_read, tokens_cache_write, metadata) VALUES ('ses_ee8332ecbffeu076APcF1p0Qhk', 'global', NULL, 'eager-tiger', '{{CWD}}', 'Creating hello.txt with echo command', '1.18.32', NULL, 0, 0, 0, NULL, NULL, NULL, 1791400661300, 1791400796413, NULL, NULL, NULL, '{{CWD_REL}}', 'build', '{"id":"big-pickle","providerID":"opencode"}', 0, 23069, 36, 15, 22912, 0, NULL);
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_117ccd1520012et3pRuWm7fVMm', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400661330, 1791400661330, '{"role":"user","time":{"created":1791400661330},"summary":{"diffs":[]},"agent":"build","model":{"providerID":"opencode","modelID":"big-pickle"}}');
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_117ccd173001rQ7pInlSZjYyLu', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400661363, 1791400692908, '{"role":"assistant","time":{"created":1791400661363,"completed":1791400692908},"parentID":"msg_117ccd1520012et3pRuWm7fVMm","modelID":"big-pickle","providerID":"opencode","mode":"build","agent":"build","path":{"cwd":"{{CWD}}","root":"/"},"cost":0,"tokens":{"total":23003,"input":22968,"output":23,"reasoning":12,"cache":{"read":0,"write":0}},"finish":"tool-calls"}');
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_117cd4cb3001vSkYErsQ55vpYp', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400692915, 1791400696568, '{"role":"assistant","time":{"created":1791400692915,"completed":1791400696568},"parentID":"msg_117ccd1520012et3pRuWm7fVMm","modelID":"big-pickle","providerID":"opencode","mode":"build","agent":"build","path":{"cwd":"{{CWD}}","root":"/"},"cost":0,"tokens":{"total":23029,"input":101,"output":13,"reasoning":3,"cache":{"read":22912,"write":0}},"finish":"stop"}');
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_117cee0d00018wrBSdLzyQTEHu', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400796368, 1791400796368, '{"role":"user","time":{"created":1791400796368},"summary":{"diffs":[]},"agent":"build","model":{"providerID":"opencode","modelID":"big-pickle"}}');
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_117cee0ee001H55FVxX0ZaJcGk', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400796398, 1791400824559, '{"role":"assistant","time":{"created":1791400796398,"completed":1791400824559},"error":{"name":"MessageAbortedError","data":{"message":"Aborted"}},"parentID":"msg_117cee0d00018wrBSdLzyQTEHu","modelID":"big-pickle","providerID":"opencode","mode":"build","agent":"build","path":{"cwd":"{{CWD}}","root":"/"},"cost":0,"tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}}}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117ccd155001EZ3QGCGjSjrv5R', 'msg_117ccd1520012et3pRuWm7fVMm', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400661341, 1791400661341, '{"type":"text","text":"Use the bash tool to run exactly: echo hello > hello.txt"}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117cce399001pwOmmwK6KPidBE', 'msg_117ccd173001rQ7pInlSZjYyLu', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400666009, 1791400666009, '{"type":"step-start"}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117cce3a2001YcEoR4245f4XFQ', 'msg_117ccd173001rQ7pInlSZjYyLu', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400666018, 1791400666094, '{"type":"reasoning","text":"The user wants me to run a bash command exactly.","time":{"start":1791400666018,"end":1791400666094}}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117cce3f1001lJ59NB3wEKJPlF', 'msg_117ccd173001rQ7pInlSZjYyLu', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400666097, 1791400692891, '{"type":"tool","callID":"call_3fcc66c5564f4987a40a1bb8","tool":"bash","state":{"status":"completed","input":{"command":"echo hello > hello.txt"},"output":"(no output)","title":"echo hello > hello.txt","metadata":{"output":"(no output)","exit":0,"truncated":false},"time":{"start":1791400666225,"end":1791400692891}}}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117cd4ca2001KUu3dw8zZOUZbm', 'msg_117ccd173001rQ7pInlSZjYyLu', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400692899, 1791400692899, '{"type":"step-finish","reason":"tool-calls","cost":0,"tokens":{"total":23003,"input":22968,"output":23,"reasoning":12,"cache":{"read":0,"write":0}}}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117cd5993001HPh28Jw1iLc8rk', 'msg_117cd4cb3001vSkYErsQ55vpYp', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400696212, 1791400696212, '{"type":"step-start"}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117cd59de001pv8B6HVJnYIwk2', 'msg_117cd4cb3001vSkYErsQ55vpYp', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400696286, 1791400696292, '{"type":"reasoning","text":"Done.","time":{"start":1791400696286,"end":1791400696292}}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117cd59e9001THd6ZGuP8Ga4eD', 'msg_117cd4cb3001vSkYErsQ55vpYp', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400696297, 1791400696548, '{"type":"text","text":"Done \u2014 `hello.txt` created with \"hello\".","time":{"start":1791400696297,"end":1791400696547}}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117cd5ae9001flDJGRrmxfdPQ5', 'msg_117cd4cb3001vSkYErsQ55vpYp', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400696553, 1791400696553, '{"type":"step-finish","reason":"stop","cost":0,"tokens":{"total":23029,"input":101,"output":13,"reasoning":3,"cache":{"read":22912,"write":0}}}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117cee0d2001Qy0TXMHYhksIS2', 'msg_117cee0d00018wrBSdLzyQTEHu', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400796379, 1791400796379, '{"type":"text","text":"Use the bash tool to run exactly: sleep 30 && echo done"}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117cee772001mongOWW8MblLix', 'msg_117cee0ee001H55FVxX0ZaJcGk', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400798066, 1791400798066, '{"type":"step-start"}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117cee7c4001YqKia0h5jC0Gte', 'msg_117cee0ee001H55FVxX0ZaJcGk', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400798149, 1791400798469, '{"type":"reasoning","text":"Run the command. It takes 30 seconds; set timeout appropriately.","time":{"start":1791400798149,"end":1791400798469}}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117cee909001IIH5CXdyQA3sOI', 'msg_117cee0ee001H55FVxX0ZaJcGk', 'ses_ee8332ecbffeu076APcF1p0Qhk', 1791400798473, 1791400824558, '{"type":"tool","callID":"call_a8adb340773d4d5db95cd57a","tool":"bash","state":{"status":"completed","input":{"command":"sleep 30 && echo done","timeout":60000},"output":"(no output)\n\n<shell_metadata>\nUser aborted the command\n</shell_metadata>","title":"sleep 30 && echo done","metadata":{"output":"(no output)\n\n<shell_metadata>\nUser aborted the command\n</shell_metadata>","exit":null,"truncated":false},"time":{"start":1791400798796,"end":1791400824558}}}');
