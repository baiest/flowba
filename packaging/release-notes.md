> **Beta.** Flowba @VERSION@ es una versión de prueba. Funciona solo en tu
> equipo: no envía datos a ningún servidor.

## Instalar

### Windows 10 / 11
1. Descarga `Flowba-@VERSION@-windows-x64-setup.exe` y ábrelo.
2. Si aparece **"Windows protegió su PC"**: *Más información* → *Ejecutar de
   todas formas* (el instalador aún no está firmado).
3. Se instala solo para tu usuario, sin pedir administrador. Abre **Flowba**
   desde el menú Inicio.

¿Sin instalador? Usa `Flowba-@VERSION@-windows-x64-portable.zip`: descomprime
y abre `flowba.exe` (deja `flowba-hook.exe` en la misma carpeta).

### macOS 11 o superior (Apple Silicon e Intel)
1. Descarga `Flowba-@VERSION@-macos-universal.dmg`, ábrelo y arrastra
   **Flowba** a **Aplicaciones**.
2. La app aún no está firmada por Apple, así que la primera vez macOS la
   bloquea. Ábrela una vez, cierra el aviso y ve a **Ajustes del Sistema →
   Privacidad y seguridad → "Abrir igualmente"**.
   Alternativa en Terminal: `xattr -dr com.apple.quarantine /Applications/Flowba.app`

## Conectar con Claude Code
Al abrir Flowba verás el aviso *"Flowba aún no está conectado a Claude
Code"*. Pulsa **Conectar**: Flowba añade sus hooks a
`~/.claude/settings.json`, guarda antes una copia de seguridad
(`settings.json.flowba-bak-…`) y no toca el resto de tu configuración. Las
sesiones de Claude Code que abras **a partir de ahí** aparecerán en el
timeline.

## Desinstalar
- **Windows:** Configuración → Aplicaciones → Flowba → Desinstalar. Quita
  también los hooks de Flowba de `settings.json`.
- **macOS:** en Flowba pulsa **Desconectar** (abajo a la izquierda) y luego
  mueve la app a la Papelera.

El historial queda en `%LOCALAPPDATA%\Flowba` (Windows) o
`~/Library/Application Support/Flowba` (macOS); bórralo si no lo quieres.

## Verificar la descarga
`SHA256SUMS.txt` contiene el SHA-256 de cada archivo.
- Windows: `Get-FileHash <archivo>`
- macOS: `shasum -a 256 <archivo>`

## Cambios
@CHANGES@
