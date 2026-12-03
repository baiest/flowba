# Cómo publicar una versión

Las versiones salen de tags `vX.Y.Z` o `vX.Y.Z-beta.N` sobre `main`. El tag
dispara `.github/workflows/release.yml`, que compila, empaqueta y crea un
**borrador** de release. Nada es público hasta que alguien prueba el borrador
y pulsa *Publish release*.

```
main ──●──●──●────────●──▶
             │        │
     v0.0.1-beta.1   v0.0.1-beta.2 …   v0.0.1
```

## Numeración
- `0.0.1-beta.1`, `0.0.1-beta.2`, …: betas de la misma versión. Si las pruebas
  encuentran algo, se corrige y sale la siguiente beta.
- `0.0.1`: cuando una beta pasa todas las pruebas sin cambios.
- Una versión ya publicada nunca se reemplaza ni se re-etiqueta: siempre
  sale una nueva.

## Pasos
1. En una rama, sube la versión en `Cargo.toml` y corre `cargo build` para
   actualizar `Cargo.lock`.
2. En `CHANGELOG.md`, mueve lo de *Unreleased* a una sección
   `## [X.Y.Z-beta.N] - AAAA-MM-DD`. Las notas del release salen de ahí.
3. PR a `main`; espera el CI verde (Windows y macOS).
4. Con `main` actualizado:
   ```
   git tag -a vX.Y.Z-beta.N -m "Flowba X.Y.Z-beta.N"
   git push origin vX.Y.Z-beta.N
   ```
5. Espera el workflow **Release** (≈15 min). Verifica que el tag coincide con
   `Cargo.toml`, corre los tests en Windows y macOS, y deja en el borrador:
   - `Flowba-<v>-windows-x64-setup.exe`
   - `Flowba-<v>-windows-x64-portable.zip`
   - `Flowba-<v>-macos-universal.dmg`
   - `SHA256SUMS.txt`
6. Descarga los archivos del borrador y recorre
   [`docs/e2e-checklist.md`](e2e-checklist.md) en Windows y en macOS.
7. ¿Todo bien? *Edit* → *Publish release*. Las betas quedan marcadas como
   *pre-release*.
   ¿Algo falla? Borra el borrador (el tag puede quedarse), corrige en `main`
   y repite con `-beta.N+1`.

## Íconos
Los íconos de los instaladores se generan desde `assets/flowba-icon.svg`:
`python scripts/make_icons.py` (requiere Pillow) y se versionan en
`assets/icons/`.

## Pendiente para versiones estables
- Firma de código en Windows (evita el aviso de SmartScreen).
- Apple Developer ID + notarización (evita el bloqueo de Gatekeeper).
