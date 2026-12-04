// Helpers to drive the real Flowba like a person would: find things by the
// name a screen reader would read, click them, type, read the screen.
import { remote } from "webdriverio";
import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

export const OUT = new URL("../out/", import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, "$1");
mkdirSync(OUT, { recursive: true });

export async function launch() {
  const app = process.env.FLOWBA_EXE;
  if (!app) throw new Error("FLOWBA_EXE must point to flowba.exe");
  const driver = await remote({
    hostname: "127.0.0.1",
    port: 4723,
    logLevel: "error",
    capabilities: {
      platformName: "Windows",
      "appium:automationName": "NovaWindows",
      "appium:app": app,
    },
  });
  // winit also creates a hidden helper window; work in the one titled Flowba.
  for (const handle of await driver.getWindowHandles()) {
    await driver.switchToWindow(handle);
    if ((await driver.getTitle()).startsWith("Flowba")) break;
  }
  const flowba = new Flowba(driver);
  flowba.place();
  return flowba;
}

export class Flowba {
  constructor(driver) {
    this.driver = driver;
    this.shots = 0;
  }

  /** Anything on screen whose accessible name is exactly `name`. */
  byName(name) {
    return this.driver.$(`//*[@Name="${name}"]`);
  }

  /** Anything whose accessible name contains `part`. */
  byPart(part) {
    return this.driver.$(`//*[contains(@Name,"${part}")]`);
  }

  async waitFor(name, timeout = 20000) {
    const el = this.byName(name);
    await el.waitForExist({ timeout, timeoutMsg: `"${name}" never appeared` });
    return el;
  }

  async waitForPart(part, timeout = 20000) {
    const el = this.byPart(part);
    await el.waitForExist({ timeout, timeoutMsg: `nothing containing "${part}" appeared` });
    return el;
  }

  async gone(name, timeout = 10000) {
    await this.byName(name).waitForExist({ timeout, reverse: true, timeoutMsg: `"${name}" is still there` });
  }

  /**
   * Presses a control through UI Automation's InvokePattern: no mouse, no focus.
   * Deliberately no fallback to a real click, so a control that cannot be
   * invoked fails loudly instead of quietly using the person's mouse.
   */
  async click(name) {
    // Plain text with the same name (a folder in the sidebar called like a
    // menu item) cannot be invoked: look past it.
    // (NovaWindows has no `!=` in XPath: filter here by control type.)
    const end = Date.now() + 20000;
    for (;;) {
      for (const el of await this.driver.$$(`//*[@Name="${name}"]`)) {
        const type = await el.getTagName().catch(() => "");
        if (!/text$/i.test(type)) {
          await this.driver.executeScript("windows: invoke", [el]);
          return;
        }
      }
      if (Date.now() > end) throw new Error(`no control "${name}" appeared`);
      await new Promise((r) => setTimeout(r, 200));
    }
  }

  /** A new session in the "Sin proyecto" folder, from the sidebar's menu. */
  async newSessionNoProject() {
    await this.click("Nueva sesión");
    await this.click("Sin proyecto");
  }

  /** Puts text in the message box (ValuePattern) and sends it. */
  async say(text) {
    const box = await this.waitFor("Mensaje");
    await this.driver.executeScript("windows: setValue", [box, text]);
    await this.click("Enviar");
  }

  /**
   * Shows the window at a size that fits the screen, without taking the focus
   * (SW_SHOWNOACTIVATE), so the person's keyboard stays where it was.
   */
  place() {
    const script = `
      Add-Type -TypeDefinition @'
      using System; using System.Runtime.InteropServices;
      public static class W {
        [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
        [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int ht, bool r);
      }
'@
      $p = Get-Process flowba | Where-Object { $_.MainWindowHandle -ne 0 } | Select-Object -First 1
      [W]::ShowWindow($p.MainWindowHandle, 4) | Out-Null
      [W]::MoveWindow($p.MainWindowHandle, 0, 0, 1024, 720, $true) | Out-Null`;
    execFileSync("powershell", ["-NoProfile", "-Command", script]);
  }

  /** Flowba's window as it is drawn, even when other windows cover it (PrintWindow). */
  async shot(label) {
    this.shots += 1;
    const file = join(OUT, `${String(this.shots).padStart(2, "0")}-${label}.png`);
    const script = `
      Add-Type -AssemblyName System.Drawing
      Add-Type -TypeDefinition @'
      using System; using System.Runtime.InteropServices;
      public static class P {
        public struct RECT { public int L, T, R, B; }
        [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
        [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
      }
'@
      $p = Get-Process flowba | Where-Object { $_.MainWindowHandle -ne 0 } | Select-Object -First 1
      $r = New-Object P+RECT
      [P]::GetWindowRect($p.MainWindowHandle, [ref]$r) | Out-Null
      $bmp = New-Object System.Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
      $g = [System.Drawing.Graphics]::FromImage($bmp)
      $dc = $g.GetHdc()
      [P]::PrintWindow($p.MainWindowHandle, $dc, 2) | Out-Null
      $g.ReleaseHdc($dc)
      $bmp.Save('${file}', [System.Drawing.Imaging.ImageFormat]::Png)`;
    execFileSync("powershell", ["-NoProfile", "-Command", script]);
    return file;
  }

  /** What a screen reader sees right now, for working out why a step failed. */
  async tree(label) {
    const file = join(OUT, `${String(this.shots).padStart(2, "0")}-${label}.xml`);
    writeFileSync(file, await this.driver.getPageSource());
    return file;
  }

  async close() {
    await this.driver.deleteSession();
  }
}
