// Run by tmp-clean.test.mjs in a child `node --test` (not matched by the tests glob).
import { test } from "node:test";
import assert from "node:assert/strict";
import { loadCombos } from "../../scripts/lib/combos.mjs";
import { renderedFiles } from "../../scripts/lib/actions.mjs";
import { mkTmp, renderCombo } from "../helpers.mjs";

test("makes temp dirs through the helpers", async () => {
  assert.ok(mkTmp("hull-fixture-"));
  const { dir } = await renderCombo(["base"]);
  assert.ok(dir);
  const rendered = await renderedFiles(loadCombos().combos.slice(0, 1));
  assert.equal(rendered.length, 1);
});
