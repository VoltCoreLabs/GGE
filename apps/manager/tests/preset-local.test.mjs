import { describe, expect, test } from "vitest";
import { EFFECTS, MAX_PRESET_BYTES, callLocal, editRequest, parseLocalSnapshot, parseRecovery, utf8Length, savedDraftProvenance, canSaveDraft } from "../src/preset-local.ts";
const json = JSON.stringify({schema_version:2,preset_name:"Natural"});
const profiles = ["natural","cinematic","performance"].map(name => ({id:`builtin:${name}`,name,schemaVersion:2,builtin:true}));
const gates = EFFECTS.map(id => ({id,requested:false,effective:false,availability:"unavailable",disposition:"off",evidence:"no_verified_build",applied:false}));
const good = {schemaVersion:1,storeId:"1234567890abcdef1234567890abcdef",revision:2,mode:"catalog",persistence:"loaded",durability:null,runtimeLink:"not_connected",applied:false,activeProfile:"builtin:natural",profiles,currentJson:json,originalJson:json,gates};

describe("local saved intent, not runtime receipt", () => {
  test("valid persisted snapshot produces an exact expected-revision edit", () => {
    expect(parseLocalSnapshot(good)).toEqual(good);
    expect(editRequest(good,{op:"select",profile:"builtin:cinematic"})).toEqual({schemaVersion:1,storeId:good.storeId,expectedRevision:2,operation:{op:"select",profile:"builtin:cinematic"}});
  });
  test("rejects malformed, fabricated runtime, incoherent local receipt and duplicate profile", () => {
    for (const bad of [null, [], {...good,schemaVersion:2}, {...good,runtimeLink:"active"}, {...good,applied:true}, {...good,extra:"unknown"}, {...good,revision:0}, {...good,storeId:"path"}, {...good,currentJson:"x".repeat(MAX_PRESET_BYTES+1)}, {...good,activeProfile:"custom:x"}, {...good,profiles:[...profiles,profiles[0]]}, {...good,persistence:"saved"}, {...good,gates:gates.slice(1)}, {...good,gates:[{...gates[0],applied:true},...gates.slice(1)]}, {...good,gates:[{...gates[0],effective:true},...gates.slice(1)]}, {...good,gates:[{...gates[0],availability:"verified"},...gates.slice(1)]}]) expect(parseLocalSnapshot(bad)).toBeNull();
    expect(utf8Length("я".repeat(48))).toBe(96);
  });
  test("dirty draft cannot silently transfer between profile or revision after conflict/reopen", () => {
    const a = {id:"custom:1234567890ab4def81234567890abcde",name:"A",schemaVersion:2,builtin:false};
    const b = {id:"custom:1234567890ab4def81234567890abcdf",name:"B",schemaVersion:2,builtin:false};
    const snapA = {...good,profiles:[...profiles,a,b],activeProfile:a.id};
    const originA = savedDraftProvenance(snapA);
    expect(canSaveDraft(snapA,originA,a.id)).toBe(true);
    // Select B writes a new revision; a draft from A cannot be saved into B.
    const snapB = {...snapA,revision:3,activeProfile:b.id};
    expect(canSaveDraft(snapB,originA,b.id)).toBe(false);
    expect(canSaveDraft(snapA,originA,b.id)).toBe(false);
    // Conflict clears receipt; reopening A at a newer revision cannot adopt the old draft.
    const newerA = {...snapA,revision:4};
    expect(canSaveDraft(null,originA,a.id)).toBe(false);
    expect(canSaveDraft(newerA,originA,a.id)).toBe(false);
    expect(canSaveDraft({...snapA,storeId:"0".repeat(32)},originA,a.id)).toBe(false);
    // Only explicit loading of the newly saved data establishes new provenance.
    expect(canSaveDraft(newerA,savedDraftProvenance(newerA),a.id)).toBe(true);
    expect(canSaveDraft(good,savedDraftProvenance(good),good.activeProfile)).toBe(false);
  });
  test("requested effect unavailable is never applied", () => {
    const unavailable = {...good,gates:[{...gates[0],requested:true,effective:true,disposition:"unavailable"},...gates.slice(1)]};
    expect(parseLocalSnapshot(unavailable)).toEqual(unavailable);
    expect(parseLocalSnapshot({...unavailable,gates:[{...unavailable.gates[0],disposition:"off"},...gates.slice(1)]})).toBeNull();
  });
  test("recovery read-only and selected profile are validated", () => {
    const recovered = {schemaVersion:1,revision:2,selectedProfile:"builtin:natural",profiles,currentJson:json,originalJson:json,readOnly:true};
    expect(parseRecovery(recovered)).toEqual(recovered);
    expect(parseRecovery({...recovered,readOnly:false})).toBeNull();
    expect(parseRecovery({...recovered,selectedProfile:"custom:1234567890abcdef1234567890abcdef"})).toBeNull();
  });
  test("preview never invokes; timeout and malformed receipt are uncertain, no retry", async () => {
    let count = 0;
    expect(await callLocal(false, async () => { count++; return good; }, parseLocalSnapshot)).toEqual({kind:"preview"});
    expect(count).toBe(0);
    expect(await callLocal(true, async () => { throw "conflict"; }, parseLocalSnapshot)).toEqual({kind:"error",code:"conflict"});
    expect(await callLocal(true, async () => { count++; return null; }, parseLocalSnapshot)).toEqual({kind:"error",code:"uncertain"});
    expect(await callLocal(true, () => { count++; return new Promise(() => {}); }, parseLocalSnapshot, 5)).toEqual({kind:"error",code:"uncertain"});
    expect(count).toBe(2);
  });
});
