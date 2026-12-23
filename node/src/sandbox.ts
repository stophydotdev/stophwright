import { readFileSync } from "node:fs";
import process from "node:process";

/** The parts of a machine that decide whether Chromium's sandbox can start. */
export interface Host {
  platform: NodeJS.Platform;
  uid: number | undefined;
  readSetting: (path: string) => string | undefined;
}

const SANDBOX_FAILURES = [
  "Running as root without --no-sandbox is not supported",
  "No usable sandbox!",
  "The SUID sandbox helper binary was found, but is not configured correctly",
  "The SUID sandbox helper binary is missing",
  "Failed to move to new namespace",
];

const NAMESPACE_BLOCKERS = [
  {
    path: "/proc/sys/kernel/unprivileged_userns_clone",
    value: "0",
    cause: "unprivileged user namespaces are off (kernel.unprivileged_userns_clone = 0)",
  },
  {
    path: "/proc/sys/user/max_user_namespaces",
    value: "0",
    cause: "user namespaces are off (user.max_user_namespaces = 0)",
  },
  {
    path: "/proc/sys/kernel/apparmor_restrict_unprivileged_userns",
    value: "1",
    cause:
      "AppArmor blocks unprivileged user namespaces (kernel.apparmor_restrict_unprivileged_userns = 1)",
  },
];

/** Names what stops Chromium's sandbox on `host`, if anything does. */
export function sandboxBlocker(host: Host = thisHost()): string | undefined {
  if (host.platform !== "linux") return undefined;
  if (host.uid === 0) {
    return "this process runs as root, and Chromium refuses to sandbox a root browser";
  }
  return NAMESPACE_BLOCKERS.find(({ path, value }) => host.readSetting(path) === value)?.cause;
}

/** Turns a sandbox failure into an error that says how to fix it. Returns any other unchanged. */
export function explainLaunchFailure(error: unknown, host: Host = thisHost()): unknown {
  const text = error instanceof Error ? error.message : String(error);
  if (!SANDBOX_FAILURES.some((failure) => text.includes(failure))) return error;
  const blocker = sandboxBlocker(host);
  const cause = blocker === undefined ? "" : `: ${blocker}`;
  return new Error(
    `Chromium could not start its sandbox${cause}. Run as a non-root user with user namespaces ` +
      "enabled, or pass `chromiumSandbox: false` to launch without the sandbox.",
    { cause: error },
  );
}

function thisHost(): Host {
  return { platform: process.platform, uid: process.getuid?.(), readSetting };
}

function readSetting(path: string): string | undefined {
  try {
    return readFileSync(path, "utf8").trim();
  } catch {
    return undefined;
  }
}
