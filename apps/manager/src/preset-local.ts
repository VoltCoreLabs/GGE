/** Local persisted intent only. This protocol never reports an engine apply or game state. */
export const MAX_PRESET_BYTES = 16 * 1024;
export const MAX_NAME_BYTES = 96;
const MAX_REVISION = 128;
const EFFECTS = ["G01", "G02", "G03", "G04", "G05", "G06", "G07", "G08", "G09", "G10", "G11"] as const;
export { EFFECTS };
export type EffectId = typeof EFFECTS[number];
export type ErrorCode = "invalid" | "unavailable" | "conflict" | "capacity" | "immutable_builtin" | "uncertain" | "superseded";
export type LocalResult<T> = { kind: "ok"; value: T } | { kind: "error"; code: ErrorCode } | { kind: "preview" };
export type LocalOperation =
  | { op: "initialize_catalog" }
  | { op: "select"; profile: string }
  | { op: "create"; name: string }
  | { op: "duplicate" | "rename"; profile: string; name: string }
  | { op: "save"; profile: string; json: string }
  | { op: "import"; json: string }
  | { op: "reset" | "migrate"; profile: string }
  | { op: "reset_effect"; profile: string; effect: EffectId }
  | { op: "rollback"; revision: number };
export type ProfileRow = { id: string; name: string; schemaVersion: 1 | 2; builtin: boolean };
export type GateRow = { id: EffectId; requested: boolean; effective: boolean; availability: "unavailable"; disposition: "off" | "unavailable"; evidence: string; applied: false };
export type LocalSnapshot = {
  schemaVersion: 1; storeId: string; revision: number; mode: "empty" | "legacy" | "catalog";
  persistence: "loaded" | "saved" | "unchanged"; durability: "file_synced_and_visible" | "file_and_directory_synced" | null;
  runtimeLink: "not_connected"; applied: false; activeProfile: string | null; profiles: ProfileRow[];
  currentJson: string | null; originalJson: string | null; gates: GateRow[];
};
export type RecoveryExport = { schemaVersion: 1; revision: number; selectedProfile: string | null; profiles: ProfileRow[]; currentJson: string | null; originalJson: string | null; readOnly: true };
export type LocalRequest = { schemaVersion: 1; storeId: string; expectedRevision: number; operation: LocalOperation };

