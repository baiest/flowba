// The overview: folders in the sidebar, their sessions as cards side by
// side, one card opens the session, and the inbox lives behind a bell.
import { after, afterEach, before, describe, it } from "node:test";
import { launch } from "../lib/app.mjs";

describe("Overview", () => {
  let app;
  before(async () => {
    app = await launch();
  });
  afterEach(async (t) => {
    const label = "overview-" + t.name.replace(/[^a-z0-9]+/gi, "-").slice(0, 40);
    await app?.shot(label).catch(() => {});
    await app?.tree(label).catch(() => {});
  });
  after(async () => {
    await app?.close().catch(() => {});
  });

  it("starts a session and comes back to the cards", async () => {
    await app.newSessionNoProject();
    await app.say("hola");
    await app.waitForPart("Hola desde el Claude falso");
    await app.click("Volver a las sesiones");
    await app.waitFor("Sesiones");
    await app.waitFor("Actividad");
  });

  it("lists folders, and a folder shows its sessions as cards", async () => {
    await app.click("Carpeta Sin proyecto");
    await app.waitForPart("sesi"); // the "N sesiones" pill
    await app.waitFor("Nueva sesión en esta carpeta");
  });

  it("writing over a folder's cards starts a session there", async () => {
    const box = await app.waitFor("Mensaje");
    await app.driver.executeScript("windows: setValue", [box, "otra tarea"]);
    await app.click("Enviar");
    await app.waitFor("Volver a las sesiones");
    await app.waitForPart("Hola desde el Claude falso");
    await app.click("Volver a las sesiones");
    await app.waitFor("Nueva sesión en esta carpeta");
  });

  it("a card opens its session", async () => {
    // Each card is a button "Abrir sesión <title>".
    const card = await app.driver.$(`//*[contains(@Name,"Abrir sesión")]`);
    await card.waitForExist({ timeout: 20000 });
    await app.driver.executeScript("windows: invoke", [card]);
    await app.waitFor("Volver a las sesiones");
    await app.waitFor("Mensaje");
  });

  it("a card shows the plan of a session Flowba runs", async () => {
    // Headless Claude only keeps a step list when Flowba turns its task
    // tools on; the fake one answers "Sin herramientas de tareas" otherwise.
    await app.newSessionNoProject();
    await app.say("haz varios pasos");
    await app.waitForPart("Plan en marcha");
    await app.click("Volver a las sesiones");
    await app.waitFor("Paso hecho: Crear a.txt");
    await app.waitFor("Paso en curso: Crear b.txt");
  });

  it("the inbox opens from the bell and closes", async () => {
    await app.click("Requiere atención");
    await app.waitFor("Cerrar avisos");
    await app.click("Cerrar avisos");
    await app.gone("Cerrar avisos");
  });
});
