import type { EnhanceJob, EnhanceMode, EnhanceOutcome, ReplyEnhancerHook } from "../types";

export type EnhanceStatus = "idle" | "queued" | "running" | "done" | "failed";

export interface EnhanceSnapshot {
  readonly status: EnhanceStatus;
  readonly text?: string | undefined;
  readonly mode?: EnhanceMode | undefined;
  readonly model?: string | undefined;
  readonly reason?: string | undefined;
}

export interface CachedEnhancement {
  readonly text: string;
  readonly mode: EnhanceMode;
  readonly lang: string;
  readonly model: string;
}

/** Where results are cached and how the model is reached. Injected so tests and the eval script can swap it. */
export interface EnhanceBackend {
  lookup(keys: readonly string[]): Promise<ReadonlyMap<string, CachedEnhancement>>;
  save(key: string, entry: CachedEnhancement): Promise<void>;
  readonly enhancer: ReplyEnhancerHook;
}

export interface EnhanceStoreOptions {
  /** Wait this long after the first request so every reply of a finished turn shares one call. */
  readonly batchDelayMs: number;
  readonly lookupDelayMs: number;
}

const IDLE: EnhanceSnapshot = Object.freeze({ status: "idle" });
const DEFAULT_OPTIONS: EnhanceStoreOptions = { batchDelayMs: 150, lookupDelayMs: 40 };

/**
 * External store for enhanced replies, keyed by cache key. Rows subscribe to
 * their own key (useSyncExternalStore), so a finished rewrite re-renders one
 * row instead of the whole timeline. Model calls run one batch at a time.
 */
export class ReplyEnhanceStore {
  private readonly entries = new Map<string, EnhanceSnapshot>();
  private readonly listeners = new Map<string, Set<() => void>>();
  private readonly liveBatches = new Set<string>();
  private readonly lookedUp = new Set<string>();
  private readonly lookupQueue = new Set<string>();
  private runQueue: EnhanceJob[] = [];
  private lookupTimer: ReturnType<typeof setTimeout> | undefined;
  private runTimer: ReturnType<typeof setTimeout> | undefined;
  private draining = false;

  constructor(
    private readonly backend: EnhanceBackend,
    private readonly options: EnhanceStoreOptions = DEFAULT_OPTIONS
  ) {}

  getSnapshot(key: string | undefined): EnhanceSnapshot {
    return (key && this.entries.get(key)) || IDLE;
  }

  subscribe(key: string | undefined, listener: () => void): () => void {
    if (!key) return () => undefined;
    const set = this.listeners.get(key) ?? new Set();
    set.add(listener);
    this.listeners.set(key, set);
    return () => {
      set.delete(listener);
      if (set.size === 0) this.listeners.delete(key);
    };
  }

  /** Records that a turn (or phase) was seen running in this app session. */
  markLive(batchKey: string): void {
    this.liveBatches.add(batchKey);
  }

  /** Only replies that finished while the app was open are sent automatically; history is never back-filled. */
  wasLive(batchKey: string): boolean {
    return this.liveBatches.has(batchKey);
  }

  /** Shows a cached result if one exists. Never calls the model. */
  lookup(job: EnhanceJob): void {
    if (this.lookedUp.has(job.key) || this.entries.has(job.key)) return;
    this.lookedUp.add(job.key);
    this.lookupQueue.add(job.key);
    this.lookupTimer ??= setTimeout(() => {
      this.lookupTimer = undefined;
      void this.flushLookups();
    }, this.options.lookupDelayMs);
  }

  /** Queues the job for the model (after a cache check). Repeats are no-ops; `retry` re-runs a failure. */
  request(job: EnhanceJob, retry = false): void {
    const { status } = this.getSnapshot(job.key);
    if (status === "queued" || status === "running" || status === "done") return;
    if (status === "failed" && !retry) return;
    this.set(job.key, { status: "queued" });
    this.runQueue.push(job);
    this.runTimer ??= setTimeout(() => {
      this.runTimer = undefined;
      void this.drain();
    }, this.options.batchDelayMs);
  }

  /** Forgets every result held in memory, e.g. after the disk cache was cleared. */
  reset(): void {
    const keys = [...this.entries.keys()];
    this.entries.clear();
    this.lookedUp.clear();
    for (const key of keys) this.notify(key);
  }

  private set(key: string, snapshot: EnhanceSnapshot): void {
    this.entries.set(key, snapshot);
    this.notify(key);
  }

  private notify(key: string): void {
    for (const listener of this.listeners.get(key) ?? []) listener();
  }

  private async flushLookups(): Promise<void> {
    const keys = [...this.lookupQueue];
    this.lookupQueue.clear();
    const hits = await this.backend.lookup(keys).catch(() => new Map<string, CachedEnhancement>());
    for (const [key, entry] of hits) {
      if (this.getSnapshot(key).status === "idle") this.set(key, { status: "done", ...entry });
    }
  }

  private takeBatch(): EnhanceJob[] {
    const first = this.runQueue[0];
    if (!first) return [];
    const batch = this.runQueue.filter((job) => job.batchKey === first.batchKey);
    this.runQueue = this.runQueue.filter((job) => job.batchKey !== first.batchKey);
    return batch.filter((job) => this.getSnapshot(job.key).status === "queued");
  }

  private async drain(): Promise<void> {
    if (this.draining) return;
    this.draining = true;
    try {
      for (let batch = this.takeBatch(); batch.length > 0 || this.runQueue.length > 0; batch = this.takeBatch()) {
        if (batch.length > 0) await this.runBatch(batch);
      }
    } finally {
      this.draining = false;
    }
  }

  private async runBatch(batch: readonly EnhanceJob[]): Promise<void> {
    const cached = await this.backend.lookup(batch.map((job) => job.key)).catch(() => new Map<string, CachedEnhancement>());
    const misses = batch.filter((job) => {
      const hit = cached.get(job.key);
      if (hit) this.set(job.key, { status: "done", ...hit });
      return !hit;
    });
    if (misses.length === 0) return;
    for (const job of misses) this.set(job.key, { status: "running" });
    const outcomes = await this.backend.enhancer
      .run(misses)
      .catch((error: unknown): EnhanceOutcome[] =>
        misses.map((job) => ({ status: "failed", key: job.key, reason: String(error) }))
      );
    for (const outcome of outcomes) this.applyOutcome(outcome, misses);
  }

  private applyOutcome(outcome: EnhanceOutcome, jobs: readonly EnhanceJob[]): void {
    if (outcome.status === "failed") {
      this.set(outcome.key, { status: "failed", reason: outcome.reason });
      return;
    }
    this.set(outcome.key, { status: "done", text: outcome.text, mode: outcome.mode, model: outcome.model });
    const job = jobs.find((candidate) => candidate.key === outcome.key);
    const entry: CachedEnhancement = { text: outcome.text, mode: outcome.mode, lang: job?.target ?? "", model: outcome.model };
    void this.backend.save(outcome.key, entry).catch(() => undefined);
  }
}
