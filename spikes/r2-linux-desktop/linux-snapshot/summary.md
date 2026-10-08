# R2 collection (Linux), 2026-10-07 22:49

## Machine
- platform: Linux 7.0.0-34-generic x86_64
- os: Ubuntu 24.04.5 LTS
- session: XDG_SESSION_TYPE=wayland XDG_CURRENT_DESKTOP=ubuntu:GNOME
- claude packages (dpkg): claude-desktop 2.26454.2
- claude snaps: none
- claude flatpaks: none
- claude CLI: ~/.nvm/versions/node/v24.14.1/bin/claude 2.1.293 (Claude Code)
- CLAUDE_CONFIG_DIR: unset

## Desktop data dirs
### ~/.config/Claude
```
dir  Cache                                        2161 files (chromium, not read)
dir  Code Cache                                   1713 files (chromium, not read)
file Cookies                                      28672 B
file Cookies-journal                              0 B
dir  Crashpad                                     2 files (chromium, not read)
file DIPS                                         36864 B
file DIPS-wal                                     8272 B
dir  DawnGraphiteCache                            5 files (chromium, not read)
dir  DawnWebGPUCache                              5 files (chromium, not read)
dir  Dictionaries                                 1 files (chromium, not read)
dir  GPUCache                                     5 files (chromium, not read)
dir  IndexedDB                                    7 files (chromium, not read)
file Local State                                  136 B
dir  Local Storage                                11 files (chromium, not read)
file Network Persistent State                     2561 B
file Preferences                                  229 B
dir  Session Storage                              6 files (chromium, not read)
dir  Shared Dictionary                            4 files (chromium, not read)
link SingletonCookie                              (symlink, target not read)
link SingletonLock                                (symlink, target not read)
link SingletonSocket                              (symlink, target not read)
file TransportSecurity                            1691 B
file Trust Tokens                                 36864 B
file Trust Tokens-journal                         0 B
dir  WebStorage                                   3 files (chromium, not read)
file ant-device-registry.json                     91 B
file ant-did                                      48 B
dir  blob_storage                                 0 files (chromium, not read)
file buddy-tokens.json                            64 B
file ca-bundle.pem                                730359 B
file ccd-ids.json                                 47 B
dir  claude-code                                  6 files
dir  claude-code-sessions                         6 files
file claude_desktop_config.json                   3120 B
file config.json                                  6718 B
file cowork-enabled-cli-ops.json                  61 B
file declarative_performance_observer.db          32768 B
file declarative_performance_observer.db-journal  0 B
file extensions-blocklist.json                    551 B
file fcache                                       40580 B
dir  git-shadow                                   10 files
file git-worktrees.json                           519 B
dir  local-agent-mode-sessions                    245 files
dir  logs                                         5 files (chromium, not read)
file os-entry-points.json                         123 B
file plan-usage-history.json                      3121 B
dir  sentry                                       3 files (chromium, not read)
dir  spaces-present                               1 files
file window-state.json                            194 B
```
- claude-code-sessions/ file patterns (depth <= 5):
```
     3  <ACCT>/<ORG>/local_<uuid>.json
     2  <ACCT>/<ORG>/<SESSION>
     1  <ACCT>/<ORG>/scheduled-tasks.json
```
- local-agent-mode-sessions/ file patterns (depth <= 5):
```
     1  <ACCT>/<ORG>/scheduled-tasks.json
     1  <ACCT>/<ORG>/rpm/<name>.json
     1  <ACCT>/<ORG>/rpm/<name>/<name>
     1  skills-plugin/<ORG>/<SESSION>/<name>.json
     1  skills-plugin/<ORG>/<SESSION>/<name>/<name>.json
```

## Desktop records (Mac: <data dir>/claude-code-sessions/<acct>/<org>/local_<uuid>.json)
### Claude/claude-code-sessions: 3 records
- cliSessionId has a transcript in ~/.claude/projects: 3
- has cliSessionId: 3
- isArchived true: 0
- record at depth 2 (folders between claude-code-sessions/ and the file; Mac: 2 = <acct>/<org>): 3
- records: 3
- sessionId == file name: 3
- transcript dir == slug(cwd): 3

