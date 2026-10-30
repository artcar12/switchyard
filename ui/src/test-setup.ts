// Vitest setup: the registry a live answer would bring, the first-party providers' (the dev mock's).
import { beforeEach } from 'vitest';
import { setRegistry } from './registry';
import { MOCK_PROVIDERS, MOCK_WORKTREE_DIRS } from './transport/providers';

const reset = () => setRegistry({ providers: MOCK_PROVIDERS, worktree_dirs: MOCK_WORKTREE_DIRS });
// At load too, for what a describe block works out before its tests run.
reset();
beforeEach(reset);
