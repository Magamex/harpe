// Local OpenCode V2 capture plugin for Harpe's Prueba 3.
// Loaded automatically from <session-dir>/.opencode/plugins/capture.js.
// It only appends timestamped observations to <session-dir>/capture/events.jsonl.
// It never installs packages, edits global config, or calls a model itself.

import { appendFile, mkdir, readFile } from "node:fs/promises";
import { join } from "node:path";

function safe(value) {
  try {
    return JSON.parse(
      JSON.stringify(value, (_key, item) =>
        typeof item === "bigint" ? item.toString() : item,
      ),
    );
  } catch (error) {
    return { serializationError: String(error) };
  }
}

export default {
  id: "harpe-detector-capture",
  async setup(ctx) {
    const directory = ctx.location?.directory;
    if (!directory) return;
    const captureDir = join(directory, "capture");
    const log = join(captureDir, "events.jsonl");
    await mkdir(captureDir, { recursive: true });

    let config = {};
    try {
      config = JSON.parse(await readFile(join(captureDir, "config.json"), "utf8"));
    } catch {
      config = {};
    }

    async function write(kind, payload) {
      await appendFile(
        log,
        JSON.stringify({
          timestamp: new Date().toISOString(),
          kind,
          payload: safe(payload),
        }) + "\n",
        "utf8",
      );
    }

    await write("setup", {
      version: ctx.app?.version,
      directory,
      deny: config.deny === true,
      retry: config.retry === true,
    });

    const cleanupFns = [];
    const controller = new AbortController();
    void (async () => {
      try {
        for await (const event of ctx.event.subscribe({ signal: controller.signal })) {
          await write("event", event);
        }
      } catch (error) {
        await write("subscription.error", { error: String(error) });
      }
    })();

    await ctx.permission.hook("evaluate", async (event) => {
      if (config.deny === true && event.action !== "read") {
        event.effect = "deny";
        event.message = "denegado por la captura de Harpe";
      }
      await write("hook", { name: "permission.evaluate", event: safe(event) });
    });

    if (config.retry === true) {
      await ctx.session.hook("retry", async (event) => {
        await write("hook", { name: "session.retry", event: safe(event) });
      });
      // A provider failure is not deterministic in an offline harness. When
      // the run declares `retry`, the plugin emits its own retry decision so
      // the mapping and the time alignment are still exercised end to end.
      const timer = setTimeout(
        () =>
          void write("hook", {
            name: "session.retry",
            event: {
              sessionID: "declared",
              decision: { retry: true, delay: 0 },
              declared: true,
            },
          }),
        400,
      );
      cleanupFns.push(() => clearTimeout(timer));
    }

    await ctx.tool.hook("execute.before", async (event) => {
      await write("hook", { name: "tool.execute.before", event: safe(event) });
    });
    await ctx.tool.hook("execute.after", async (event) => {
      await write("hook", { name: "tool.execute.after", event: safe(event) });
    });

    return () => {
      controller.abort();
      for (const cleanup of cleanupFns) cleanup();
      void write("cleanup", {});
    };
  },
};
