-- opencode 1.18.32, macOS. Throwaway TUI session in a git repo (project id = root commit sha) that ran one `task` subagent.
-- Child session has parent_id set; parent tool part state.metadata.sessionId points at it. Final rows. Expected: parent idle (finish=stop), child idle; child hidden from tiles, counts toward parent busy while incomplete.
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
INSERT INTO project (id, worktree, vcs, name, icon_url, icon_color, time_created, time_updated, time_initialized, sandboxes, commands, icon_url_override) VALUES ('c6bd0e59253bd51cd8a384decf45243a33502638', '{{CWD}}', 'git', NULL, NULL, NULL, 1791401666129, 1791401666129, NULL, '[]', NULL, NULL);
INSERT INTO session (id, project_id, parent_id, slug, directory, title, version, share_url, summary_additions, summary_deletions, summary_files, summary_diffs, revert, permission, time_created, time_updated, time_compacting, time_archived, workspace_id, path, agent, model, cost, tokens_input, tokens_output, tokens_reasoning, tokens_cache_read, tokens_cache_write, metadata) VALUES ('ses_ee82335e5ffeRnKNOXpYdS0yPZ', 'c6bd0e59253bd51cd8a384decf45243a33502638', 'ses_ee82371d3ffec3lvOngDfAeHEq', 'kind-knight', '{{CWD}}', 'Reply with ok (@general subagent)', '1.18.32', NULL, 0, 0, 0, NULL, NULL, '[{"permission":"task","pattern":"*","action":"deny"}]', 1791401708059, 1791401712759, NULL, NULL, NULL, '', 'general', '{"id":"big-pickle","providerID":"opencode","variant":"default"}', 0.0, 10814, 3, 8, 10240, 0, NULL);
INSERT INTO session (id, project_id, parent_id, slug, directory, title, version, share_url, summary_additions, summary_deletions, summary_files, summary_diffs, revert, permission, time_created, time_updated, time_compacting, time_archived, workspace_id, path, agent, model, cost, tokens_input, tokens_output, tokens_reasoning, tokens_cache_read, tokens_cache_write, metadata) VALUES ('ses_ee82371d3ffec3lvOngDfAeHEq', 'c6bd0e59253bd51cd8a384decf45243a33502638', NULL, 'sunny-comet', '{{CWD}}', 'Task subagent reply check', '1.18.32', NULL, 0, 0, 0, NULL, NULL, NULL, 1791401692716, 1791401722148, NULL, NULL, NULL, '', 'build', '{"id":"big-pickle","providerID":"opencode"}', 0.0, 23193, 83, 38, 22912, 0, NULL);
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_117dc8e6b001UTfLmczmAg5w3K', 'ses_ee82371d3ffec3lvOngDfAeHEq', 1791401692779, 1791401722421, '{"role":"user","time":{"created":1791401692779},"agent":"build","model":{"providerID":"opencode","modelID":"big-pickle"},"summary":{"diffs":[]}}');
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_117dc8ecf0014nRNcOT477DgE6', 'ses_ee82371d3ffec3lvOngDfAeHEq', 1791401692879, 1791401713518, '{"parentID":"msg_117dc8e6b001UTfLmczmAg5w3K","role":"assistant","mode":"build","agent":"build","path":{"cwd":"{{CWD}}","root":"{{CWD}}"},"cost":0,"tokens":{"total":23077,"input":22975,"output":75,"reasoning":27,"cache":{"write":0,"read":0}},"modelID":"big-pickle","providerID":"opencode","time":{"created":1791401692879,"completed":1791401713516},"finish":"tool-calls"}');
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_117dcca760013yrmOQQdJy8bKE', 'ses_ee82335e5ffeRnKNOXpYdS0yPZ', 1791401708153, 1791401714347, '{"role":"user","time":{"created":1791401708153},"agent":"general","model":{"providerID":"opencode","modelID":"big-pickle"},"summary":{"diffs":[]}}');
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_117dccb3c001cACMSsfYPP64AW', 'ses_ee82335e5ffeRnKNOXpYdS0yPZ', 1791401708348, 1791401712729, '{"parentID":"msg_117dcca760013yrmOQQdJy8bKE","role":"assistant","mode":"general","agent":"general","path":{"cwd":"{{CWD}}","root":"{{CWD}}"},"cost":0,"tokens":{"total":21065,"input":10814,"output":3,"reasoning":8,"cache":{"write":0,"read":10240}},"modelID":"big-pickle","providerID":"opencode","time":{"created":1791401708348,"completed":1791401712726},"finish":"stop"}');
INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES ('msg_117dcdf76001TQ6HrI6LA18ADD', 'ses_ee82371d3ffec3lvOngDfAeHEq', 1791401713526, 1791401722133, '{"parentID":"msg_117dc8e6b001UTfLmczmAg5w3K","role":"assistant","mode":"build","agent":"build","path":{"cwd":"{{CWD}}","root":"{{CWD}}"},"cost":0,"tokens":{"total":23149,"input":218,"output":8,"reasoning":11,"cache":{"write":0,"read":22912}},"modelID":"big-pickle","providerID":"opencode","time":{"created":1791401713526,"completed":1791401722131},"finish":"stop"}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117dc8e73001xLpHJ2bgrQjvnh', 'msg_117dc8e6b001UTfLmczmAg5w3K', 'ses_ee82371d3ffec3lvOngDfAeHEq', 1791401692804, 1791401692810, '{"type":"text","text":"Use the task tool to start one general subagent whose only job is to reply with the word ok. Then tell me what it said."}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117dcc61f001LLhAh8ONYgjYN8', 'msg_117dc8ecf0014nRNcOT477DgE6', 'ses_ee82371d3ffec3lvOngDfAeHEq', 1791401707040, 1791401707043, '{"snapshot":"31418df53795275a494630ee06a6ad6abbf0989e","type":"step-start"}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117dcc62a00181ZEH6YMzzl4HL', 'msg_117dc8ecf0014nRNcOT477DgE6', 'ses_ee82371d3ffec3lvOngDfAeHEq', 1791401707051, 1791401707345, '{"type":"reasoning","text":"The user wants me to start a general subagent whose only job is to reply with \"ok\", then report what it said.","time":{"start":1791401707050,"end":1791401707342}}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117dcc757001Pn55kk4I7y5YV3', 'msg_117dc8ecf0014nRNcOT477DgE6', 'ses_ee82371d3ffec3lvOngDfAeHEq', 1791401707351, 1791401712751, '{"type":"tool","tool":"task","callID":"call_1af73b2b780c42729f8f0dd3","state":{"status":"completed","input":{"description":"Reply with ok","prompt":"Your only job is to reply with the word ok. Do not write anything else, do not use any tools, do not add explanation or punctuation beyond what is asked. Reply with exactly: ok","subagent_type":"general"},"output":"<task id=\"ses_ee82335e5ffeRnKNOXpYdS0yPZ\" state=\"completed\">\n<task_result>\nok\n</task_result>\n</task>","metadata":{"parentSessionId":"ses_ee82371d3ffec3lvOngDfAeHEq","sessionId":"ses_ee82335e5ffeRnKNOXpYdS0yPZ","model":{"modelID":"big-pickle","providerID":"opencode"},"truncated":false},"title":"Reply with ok","time":{"start":1791401708103,"end":1791401712749}}}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117dcddee001cH9vzQSKMXCsCQ', 'msg_117dc8ecf0014nRNcOT477DgE6', 'ses_ee82371d3ffec3lvOngDfAeHEq', 1791401713134, 1791401713137, '{"reason":"tool-calls","snapshot":"31418df53795275a494630ee06a6ad6abbf0989e","type":"step-finish","tokens":{"total":23077,"input":22975,"output":75,"reasoning":27,"cache":{"write":0,"read":0}},"cost":0}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117dccaae001ndP8jvObG3mClq', 'msg_117dcca760013yrmOQQdJy8bKE', 'ses_ee82335e5ffeRnKNOXpYdS0yPZ', 1791401708233, 1791401708237, '{"type":"text","text":"Your only job is to reply with the word ok. Do not write anything else, do not use any tools, do not add explanation or punctuation beyond what is asked. Reply with exactly: ok"}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117dcd822001LR0xOIvU7DsyKQ', 'msg_117dccb3c001cACMSsfYPP64AW', 'ses_ee82335e5ffeRnKNOXpYdS0yPZ', 1791401711650, 1791401711653, '{"snapshot":"31418df53795275a494630ee06a6ad6abbf0989e","type":"step-start"}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117dcd88c001fS7PJlRNkJTEEU', 'msg_117dccb3c001cACMSsfYPP64AW', 'ses_ee82335e5ffeRnKNOXpYdS0yPZ', 1791401711756, 1791401711862, '{"type":"reasoning","text":"The user wants exactly \"ok\".","time":{"start":1791401711756,"end":1791401711860}}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117dcd8f9001MScB58tuyIhmHY', 'msg_117dccb3c001cACMSsfYPP64AW', 'ses_ee82335e5ffeRnKNOXpYdS0yPZ', 1791401711865, 1791401711887, '{"type":"text","text":"ok","time":{"start":1791401711865,"end":1791401711885}}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117dcdad4001HbUZQR67zc8u6K', 'msg_117dccb3c001cACMSsfYPP64AW', 'ses_ee82335e5ffeRnKNOXpYdS0yPZ', 1791401712340, 1791401712343, '{"reason":"stop","snapshot":"31418df53795275a494630ee06a6ad6abbf0989e","type":"step-finish","tokens":{"total":21065,"input":10814,"output":3,"reasoning":8,"cache":{"write":0,"read":10240}},"cost":0}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117dcfc79001QcJLC53QiXGxQ5', 'msg_117dcdf76001TQ6HrI6LA18ADD', 'ses_ee82371d3ffec3lvOngDfAeHEq', 1791401720954, 1791401720956, '{"snapshot":"31418df53795275a494630ee06a6ad6abbf0989e","type":"step-start"}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117dcfcd800188NmdJhCmkFCNZ', 'msg_117dcdf76001TQ6HrI6LA18ADD', 'ses_ee82371d3ffec3lvOngDfAeHEq', 1791401721048, 1791401721143, '{"type":"reasoning","text":"The subagent said \"ok\". Report back.","time":{"start":1791401721048,"end":1791401721103}}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117dcfd3b001199V8H4RNcrkkd', 'msg_117dcdf76001TQ6HrI6LA18ADD', 'ses_ee82371d3ffec3lvOngDfAeHEq', 1791401721147, 1791401721293, '{"type":"text","text":"It said: `ok`","time":{"start":1791401721147,"end":1791401721289}}');
INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES ('prt_117dcff9f001poXmqi2X3jsLJm', 'msg_117dcdf76001TQ6HrI6LA18ADD', 'ses_ee82371d3ffec3lvOngDfAeHEq', 1791401721759, 1791401721762, '{"reason":"stop","snapshot":"31418df53795275a494630ee06a6ad6abbf0989e","type":"step-finish","tokens":{"total":23149,"input":218,"output":8,"reasoning":11,"cache":{"write":0,"read":22912}},"cost":0}');
