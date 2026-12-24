import assert from "node:assert/strict";
import { test } from "node:test";
import {
  exactPins,
  findYanked,
  templatePins,
  Transient,
  withRetry,
} from "../../.github/scripts/check-yanked-pins.mjs";

test("exactPins reads only =x.y.z requirements (inline and table form)", () => {
  const toml = [
    'serde = "=1.0.229"',
    'axum = { version = "=0.8.9", default-features = false }',
    'tokio = { version = "1", features = ["rt"] }',
    'x = "^1.2.3"',
    "[dependencies.rand]",
    'version = "=0.9.1"',
    '{% if "sqlite" in pieces %}sqlx = { version = "=0.9.1" }',
  ].join("\n");
  assert.deepEqual(exactPins(toml), [
    ["serde", "1.0.229"],
    ["axum", "0.8.9"],
    ["rand", "0.9.1"],
    ["sqlx", "0.9.1"],
  ]);
});

test("findYanked reports a pin the registry marks yanked, and fails on an unreadable answer", async () => {
  const pins = [
    ["serde", "1.0.229"],
    ["axum", "0.8.9"],
  ];
  const get = async (name, version) => ({
    version: { yanked: name === "serde" && version === "1.0.229" },
  });
  assert.deepEqual(await findYanked(pins, get), ["serde =1.0.229"]);
  await assert.rejects(() => findYanked(pins, async () => ({})), /axum|serde/);
});

test("the templates carry exact pins to check", async () => {
  const pins = await templatePins();
  assert.ok(pins.size > 5, `found ${pins.size}`);
  for (const [name, version] of pins.values())
    assert.match(`${name} ${version}`, /^[\w-]+ \d+\.\d+\.\d+$/);
});

test("withRetry retries a transient failure, gives up after the tries, and passes others through", async () => {
  let calls = 0;
  const flaky = async () => {
    if (++calls < 3) throw new Transient("503");
    return "ok";
  };
  assert.equal(await withRetry(flaky, 3, 1), "ok");
  assert.equal(calls, 3);
  calls = 0;
  await assert.rejects(
    () =>
      withRetry(
        async () => {
          calls++;
          throw new Transient("429");
        },
        3,
        1,
      ),
    /429/,
  );
  assert.equal(calls, 3);
  calls = 0;
  await assert.rejects(
    () =>
      withRetry(
        async () => {
          calls++;
          throw new Error("404");
        },
        3,
        1,
      ),
    /404/,
  );
  assert.equal(calls, 1);
});
