const assert = require("node:assert/strict");
const { readFileSync, existsSync } = require("node:fs");
const path = require("node:path");
const test = require("node:test");

const file = path.resolve(__dirname, "../../../enhancements/catalog.json");
const catalog = () => JSON.parse(readFileSync(file, "utf8"));
test("two settings surfaces share all 35 upstream keys, 9 groups, 27 bound and 11 separate builtins", () => {
  assert.ok(existsSync(file), "shared enhancement catalog is missing");
  const { groups, items, builtins } = catalog();
  assert.equal(groups.length, 9);
  assert.equal(new Set(items.map(row => row.key)).size, 35);
  assert.equal(items.filter(row => row.builtin).length, 27);
  assert.equal(new Set(builtins.map(row => row.id)).size, 11);
  for (const row of items) {
    assert.ok(row.surfaces.includes("manager") && row.surfaces.includes("codex"));
    assert.equal(typeof row.default, "boolean");
    assert.ok(groups.some(group => group.id === row.group));
  }
  const row = key => items.find(value => value.key === key);
  assert.deepEqual(row("codexAppNativeBrowserRequireIdentification").platforms, ["windows"]);
  assert.equal(row("codexAppNativeFastUnlock").restart, true);
  assert.equal(row("codexAppSessionDeleteSkipConfirm").parent, "session-delete");
  assert.equal(row("codexAppStepwiseDirectSend").parent, "stepwise");
  assert.equal(row("codexAppStandaloneQuotaUnlock").masterGated, false);
  assert.deepEqual(row("codexAppCapacityAutoRetry").codexInputs.map(input => input.id),
    ["capacityAutoRetryIntervalSeconds", "capacityAutoRetryMaxAttempts"]);
});
test("native privileges have read-only status with a concrete reason", () => {
  assert.ok(existsSync(file), "native capability metadata is missing");
  const { items, builtins } = catalog();
  for (const key of ["codexAppNativeBrowserRequireIdentification", "codexAppPluginMarketplaceUnlock",
    "codexAppModelWhitelistUnlock", "codexAppNativeFastUnlock", "codexAppOfflineAutoReview",
    "codexAppStatsigOverrides", "codexAppStandaloneQuotaUnlock"]) {
    const row = items.find(item => item.key === key);
    assert.equal(row.binding, "native");
    assert.ok(row.condition.length > 5);
  }
  assert.equal(builtins.find(row => row.id === "shell-command").binding, "unsupported");
});
