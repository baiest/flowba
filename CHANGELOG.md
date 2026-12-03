# Changelog

Formato basado en [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/);
versiones según [SemVer](https://semver.org/lang/es/). Las betas se numeran
`X.Y.Z-beta.N`.

## [Unreleased]

## [0.0.1-beta.1] - 2026-12-03

Primera beta pública.

### Añadido
- Ventana de escritorio (Rust + Slint) con barra lateral de proyectos y
  sesiones, timeline global en tiempo real y bandeja de atención.
- Captura mediante los hooks oficiales de Claude Code: inicio y fin de
  sesión, prompts, herramientas (inicio, fin, fallo), permisos,
  notificaciones y fin de turno.
- Historial local en SQLite; se conserva entre reinicios y nunca sale de tu
  equipo.
- Timeline que une inicio y fin de cada herramienta, agrupa lecturas,
  búsquedas y ediciones seguidas, y distingue lo observado de lo que Claude
  declara (planes, TodoWrite).
- Bandeja de atención persistente: permisos, espera de respuesta y bloqueos
  (Claude terminó su turno justo después de un fallo). Clic en un pendiente
  para ver su sesión; insignias por sesión; contador en el título; aviso en
  la barra de tareas o el Dock.
- Botón **Conectar** en la app: registra el hook en `~/.claude/settings.json`
  con copia de seguridad y sin tocar el resto de la configuración;
  **Desconectar** lo quita.
- Instalador para Windows (por usuario, sin admin), zip portable y `.dmg`
  universal para macOS.
