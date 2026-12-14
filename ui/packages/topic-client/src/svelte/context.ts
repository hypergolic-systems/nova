// The page's single TopicClient. Module scope rather than Svelte context so
// boot code (which runs before any component) can hand it an address.

import { TopicClient } from '../core/client';

let instance: TopicClient | undefined;

export function getNovaClient(): TopicClient {
  instance ??= new TopicClient();
  return instance;
}

/** Replace the singleton (tests, fixtures). */
export function setNovaClient(client: TopicClient): void {
  instance = client;
}
