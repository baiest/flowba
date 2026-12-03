<p align="center">
  <img src="assets/icons/flowba-256.png" width="128" alt="Flowba">
</p>

<h1 align="center">Flowba</h1>
<p align="center"><b>One place. Every agent. Full control.</b></p>

Flowba es una app de escritorio local para supervisar varias sesiones de
[Claude Code](https://claude.com/claude-code) desde una sola ventana: qué está
haciendo cada agente, en qué proyecto, y qué necesita de ti.

- **Timeline en tiempo real** de todas tus sesiones: prompts, herramientas,
  archivos tocados, resultados. Agrupa la actividad repetitiva y distingue lo
  **observado** (lo que Claude hizo) de lo **declarado** (sus planes).
- **Bandeja de atención**: permisos, esperas y bloqueos quedan pendientes hasta
  que los atiendes.
- **Local y privado**: lee los hooks oficiales de Claude Code y guarda todo en
  SQLite en tu equipo. Sin servidores, sin cuenta, sin telemetría.

> Estado: **beta** (`0.0.1-beta.1`). Windows 10/11 y macOS 11+.

## Instalar
Descarga la última versión desde
[Releases](https://github.com/baiest/flowba/releases):

| Sistema | Archivo |
|---|---|
| Windows | `Flowba-<versión>-windows-x64-setup.exe` (o el `.zip` portable) |
| macOS (Apple Silicon e Intel) | `Flowba-<versión>-macos-universal.dmg` |

Las betas aún no están firmadas: Windows muestra *"Windows protegió su PC"*
(*Más información → Ejecutar de todas formas*) y macOS pide confirmar en
*Ajustes del Sistema → Privacidad y seguridad → Abrir igualmente*.

Luego abre Flowba y pulsa **Conectar**. Flowba añade sus hooks a
`~/.claude/settings.json` (con copia de seguridad, sin tocar nada más). Las
sesiones de Claude Code que abras desde ese momento aparecen en el timeline.

## Cómo funciona
```
Claude Code ──hook (JSON por stdin)──▶ flowba-hook ──▶ SQLite ◀── Flowba (ventana)
```
- `flowba-hook` es un ejecutable pequeño que Claude Code llama en cada evento.
  Valida el JSON, lo normaliza y lo guarda sin duplicados. Nunca imprime nada
  ni falla, para no interferir con Claude.
- La ventana lee la base de datos cada medio segundo y proyecta el timeline.

Arquitectura por capas (dominio / aplicación / infraestructura / interfaz),
con puertos inyectados (la base de datos es intercambiable) y un bus de
eventos con observadores. Ver `src/`.

## Compilar desde el código
Requisitos: Rust estable; en Windows, Visual Studio Build Tools (C++).

```
cargo test
cargo run --bin flowba
```

Para registrar el hook de tu build local: `cargo run --bin flowba-hook -- install`
(o el botón **Conectar** de la app).

Variables útiles: `FLOWBA_DATA_DIR` (carpeta de datos) y `FLOWBA_DB` (ruta de
la base de datos).

## Publicar versiones
Ver [docs/RELEASING.md](docs/RELEASING.md) y la lista de pruebas
[docs/e2e-checklist.md](docs/e2e-checklist.md).

## Licencia
[MIT](LICENSE)
