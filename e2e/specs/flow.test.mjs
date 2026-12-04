// One session of Flowba, start to finish, with a stand-in `claude` that
// answers the same way every time. The tests run in order and share the app.
import { after, afterEach, before, describe, it } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { launch } from "../lib/app.mjs";

const project = process.env.FLOWBA_PROJECT; // a git folder with demo.txt

describe("Flowba", () => {
  let app;
  before(async () => {
    app = await launch();
  });
  // After every step: a picture and the accessibility tree, pass or fail.
  afterEach(async (t) => {
    const label = t.name.replace(/[^a-z0-9]+/gi, "-").slice(0, 40);
    await app?.shot(label).catch(() => {});
    await app?.tree(label).catch(() => {});
  });
  after(async () => {
    await app?.shot("final").catch(() => {});
    await app?.close().catch(() => {});
  });

  it("opens on the welcome screen", async () => {
    await app.waitFor("Nueva sesión");
    await app.shot("welcome");
  });

  it("starts a session with no terminal and answers inside Flowba", async () => {
    await app.newSessionNoProject();
    await app.say("hola");
    await app.waitForPart("Hola desde el Claude falso");
    await app.shot("answered");
  });

  it("asks before editing and shows the change it wants to make", async () => {
    await app.say("editar demo.txt");
    await app.waitFor("Permitir");
    // The diff of the proposal is on the card, before any decision.
    await app.waitFor("TRES");
    await app.shot("permission-with-diff");
  });

  it("applies the edit when allowed", async () => {
    await app.click("Permitir");
    await app.waitForPart("edité demo.txt");
    const text = readFileSync(join(process.env.FLOWBA_WORKDIR, "demo.txt"), "utf8");
    assert.match(text, /TRES/);
    assert.match(text, /CINCO/);
    await app.shot("edited");
  });

  it("shows what changed in the code, green and red, from git", async () => {
    await app.click("Cambios");
    await app.waitFor("Cambios"); // the view's own title
    await app.waitForPart("demo.txt");
    await app.waitFor("TRES");
    await app.shot("changes");
    await app.click("← Volver");
  });
});