## Live files (Mac: ~/.claude/sessions/<pid>.json)
- file name patterns: <pid>.<hex>.key x2, <pid>.json x2
- .key files (contents not read): modes {'0o600': 2}, sizes {140: 2}
- alive, procStart MISMATCH: 2
- entrypoint='claude-desktop': 1
- entrypoint='cli': 1
- files: 2
- has hostSessionId: 1
- hostSessionId matches a desktop record sessionId: 1
- kind='interactive': 2
- pid alive: 2
- status='busy': 1
- status='idle': 1

## Transcripts (Mac: ~/.claude/projects/<slug>/<cliSessionId>.jsonl)
- 22 transcripts; key sets from the 3 newest desktop ones (see keys.txt)
- entry types: {'attachment': 79, 'assistant': 67, 'user': 37, 'last-prompt': 17, 'atis-latch': 15, 'custom-title': 14, 'queue-operation': 10, 'file-history-snapshot': 5, 'system': 5, 'agent-name': 3, 'file-history-delta': 1}

## Processes (Mac owner rule: live pid -> ppid chain -> desktop main; --user-data-dir names the data dir)
- desktop main processes: 1
  - pid 170796: exe /usr/lib/claude-desktop/claude-desktop; --user-data-dir absent
- desktop helper processes by --type: {'zygote': 3, 'gpu-process': 1, 'utility': 6, 'renderer': 2}
- owner chains for live sessions (entrypoint x count: programs from the live pid up to the first desktop main or pid 1):
  - claude-desktop x1: ~/.config/Claude/claude-code/2.1.293/25786da347c3/claude -> /usr/lib/claude-desktop/claude-desktop [MAIN]
  - cli x1: claude -> (other) -> (other) -> (other) -> (other)
- full trees: ps-tree.txt, ps-ef-forest.txt

## claude:// handler
- `xdg-mime query default x-scheme-handler/claude` -> rc=0: com.anthropic.Claude.desktop
- `gio mime x-scheme-handler/claude` -> rc=0: Default application for ?x-scheme-handler/claude?: com.anthropic.Claude.desktop
Registered applications:
	com.anthropic.Claude.desktop
Recommended applications:
	com.anthropic.Claude.desktop
- ~/.local/share/applications/claude-code-url-handler.desktop:
    Name=Claude Code URL Handler
    Exec="~/.nvm/versions/node/v24.14.1/lib/node_modules/@anthropic-ai/claude-code/bin/claude.exe" --handle-uri %u
    NoDisplay=true
    MimeType=x-scheme-handler/claude-cli;
- ~/.local/share/applications/com.anthropic.Claude.desktop:
    Name=Claude
    Exec=claude-desktop %U
    StartupWMClass=com.anthropic.Claude
    MimeType=x-scheme-handler/claude;application/vnd.anthropic.mcpb;application/vnd.anthropic.skill;
    TryExec=claude-desktop
    Name=New Chat
    Exec=claude-desktop "claude://claude.ai/new?surface=chat&source=desktop_action"
    Name=New Claude Code Session
    Exec=claude-desktop "claude://code/new?source=desktop_action"
    Name=Continue Last Claude Code Session
    Exec=claude-desktop "claude://code/continue?session=last&source=desktop_action"
    Name=Sessions Waiting for You
    Exec=claude-desktop "claude://code/needs-input?source=desktop_action"
- /usr/share/applications/com.anthropic.Claude.desktop:
    Name=Claude
    Exec=claude-desktop %U
    StartupWMClass=com.anthropic.Claude
    MimeType=x-scheme-handler/claude;application/vnd.anthropic.mcpb;application/vnd.anthropic.skill;
    Name=New Chat
    Exec=claude-desktop "claude://claude.ai/new?surface=chat&source=desktop_action"
    Name=New Claude Code Session
    Exec=claude-desktop "claude://code/new?source=desktop_action"
- ~/.config/mimeapps.list claude lines: ['x-scheme-handler/claude-cli=claude-code-url-handler.desktop', 'x-scheme-handler/claude=com.anthropic.Claude.desktop']