export const utf8Length = (text: string): number => new TextEncoder().encode(text).length;
function record(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}
function exact(value: Record<string, unknown>, fields: readonly string[]): boolean {
  return Object.keys(value).length === fields.length && fields.every(field => Object.hasOwn(value, field));
}
function revision(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value >= 0 && value <= MAX_REVISION;
}
function id(value: unknown): value is string {
  return typeof value === "string" && /^(builtin:(natural|cinematic|performance)|custom:[0-9a-f]{32})$/.test(value);
}
function schema(value: unknown): value is 1 | 2 { return value === 1 || value === 2; }
function presetJson(value: unknown): value is string {
  if (typeof value !== "string" || utf8Length(value) > MAX_PRESET_BYTES) return false;
  try { const doc: unknown = JSON.parse(value); return record(doc) && schema(doc.schema_version) && typeof doc.preset_name === "string"; }
  catch { return false; }
}
function profile(value: unknown): value is ProfileRow {
  return record(value) && exact(value, ["id", "name", "schemaVersion", "builtin"]) && id(value.id) &&
    typeof value.name === "string" && value.name.length > 0 && utf8Length(value.name) <= MAX_NAME_BYTES &&
    schema(value.schemaVersion) && typeof value.builtin === "boolean" && value.builtin === value.id.startsWith("builtin:");
}
function gate(value: unknown, index: number): value is GateRow {
  return record(value) && exact(value, ["id", "requested", "effective", "availability", "disposition", "evidence", "applied"]) &&
    value.id === EFFECTS[index] && typeof value.requested === "boolean" && typeof value.effective === "boolean" && (!value.effective || value.requested) &&
    value.availability === "unavailable" && value.disposition === (value.effective ? "unavailable" : "off") &&
    typeof value.evidence === "string" && ["no_verified_build", "no_effect_contract", "missing_input"].includes(value.evidence) && value.applied === false;
}
export function parseLocalSnapshot(value: unknown): LocalSnapshot | null {
  if (!record(value) || !exact(value, ["schemaVersion","storeId","revision","mode","persistence","durability","runtimeLink","applied","activeProfile","profiles","currentJson","originalJson","gates"]) ||
    value.schemaVersion !== 1 || typeof value.storeId !== "string" || !/^[0-9a-f]{32}$/.test(value.storeId) || !revision(value.revision) ||
    (value.mode !== "empty" && value.mode !== "legacy" && value.mode !== "catalog") ||
    (value.persistence !== "loaded" && value.persistence !== "saved" && value.persistence !== "unchanged") ||
    (value.durability !== null && value.durability !== "file_synced_and_visible" && value.durability !== "file_and_directory_synced") ||
    (value.persistence === "saved") !== (value.durability !== null) || value.runtimeLink !== "not_connected" || value.applied !== false ||
    !Array.isArray(value.profiles) || value.profiles.length > 35 || !value.profiles.every(profile) ||
    new Set(value.profiles.map(p => p.id)).size !== value.profiles.length || !Array.isArray(value.gates)) return null;
  if (value.mode === "empty") {
    if (value.revision !== 0 || value.activeProfile !== null || value.profiles.length || value.gates.length || value.currentJson !== null || value.originalJson !== null) return null;
  } else {
    if (value.revision === 0 || !presetJson(value.currentJson) || !presetJson(value.originalJson) || value.gates.length !== 11 || !value.gates.every(gate)) return null;
    if (value.mode === "legacy" && (value.activeProfile !== null || value.profiles.length)) return null;
    if (value.mode === "catalog" && (!id(value.activeProfile) || value.profiles.filter(p => p.builtin).length !== 3 || !value.profiles.some(p => p.id === value.activeProfile))) return null;
  }
  // Every exposed field is validated above; unknown fields and a claimed application are refused.
  return value as LocalSnapshot;
}
export function parseRecovery(value: unknown): RecoveryExport | null {
  if (!record(value) || !exact(value, ["schemaVersion","revision","selectedProfile","profiles","currentJson","originalJson","readOnly"]) || value.schemaVersion !== 1 || !revision(value.revision) || value.readOnly !== true ||
    !Array.isArray(value.profiles) || value.profiles.length > 35 || !value.profiles.every(profile) || new Set(value.profiles.map(p => p.id)).size !== value.profiles.length ||
    (value.revision === 0 ? (value.currentJson !== null || value.originalJson !== null || value.selectedProfile !== null || value.profiles.length !== 0) : (!presetJson(value.currentJson) || !presetJson(value.originalJson)))) return null;
  if (value.profiles.length === 0 ? value.selectedProfile !== null : (!id(value.selectedProfile) || value.profiles.filter(p => p.builtin).length !== 3 || !value.profiles.some(p => p.id === value.selectedProfile))) return null;
  return value as RecoveryExport;
}
export function editRequest(snapshot: LocalSnapshot, operation: LocalOperation): LocalRequest {
  return { schemaVersion: 1, storeId: snapshot.storeId, expectedRevision: snapshot.revision, operation };
}
/** Local editor provenance is not automatically retargeted after selection/conflict/reopen. */
export type DraftProvenance = { storeId: string; revision: number; profileId: string };
export function savedDraftProvenance(snapshot: LocalSnapshot): DraftProvenance | null {
  return snapshot.mode === "catalog" && snapshot.activeProfile !== null ? {storeId:snapshot.storeId,revision:snapshot.revision,profileId:snapshot.activeProfile} : null;
}
export function canSaveDraft(snapshot: LocalSnapshot | null, origin: DraftProvenance | null, profileId: string): boolean {
  return snapshot !== null && origin !== null && snapshot.mode === "catalog" &&
    origin.storeId === snapshot.storeId && origin.revision === snapshot.revision &&
    origin.profileId === snapshot.activeProfile && origin.profileId === profileId &&
    snapshot.profiles.some(row => row.id === profileId && !row.builtin);
}
function errorCode(value: unknown): ErrorCode {
  switch (value) {
    case "invalid": case "unavailable": case "conflict": case "capacity": case "immutable_builtin": case "uncertain": case "superseded": return value;
    default: return "uncertain";
  }
}
/** Native requests can time out after persistence; do not retry an uncertain edit. */
export async function callLocal<T>(native: boolean, read: () => Promise<unknown>, parse: (value: unknown) => T | null, timeoutMs = 10000): Promise<LocalResult<T>> {
  if (!native) return { kind: "preview" };
  let timeout: ReturnType<typeof setTimeout> | undefined;
  try {
    const value = await Promise.race([read(), new Promise<never>((_, reject) => { timeout = setTimeout(() => reject(new Error("uncertain")), timeoutMs); })]);
    const parsed = parse(value);
    // Invalid/missing receipt may also occur after a successful durable write.
    return parsed !== null ? { kind: "ok", value: parsed } : { kind: "error", code: "uncertain" };
  } catch (e) {
    return { kind: "error", code: errorCode(e) };
  } finally { clearTimeout(timeout); }
}
