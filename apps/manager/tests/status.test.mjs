import { describe, expect, test } from "vitest";
import { parseStatus, readReport } from "../src/status.ts";
const good = { schemaVersion: 1, runtimeLink: "not_connected", target: "legacy_d3d11", managerVersion: "0.1.0" };
describe("read-only manager status", () => {
  test("native command has a closed target and disconnected runtime", async () => {
    expect(await readReport(true, async () => good)).toEqual({ kind: "native", status: good });
  });
  test("browser never invokes a native command", async () => {
    let calls = 0;
    expect(await readReport(false, async () => { calls += 1; return good; })).toEqual({ kind: "preview" });
    expect(calls).toBe(0);
  });
  test("no speculative success for blocked bridge or unsupported runtime", async () => {
    for (const bad of [null, [], 2, {...good, schemaVersion: 2}, {...good,target:"enhanced"}, {...good,runtimeLink:"active"}, {...good,managerVersion:"<html>" }])
      expect(parseStatus(bad)).toBeNull();
    expect(await readReport(true, async () => { throw Error("offline"); })).toEqual({kind:"error"});
    expect(await readReport(true, () => new Promise(() => {}), 8)).toEqual({kind:"error"});
  });
});
