// Written by Kone Tshivhinda & Claude
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import { TimeLexClient, TimeLexError } from "./client.js";
import type { NarrativeComponents } from "./index.js";
import type { ActivityEvent } from "./types.js";

function serve(handler: Parameters<typeof createServer>[1]) {
  const server = createServer(handler);
  return new Promise<{ url: string; close: () => void }>((resolve) => {
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address() as AddressInfo;
      resolve({ url: `http://127.0.0.1:${port}`, close: () => server.close() });
    });
  });
}

test("health and meta parse gateway responses and send the bearer token", async () => {
  let seenAuth: string | undefined;
  const srv = await serve((req, res) => {
    seenAuth = req.headers.authorization;
    res.setHeader("content-type", "application/json");
    if (req.url === "/health") res.end(JSON.stringify({ status: "ok" }));
    else if (req.url === "/v1/meta")
      res.end(
        JSON.stringify({
          name: "timelex-gateway",
          version: "0.1.0",
          contracts: { activityEvent: "1.0" },
          stage: "pre-alpha",
        }),
      );
    else {
      res.statusCode = 404;
      res.end("{}");
    }
  });
  try {
    const client = new TimeLexClient({ baseUrl: srv.url + "/", apiKey: "tl_test_key" });
    assert.deepEqual(await client.health(), { status: "ok" });
    const meta = await client.meta();
    assert.equal(meta.contracts.activityEvent, "1.0");
    assert.equal(seenAuth, "Bearer tl_test_key");
  } finally {
    srv.close();
  }
});

test("non-2xx responses throw TimeLexError with the status", async () => {
  const srv = await serve((_req, res) => {
    res.statusCode = 503;
    res.end("{}");
  });
  try {
    const client = new TimeLexClient({ baseUrl: srv.url });
    await assert.rejects(client.health(), (e: unknown) => {
      assert.ok(e instanceof TimeLexError);
      assert.equal(e.status, 503);
      return true;
    });
  } finally {
    srv.close();
  }
});

test("golden contract example has the keys the TypeScript type expects", () => {
  const path = fileURLToPath(
    new URL("../../../contracts/examples/activity-event.json", import.meta.url),
  );
  const event = JSON.parse(readFileSync(path, "utf8")) as ActivityEvent;
  for (const key of ["schemaVersion", "id", "tenantId", "source", "kind", "actor", "privacy"]) {
    assert.ok(key in event, `missing ${key}`);
  }
  assert.match(event.schemaVersion, /^1\.\d+$/);
});

test("narrative contract examples match generated SDK schema types", () => {
  const load = <T>(name: string) =>
    JSON.parse(
      readFileSync(fileURLToPath(new URL(`../../../contracts/examples/${name}`, import.meta.url)), "utf8"),
    ) as T;

  const template = load<NarrativeComponents["schemas"]["NarrativeTemplate"]>("narrative-template.v1.0.json");
  assert.equal(template.activityKind, "email_sent");
  assert.equal(template.active, true);

  const style = load<NarrativeComponents["schemas"]["ClientStyle"]>("narrative-client-style.v1.0.json");
  assert.equal(style.tone, "formal");
  assert.equal(style.preferActiveVoice, true);

  const genReq = load<NarrativeComponents["schemas"]["GenerateNarrativeRequest"]>("narrative-generate-request.v1.0.json");
  assert.equal(genReq.activityKind, "email_sent");
  assert.ok(genReq.citedEventIds.length >= 1);

  const genResp = load<NarrativeComponents["schemas"]["Narrative"]>("narrative-generate-response.v1.0.json");
  assert.equal(genResp.guardPassed, true);
  assert.equal(genResp.fallbackUsed, false);

  const checkReq = load<NarrativeComponents["schemas"]["CheckNarrativeRequest"]>("narrative-check-request.v1.0.json");
  assert.ok(checkReq.candidateText.length > 0);

  const checkResp = load<NarrativeComponents["schemas"]["CheckNarrativeResponse"]>("narrative-check-response.v1.0.json");
  assert.equal(checkResp.passed, true);
  assert.deepEqual(checkResp.violations, []);
});
