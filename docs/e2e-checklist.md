# Prueba e2e de un release

Recórrela en **Windows** y en **macOS** con los archivos del borrador del
release, en una máquina (o usuario) donde Flowba no esté instalado. Marca cada
punto; si alguno falla, anota versión, sistema y qué pasó.

Ten a mano una terminal con Claude Code y un proyecto de prueba cualquiera.

## 1. Descarga
- [ ] Los checksums coinciden con `SHA256SUMS.txt`
      (`Get-FileHash` en Windows, `shasum -a 256` en macOS).

## 2. Instalación
**Windows**
- [ ] El instalador abre (tras *Más información → Ejecutar de todas formas*).
- [ ] No pide permisos de administrador.
- [ ] Queda **Flowba** en el menú Inicio, con el ícono hex.
- [ ] El zip portable también abre `flowba.exe`.

**macOS**
- [ ] El `.dmg` muestra Flowba y el acceso a Aplicaciones; arrastrar funciona.
- [ ] Tras *Ajustes → Privacidad y seguridad → Abrir igualmente*, la app abre.
- [ ] El ícono hex se ve en el Dock y en Aplicaciones.

## 3. Primer arranque
- [ ] Aparece el aviso *"Flowba aún no está conectado a Claude Code"*.
- [ ] Abajo a la izquierda: *Sin conectar* y `Flowba v<versión>` correcta.
- [ ] Timeline vacío sin errores; el estado dice `en vivo · SQLite`.

## 4. Conectar
- [ ] **Conectar** → el aviso desaparece y abajo dice *Conectado a Claude Code*.
- [ ] `~/.claude/settings.json` tiene hooks de `flowba-hook` para 9 eventos.
- [ ] Tus otros hooks y ajustes siguen igual.
- [ ] Hay un `settings.json.flowba-bak-<número>` idéntico al original (si existía).

## 5. Sesión en vivo
Abre una sesión **nueva** de Claude Code en el proyecto de prueba.
- [ ] La sesión aparece en la barra lateral, bajo el nombre del proyecto, en ~1 s.
- [ ] Al enviar un prompt, la sesión toma su texto como título.
- [ ] Al usar una herramienta, aparece una tarjeta en verde y luego pasa a terminada.
- [ ] Varias lecturas seguidas se agrupan ("Leyó N archivos").
- [ ] *Ver detalle* muestra herramienta, comando, archivos y resultado.
- [ ] Una herramienta MCP se ve como "MCP servidor · herramienta".
- [ ] Los filtros Herramientas / Permisos / Errores funcionan.

## 6. Bandeja de atención
- [ ] Pide algo que requiera permiso: aparece un pendiente **permiso** y el
      título de la ventana dice "Flowba · 1 pendiente".
- [ ] Con Flowba en segundo plano al llegar un pendiente: parpadea en la
      barra de tareas (Windows) o rebota en el Dock (macOS).
- [ ] Al aprobar en la terminal, el pendiente desaparece solo.
- [ ] Pide un comando que falle (p. ej. `exit 1`) y deja que Claude termine:
      aparece un **bloqueo** con el error. Un prompt nuevo lo resuelve.
- [ ] Interrumpir con Esc **no** crea bloqueo y la sesión queda en espera.
- [ ] Clic en un pendiente muestra su sesión en el timeline.
- [ ] La insignia ámbar con el número aparece junto a la sesión.
- [ ] **Marcar atendido** lo quita y no vuelve tras reiniciar Flowba.

## 7. Persistencia y robustez
- [ ] Cierra y abre Flowba: el historial sigue ahí.
- [ ] Con Flowba **cerrado**, usa Claude Code: funciona normal y, al abrir
      Flowba, esos eventos aparecen.
- [ ] Dos sesiones a la vez en proyectos distintos se ven por separado.
- [ ] Ningún aviso ni texto extra de Flowba aparece en la terminal de Claude Code.

## 8. Desconectar y desinstalar
- [ ] **Desconectar** → vuelve el aviso; `settings.json` queda como antes
      (solo se quitaron las entradas de Flowba) y hay copia de seguridad.
- [ ] **Conectar** otra vez funciona.
- [ ] Windows: desinstalar desde *Aplicaciones* quita la app, el acceso
      directo y los hooks de `settings.json`.
- [ ] macOS: Desconectar + mover a la Papelera deja `settings.json` limpio.

## 9. Actualización (desde la segunda beta)
- [ ] Instalar la versión nueva encima de la anterior conserva el historial.
- [ ] Flowba muestra *"El hook instalado es de otra versión"*; **Actualizar**
      lo deja en *Conectado*.
