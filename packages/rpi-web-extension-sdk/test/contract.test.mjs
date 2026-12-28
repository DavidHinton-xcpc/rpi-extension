import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const root = new URL("..", import.meta.url);
const pkg = JSON.parse(readFileSync(new URL("package.json", root), "utf8"));
const declarations = readFileSync(new URL(pkg.types, root), "utf8");

test("published package exposes the extension host contract", () => {
  assert.equal(pkg.name, "@rpi/web-extension-sdk");
  assert.equal(pkg.types, "./dist/index.d.ts");
  for (const symbol of [
    "export type ComposerSlotId",
    "export interface SlotRegistration",
    "export interface SettingsSectionRegistration",
    "export interface ToolbarRegistration",
    "export type ExtensionRegister",
    "export interface ExtensionHostBridge",
    "export interface WebExtensionManifest",
    "export interface Window",
  ]) {
    assert.ok(declarations.includes(symbol), `missing ${symbol}`);
  }
});

test("host and SDK agree on apiVersion and composer slots", () => {
  const host = readFileSync(
    new URL("../rpi-web/frontend/src/extensionHost.ts", root),
    "utf8",
  );
  assert.match(host, /apiVersion:\s*1/);
  assert.match(declarations, /apiVersion:\s*1/);
  assert.match(declarations, /"composer-1"[\s\S]*"composer-4"/);
});
