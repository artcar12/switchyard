# R2 collection (macOS), 2026-10-07 16:55

## Machine
- platform: Darwin 25.6.0 x86_64
- Claude.app: 2.26454.0
- claude CLI: ~/.local/bin/claude 2.1.289 (Claude Code)
- CLAUDE_CONFIG_DIR: unset

## Desktop data dirs
### ~/Library/Application Support/Claude
```
dir  Cache                                        >20000 files (chromium, not read)
dir  Code Cache                                   19813 files (chromium, not read)
file Cookies                                      36864 B
file Cookies-journal                              0 B
dir  Crashpad                                     1 files (chromium, not read)
file DIPS                                         36864 B
file DIPS-wal                                     1244272 B
dir  DawnGraphiteCache                            5 files (chromium, not read)
dir  DawnWebGPUCache                              5 files (chromium, not read)
dir  File System                                  13 files (chromium, not read)
dir  GPUCache                                     5 files (chromium, not read)
dir  IndexedDB                                    9 files (chromium, not read)
file Local State                                  57 B
dir  Local Storage                                8 files (chromium, not read)
file Network Persistent State                     12464 B
dir  Partitions                                   59 files (chromium, not read)
file Preferences                                  303 B
dir  Session Storage                              9 files (chromium, not read)
dir  Shared Dictionary                            4 files (chromium, not read)
file SharedStorage                                4096 B
file TransportSecurity                            8872 B
file Trust Tokens                                 36864 B
file Trust Tokens-journal                         0 B
dir  VideoDecodeStats                             3 files (chromium, not read)
dir  WebStorage                                   2 files (chromium, not read)
file ant-device-registry.json                     295 B
file ant-did                                      48 B
dir  blob_storage                                 0 files (chromium, not read)
file buddy-tokens.json                            68 B
file ca-bundle.pem                                188047 B
file ccd-ids.json                                 47 B
dir  claude-code                                  10 files
dir  claude-code-sessions                         199 files
dir  claude-code-vm                               4 files
file claude_desktop_config.json                   9413 B
file config.json                                  10826 B
file cowork-enabled-cli-ops.json                  61 B
file declarative_performance_observer.db          32768 B
file declarative_performance_observer.db-journal  0 B
file design                                       141 B
file extensions-blocklist.json                    551 B
file fcache                                       40487 B
dir  git-shadow                                   153 files
file git-worktrees.json                           25169 B
dir  local-agent-mode-sessions                    475 files
file plan-usage-history.json                      57804 B
dir  preview-last-frames                          0 files
dir  sentry                                       5 files (chromium, not read)
dir  shared_proto_db                              12 files (chromium, not read)
dir  spaces-present                               1 files
file vm-support-probe.json                        83 B
dir  vm_bundles                                   14 files
file window-state.json                            196 B
dir  worktree-dep-seed                            0 files
```
- claude-code-sessions/ file patterns (depth <= 5):
```
   193  <ACCT>/<ORG>/local_<uuid>.json
     2  <ACCT>/<ORG>/scheduled-tasks.json
     2  <ACCT>/<ORG>/<SESSION>
     1  <ACCT>/<ORG>/archived-sessions.idx
     1  <ACCT>/<ORG>/backlog/<name>.json
```
- local-agent-mode-sessions/ file patterns (depth <= 5):
```
     2  <ACCT>/<ORG>/scheduled-tasks.json
     2  <ACCT>/<ORG>/rpm/<name>.json
     2  <ACCT>/<ORG>/rpm/<name>/<name>.md
     2  skills-plugin/<ORG>/<SESSION>/<name>.json
     2  skills-plugin/<ORG>/<SESSION>/<name>/<name>.json
     1  <ACCT>/<ORG>/cowork-clientdata-cache.json
     1  <ACCT>/<ORG>/cowork-gb-cache.json
     1  <ACCT>/<ORG>/cowork-policy-limits-cache.json
     1  <ACCT>/<ORG>/rpm/<name>/<name>.json
     1  <ACCT>/<ORG>/rpm/<name>/<name>
```
### ~/Library/Application Support/Claude-personal
```
dir  Cache                                        13400 files (chromium, not read)
dir  Code Cache                                   11969 files (chromium, not read)
file Cookies                                      32768 B
file Cookies-journal                              0 B
dir  Crashpad                                     1 files (chromium, not read)
file DIPS                                         36864 B
dir  DawnGraphiteCache                            5 files (chromium, not read)
dir  DawnWebGPUCache                              5 files (chromium, not read)
dir  GPUCache                                     5 files (chromium, not read)
dir  IndexedDB                                    8 files (chromium, not read)
file Local State                                  57 B
dir  Local Storage                                9 files (chromium, not read)
file Network Persistent State                     3470 B
dir  Partitions                                   1386 files (chromium, not read)
file Preferences                                  329 B
dir  Session Storage                              9 files (chromium, not read)
dir  Shared Dictionary                            4 files (chromium, not read)
file TransportSecurity                            2523 B
file Trust Tokens                                 36864 B
file Trust Tokens-journal                         0 B
dir  WebStorage                                   3 files (chromium, not read)
file ant-device-registry.json                     148 B
file ant-did                                      48 B
dir  blob_storage                                 0 files (chromium, not read)
file buddy-tokens.json                            65 B
file ca-bundle.pem                                188047 B
file ccd-ids.json                                 47 B
file chrome-import-sites.json                     1136 B
dir  claude-code                                  10 files
dir  claude-code-sessions                         97 files
dir  claude-code-vm                               4 files
file claude_desktop_config.json                   4403 B
file config.json                                  9454 B
file cowork-enabled-cli-ops.json                  61 B
file declarative_performance_observer.db          32768 B
file declarative_performance_observer.db-journal  0 B
file extensions-blocklist.json                    551 B
file fcache                                       40554 B
dir  git-shadow                                   74 files
file git-worktrees.json                           10193 B
dir  local-agent-mode-sessions                    276 files
file plan-usage-history.json                      27698 B
dir  sentry                                       2 files (chromium, not read)
dir  spaces-present                               1 files
file stealth-relaunch                             6049 B
file update-attempt                               77 B
file vm-support-probe.json                        83 B
dir  vm_bundles                                   21 files
file window-state.json                            195 B
dir  worktree-dep-seed                            0 files
```
- claude-code-sessions/ file patterns (depth <= 5):
```
    93  <ACCT>/<ORG>/local_<uuid>.json
     2  <ACCT>/<ORG>/<SESSION>
     1  <ACCT>/<ORG>/scheduled-tasks.json
     1  <ACCT>/<ORG>/archived-sessions.idx
```
- local-agent-mode-sessions/ file patterns (depth <= 5):
```
     4  <ACCT>/<ORG>/local_<uuid>/.claude/<name>.json
     2  <ACCT>/<ORG>/local_<uuid>.json
     2  <ACCT>/<ORG>/local_<uuid>/<name>
     2  <ACCT>/<ORG>/local_<uuid>/<name>.jsonl
     2  <ACCT>/<ORG>/local_<uuid>/.claude/<name>
     1  <ACCT>/<ORG>/scheduled-tasks.json
     1  <ACCT>/<ORG>/local_<uuid>/outputs/<name>.md
     1  <ACCT>/<ORG>/rpm/<name>.json
     1  <ACCT>/<ORG>/rpm/<name>/<name>
     1  skills-plugin/<ORG>/<SESSION>/<name>.json
     1  skills-plugin/<ORG>/<SESSION>/<name>/<name>.json
```

