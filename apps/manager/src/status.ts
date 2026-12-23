export type NativeStatus = {
  schemaVersion: 1;
  managerVersion: string;
  target: "legacy_d3d11";
  runtimeLink: "not_connected";
};

export type Report =
  | { kind: "checking" }
  | { kind: "native"; status: NativeStatus }
  | { kind: "preview" }
  | { kind: "error" };

export function parseStatus(value: unknown): NativeStatus | null {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return null;
  const r = value as Record<string, unknown>;
  if (r.schemaVersion !== 1 || r.target !== "legacy_d3d11" || r.runtimeLink !== "not_connected" ||
      typeof r.managerVersion !== "string" || !/^\d{1,5}\.\d{1,5}\.\d{1,5}$/.test(r.managerVersion)) return null;
  return { schemaVersion: 1, target: r.target, runtimeLink: r.runtimeLink, managerVersion: r.managerVersion };
}

/** A browser preview never calls native commands; a failed/late bridge cannot become a connection. */
export async function readReport(native: boolean, read: () => Promise<unknown>, timeoutMs = 5000): Promise<Report> {
  if (!native) return { kind: "preview" };
  let timeout: ReturnType<typeof setTimeout> | undefined;
  try {
    const value = await Promise.race([
      read(),
      new Promise<never>((_, reject) => {
        timeout = setTimeout(() => reject(new Error("timeout")), timeoutMs);
      }),
    ]);
    const status = parseStatus(value);
    return status ? { kind: "native", status } : { kind: "error" };
  } catch {
    return { kind: "error" };
  } finally {
    clearTimeout(timeout);
  }
}
