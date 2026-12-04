// The writing box of a session run inside Flowba: the mode, model and effort
// pickers, wrapping of long text, and the icon buttons. What reaches Claude
// is read from the stand-in `claude`'s log.
import { after, afterEach, before, describe, it } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, existsSync } from "node:fs";
import { join } from "node:path";
import { launch } from "../lib/app.mjs";

const log = () => {
  const file = join(process.env.FLOWBA_DATA_DIR, "controls.log");
  return existsSync(file) ? readFileSync(file, "utf8").trim().split(/\r?\n/) : [];
};

async function until(check, what, timeout = 10000) {
  const end = Date.now() + timeout;
  while (Date.now() < end) {
    if (check()) return;
    await new Promise((r) => setTimeout(r, 200));
  }
  assert.fail(`never saw: ${what} (log: ${JSON.stringify(log())})`);
}

describe("Composer", () => {
  let app;
  // Opens a picker and chooses one of its values.
  const pick = async (picker, choice) => {
    await app.click(picker);
    await app.click(choice);
  };

  before(async () => {
    app = await launch();
    await app.newSessionNoProject();
    await app.waitFor("Mensaje");
  });
  afterEach(async (t) => {
    const label = "composer-" + t.name.replace(/[^a-z0-9]+/gi, "-").slice(0, 40);
    await app?.shot(label).catch(() => {});
    await app?.tree(label).catch(() => {});
  });
  after(async () => {
    await app?.close().catch(() => {});
  });

  it("starts Claude with a permission mode", async () => {
    await until(
      () => log().some((l) => l.startsWith("launch ") && l.includes("--permission-mode")),
      "launch with --permission-mode",
    );
  });

  it("offers the three pickers", async () => {
    for (const name of ["Modo", "Modelo", "Esfuerzo"]) {
      await app.waitFor(name);
    }
  });

  it("switching the mode reaches Claude", async () => {
    await pick("Modo", "Plan");
    await until(() => log().includes("set_permission_mode plan"), "plan mode");
    await pick("Modo", "Ediciones");
    await until(() => log().includes("set_permission_mode acceptEdits"), "acceptEdits");
    await pick("Modo", "Auto");
    await until(() => log().includes("set_permission_mode auto"), "auto mode");
    await pick("Modo", "Manual");
    await until(() => log().includes("set_permission_mode default"), "default mode");
  });

  it("switching the model reaches Claude", async () => {
    await pick("Modelo", "Opus");
    await until(() => log().includes("set_model opus"), "opus");
    await pick("Modelo", "Fable");
    await until(() => log().includes("set_model fable"), "fable");
    await pick("Modelo", "Opus Plan");
    await until(() => log().includes("set_model opusplan"), "opusplan");
  });

  it("switching the effort reaches Claude", async () => {
    await app.click("Esfuerzo");
    await app.click("Alto");
    await until(() => log().includes("apply_flag_settings high"), "high effort");
    await app.click("Esfuerzo");
    await app.click("Bajo");
    await until(() => log().includes("apply_flag_settings low"), "low effort");
  });

  it("long text wraps instead of widening the window", async () => {
    const before = await app.driver.getWindowRect();
    const box = await app.waitFor("Mensaje");
    const long = "palabra ".repeat(400);
    await app.driver.executeScript("windows: setValue", [box, long]);
    await new Promise((r) => setTimeout(r, 500));
    const after = await app.driver.getWindowRect();
    assert.equal(after.width, before.width, "the window grew with the text");
    await app.driver.executeScript("windows: setValue", [box, ""]);
  });

  it("shows a card per sub-agent while it works and after", async () => {
    await app.say("usa un subagente");
    await app.waitFor("SUBAGENTES (1)");
    await app.waitFor("contar archivos");
    await app.waitFor("Buscando *");
    await app.waitForPart("El subagente contó 2 archivos");
    // Done: the card shows its report instead of its activity.
    await app.waitFor("Hay 2 archivos");
    await app.gone("Buscando *");
  });

  it("shows the branch Claude opens when it starts changing code", async () => {
    await app.say("abre una rama");
    await app.waitForPart("Trabajo en mi propia rama");
    await app.waitFor("Rama worktree-probar-rama");
    await app.waitFor("Eliminar rama");
  });

  it("sends with an icon button, and interrupts with another", async () => {
    await app.say("largo");
    await app.waitFor("Interrumpir");
    await app.click("Interrumpir");
    await app.waitFor("Enviar");
    await app.gone("Interrumpir");
  });

  it("queues what is written during a turn, and sends it now on request", async () => {
    await app.say("largo");
    await app.waitFor("Interrumpir");
    const box = await app.waitFor("Mensaje");
    await app.driver.executeScript("windows: setValue", [box, "y luego esto"]);
    await app.click("Poner en cola");
    await app.waitFor("Quitar de la cola");
    await app.waitFor("y luego esto");
    await app.click("Enviar ya");
    await app.gone("Quitar de la cola");
    await app.waitForPart("Hola desde el Claude falso");
  });
});