## Desktop records (Mac: <data dir>/claude-code-sessions/<acct>/<org>/local_<uuid>.json)
### Claude/claude-code-sessions: 193 records
- cliSessionId has a transcript in ~/.claude/projects: 192
- has cliSessionId: 192
- isArchived true: 161
- record at depth 2 (folders between claude-code-sessions/ and the file; Mac: 2 = <acct>/<org>): 193
- records: 193
- sessionId == file name: 193
- transcript dir == slug(cwd): 149
### Claude-personal/claude-code-sessions: 93 records
- cliSessionId has a transcript in ~/.claude/projects: 93
- has cliSessionId: 93
- isArchived true: 73
- record at depth 2 (folders between claude-code-sessions/ and the file; Mac: 2 = <acct>/<org>): 93
- records: 93
- sessionId == file name: 93
- transcript dir == slug(cwd): 64
### Claude-personal/local-agent-mode-sessions: 2 records
- cliSessionId has a transcript in ~/.claude/projects: 0
- has cliSessionId: 2
- isArchived true: 0
- record at depth 2 (folders between local-agent-mode-sessions/ and the file; Mac: 2 = <acct>/<org>): 2
- records: 2
- sessionId == file name: 2

## Live files (Mac: ~/.claude/sessions/<pid>.json)
- file name patterns: <pid>.<hex>.key x14, <pid>.json x15
- .key files (contents not read): modes {'0o600': 14}, sizes {108: 14}
- alive, procStart matches ps lstart (2 s): 15
- entrypoint='claude-desktop': 14
- entrypoint='sdk-cli': 1
- files: 15
- has hostSessionId: 14
- hostSessionId matches a desktop record sessionId: 14
- kind='interactive': 15
- pid alive: 15
- status='busy': 1
- status='idle': 13
- status='waiting': 1

## Transcripts (Mac: ~/.claude/projects/<slug>/<cliSessionId>.jsonl)
- 326 transcripts; key sets from the 5 newest desktop ones (see keys.txt)
- entry types: {'attachment': 346, 'assistant': 334, 'user': 230, 'queue-operation': 188, 'custom-title': 104, 'last-prompt': 99, 'agent-name': 99, 'atis-latch': 99, 'system': 40, 'file-history-snapshot': 21, 'file-history-delta': 9, 'pr-link': 1}

## Processes (Mac owner rule: live pid -> ppid chain -> desktop main; --user-data-dir names the data dir)
- desktop main processes: 1
  - pid 48568: exe /Applications/Claude.app/Contents/MacOS/Claude; --user-data-dir ~/Library/Application Support/Claude
- desktop helper processes by --type: {'renderer': 7, 'gpu-process': 1, 'utility': 6}
- owner chains for live sessions (entrypoint x count: programs from the live pid up to the first desktop main or pid 1):
  - claude-desktop x14: ~/Library/Application Support/Claude/claude-code/2.1.289/1a416eb22c68/claude.app/Contents/MacOS/claude -> /Applications/Claude.app/Contents/Helpers/disclaimer -> /Applications/Claude.app/Contents/MacOS/Claude [MAIN]
  - sdk-cli x1: ~/.local/share/claude/versions/2.1.289 -> claude -> (other) -> (other) -> (other) -> (other)
- full trees: ps-tree.txt

## claude:// handler
- macOS: LaunchServices; plain links go to whichever Claude process it picks (HISTORY §6)

