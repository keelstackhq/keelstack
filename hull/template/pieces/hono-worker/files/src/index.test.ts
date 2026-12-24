import { expect, test } from "vite-plus/test";
import { app } from "./index";

test("GET / answers ok", async () => {
  const res = await app.request("/");
  expect(res.status).toBe(200);
  expect(await res.json()).toEqual({ ok: true });
});

test("responses carry secure headers", async () => {
  const res = await app.request("/");
  expect(res.headers.get("x-content-type-options")).toBe("nosniff");
  expect(res.headers.get("x-frame-options")).toBe("SAMEORIGIN");
});
