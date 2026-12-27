// SPDX-License-Identifier: Apache-2.0

type Job<Saved> = () => Promise<Saved>;

/**
 * Saves changes one after another while the user keeps changing things. Only the newest change of each kind waits, and
 * the program's answer is shown only when nothing newer is on its way: a slider must not jump back.
 */
export class SaveQueue<Saved> {
  private readonly waiting = new Map<string, Job<Saved>>();
  private running = false;

  constructor(
    private readonly saved: (state: Saved) => void,
    private readonly failed: (error: unknown) => void,
  ) {}

  /** Something is being saved, so what the program says now may be older than what the page shows. */
  get busy() {
    return this.running;
  }

  add(kind: string, job: Job<Saved>) {
    this.waiting.set(kind, job);
    if (!this.running) void this.run();
  }

  private async run() {
    this.running = true;
    let newest: Saved | null = null;
    for (;;) {
      const next = this.waiting.entries().next();
      if (next.done) break;
      const [kind, job] = next.value;
      this.waiting.delete(kind);
      try {
        newest = await job();
      } catch (error) {
        newest = null;
        this.failed(error);
      }
    }
    this.running = false;
    if (newest) this.saved(newest);
  }
}
