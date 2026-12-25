import { realpath, stat } from "node:fs/promises";
import { createConnection } from "node:net";
import { resolve } from "node:path";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";

type Activity = "working" | "stopped";
type PanelReport = { worktree: string } | { title: string } | { activity: Activity };

async function sendReport(socketPath: string, report: PanelReport, expected: string, signal?: AbortSignal) {
  const payload = JSON.stringify(report);
  if (Buffer.byteLength(payload) > 4096) {
    throw new Error("The bot panel report is too long.");
  }

  await new Promise<void>((complete, fail) => {
    const socket = createConnection({ path: socketPath, signal });
    let reply = "";
    socket.setEncoding("utf8");
    socket.setTimeout(15000, () => socket.destroy(new Error("Marcterm did not reply. Check the sidebar before sending the report again.")));
    socket.once("connect", () => socket.end(payload));
    socket.on("data", (chunk: string) => {
      reply += chunk;
      if (reply.length > 4096) socket.destroy(new Error("Invalid response from Marcterm."));
    });
    socket.once("error", fail);
    socket.once("end", () => {
      if (reply === expected) complete();
      else if (reply === "ok\n" || reply.trim() === "invalid checkout report" || ("title" in report && reply.trim() === "Report an absolute Git worktree path")) {
        fail(new Error("Update the Marcterm host and start a new bot run to use this panel report."));
      } else fail(new Error(reply.trim() || "Marcterm rejected the bot panel report."));
    });
  });
}

async function reportCheckout(socketPath: string, cwd: string, path: string, signal?: AbortSignal) {
  const checkout = await realpath(resolve(cwd, path));
  if (!(await stat(checkout)).isDirectory()) {
    throw new Error("Choose a checkout directory.");
  }
  await sendReport(socketPath, { worktree: checkout }, "moved\n", signal);
  return `Marcterm filed this live panel under ${checkout}. Pi's working directory was not changed.`;
}

async function reportTitle(socketPath: string, title: string, signal?: AbortSignal) {
  const summary = title.trim();
  if (!summary) throw new Error("Enter a short task title.");
  await sendReport(socketPath, { title: summary }, "titled\n", signal);
  return `Marcterm panel title set to ${summary}.`;
}

export default async function (pi: ExtensionAPI) {
  const socketPath = process.env.MARCTERM_CHECKOUT_SOCKET;
  if (!socketPath) return;

  let working = false;
  let activityReports = Promise.resolve();
  const sendActivity = (activity: Activity) => {
    activityReports = activityReports
      .then(() => sendReport(socketPath, { activity }, "activity-set\n"))
      .catch(() => {});
  };
  pi.on("agent_start", () => {
    if (working) return;
    working = true;
    sendActivity("working");
  });
  pi.on("agent_settled", () => {
    if (!working) return;
    working = false;
    sendActivity("stopped");
  });

  const { Type } = await import("typebox").catch(() => import("@sinclair/typebox"));
  pi.registerCommand("marcterm-worktree", {
    description: "Move this Marcterm panel to the checkout you intentionally switched to",
    async handler(args, ctx) {
      try {
        const path = args.trim().replace(/^(["'])(.*)\1$/u, "$2");
        ctx.ui.notify(await reportCheckout(socketPath, ctx.cwd, path || "."), "info");
      } catch (error) {
        ctx.ui.notify(error instanceof Error ? error.message : String(error), "error");
      }
    },
  });
  pi.registerCommand("marcterm-title", {
    description: "Set a short title for this Marcterm panel",
    async handler(args, ctx) {
      try {
        ctx.ui.notify(await reportTitle(socketPath, args), "info");
      } catch (error) {
        ctx.ui.notify(error instanceof Error ? error.message : String(error), "error");
      }
    },
  });
  pi.registerTool({
    name: "marcterm_set_title",
    label: "Set Marcterm title",
    description: "Set a short task summary for this Marcterm panel. Use once the user's task is clear, and again only if the task changes. Use 3 to 7 plain words with no secrets, paths, or bot name. Do not ask for confirmation.",
    promptSnippet: "Set a short task summary title for the current Marcterm panel",
    promptGuidelines: ["Use marcterm_set_title once the user's task is clear. Update it only when the task changes."],
    parameters: Type.Object({ title: Type.String({ description: "Short task title, for example Fix split focus" }) }),
    async execute(_id, args, signal) {
      const message = await reportTitle(socketPath, args.title, signal);
      return { content: [{ type: "text", text: message }], details: {} };
    },
  });
  pi.registerTool({
    name: "marcterm_report_worktree",
    label: "Report Marcterm worktree",
    description: "After the user directs you to work in a different Git checkout, pass its exact root to move this live Marcterm panel there automatically. Do not call for a temporary command cwd or read-only exploration. This does not change Pi's working directory. Do not ask for confirmation.",
    parameters: Type.Object({ path: Type.String({ description: "Path to the checkout you switched to" }) }),
    async execute(_id, args, signal, _update, ctx) {
      const message = await reportCheckout(socketPath, ctx.cwd, args.path, signal);
      return { content: [{ type: "text", text: message }], details: {} };
    },
  });
}
