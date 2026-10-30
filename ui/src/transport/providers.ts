// The first-party providers as GET /api/live describes them (a copy of the core's golden
// `crates/core/tests/fixtures/api/golden/live.json`): the dev mock serves them, and the tests use
// them as the registry. The UI itself never names a provider.
import type { ProviderInfo } from '../api';

export const MOCK_PROVIDERS: ProviderInfo[] = [
  {
    "id": "claude_code",
    "name": "Claude Code",
    "tag": "CC",
    "color": "#d97757",
    "capabilities": [
      "resume",
      "native_open",
      "archive",
      "instances",
      "accounts",
      "dormant",
      "needs_action",
      "summaries"
    ],
    "app_name": "Claude",
    "ext_labels": [
      [
        "host_session_id",
        "Desktop ID"
      ]
    ],
    "instance_wording": {
      "detail": "Sessions recorded in the Claude data folder “{source}”.",
      "details": [
        [
          "Claude",
          "Sessions recorded in the default Claude data folder, “Claude”."
        ]
      ],
      "hint": "desktop instance {source}",
      "name": "Claude desktop instance “{source}”",
      "rule": "Shown when the sessions the panel counts come from more than one Claude desktop data folder: the first character after “Claude” and any -, _ or space in the folder’s name, upper-cased (“Claude-personal” is P), D for the plain “Claude” folder, and the name’s own first character for a configured folder whose name doesn’t start with “Claude”.",
      "title": "Desktop instance: one character"
    },
    "account_wording": {
      "detail": "The tag is the first two characters of the account id: Claude’s data doesn’t name its accounts.",
      "details": [],
      "hint": "account {source}",
      "name": "Claude account {source}",
      "rule": "Shown when the sessions the panel counts come from more than one Claude desktop account: the first two characters of the account id, as Claude’s data doesn’t name the account. The legend says which instances’ sessions use it.",
      "title": "Account: two letters"
    }
  },
  {
    "id": "opencode",
    "name": "opencode",
    "tag": "OC",
    "color": "#4a90d9",
    "capabilities": [
      "resume",
      "summaries"
    ],
    "app_name": null,
    "ext_labels": [],
    "instance_wording": null,
    "account_wording": null
  },
  {
    "id": "agy",
    "name": "agy",
    "tag": "AGY",
    "color": "#34a853",
    "capabilities": [
      "resume",
      "summaries"
    ],
    "app_name": null,
    "ext_labels": [],
    "instance_wording": null,
    "account_wording": null
  }
];

export const MOCK_WORKTREE_DIRS: string[] = [".claude/worktrees"];
