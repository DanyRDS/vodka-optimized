# VODKA Optimized development

## Build and test

PR22 uses the exact VODKA 0.7.6 renderer and HLE source trees. See [clean baseline](clean-baseline-0.7.6.md). The older profiling and optimization guides describe historical builds, not features of PR22. On Windows, use rustup with the checkout's toolchain, Visual Studio Build Tools (C++ x64 and Windows SDK), x64 DXC, Node.js 24 and pnpm 11.21.0. Set `DXC` to the x64 compiler if SDK discovery needs an override. The launcher uses the Microsoft Edge WebView2 Runtime.

```powershell
.\scripts\tests\build-release.ps1
.\scripts\check.ps1
.\scripts\build-release.ps1 -SkipInstaller -IncludeD3D12Runtime
```

The packaging test runs offline with fixtures. The build uses the real publisher downloader and verifies pinned SHA-256 digests and the Microsoft binary signature. The ZIP includes Direct3D 12 Agility SDK and its licenses. The Windows and Linux checks remain separate from the portable build. The Actions build is available for same-repository PRs and manual runs after the workflow is on the default branch.

For performance work, record rendered FPS, frame-time distribution, VRAM usage and visual results on the same scene, driver and graphics settings. Keep Frame Generation off for comparisons. The initial target is Windows 11, i7-13650HX, RTX 4070 Laptop 8 GB, 32 GB DDR5-5600 dual channel and 2560 × 1440 at 100 Hz.

## Install and locate your data

Download the Actions artifact for the desired build and compare the SHA-256 of `vodka-win64.zip` against `SHA256SUMS.txt`. Extract into a dedicated folder. Keep the launcher, engine, shaders and D3D12 files together. The Windows launcher shows the upstream version, Build ID and full commit SHA when supplied by the build script. The artifact also contains `BUILD-INFO.json`.

On Windows, the default is `%LOCALAPPDATA%\app.danyrds.vodka.optimized`. The launcher configuration is `launcher-config.json`. Saves, Settings.ini and crash logs are in `data\7952987A`. Bindings.ini is in `data`. Shader and pipeline caches use `cache`. Launcher logs use `logs` and WebView data uses `webview`. For opt-in portable mode, create `vodka-optimized-portable.txt` beside the executables before launch. The same layout is then created under `vodka-optimized-state`. Previous VODKA marker files and legacy launcher configuration do not select Optimized paths.

The Linux launcher config lives under `${XDG_CONFIG_HOME:-$HOME/.config}/vodka-optimized`. Saves and runner prefixes use the Optimized folder under XDG data, and caches use the Optimized folder under XDG cache. Existing prefixes remain available when explicitly selected.

Use **Settings → Game & Paths** to set custom Windows paths. The launcher warns when selecting custom data, cache or bindings paths that another installation could also use. CLI and Linux wrapper environment variables remain explicit overrides. Choose independent destinations to preserve isolation.

## Copy existing data and roll back

Close the source game and stop the Optimized runner before copying. In the Windows launcher choose **Settings → Game & Paths → Import saves**, browse to the original installation or its data folder and choose the source. Imports go to the default Optimized profile. Existing Optimized saves are backed up as `saves-backup-*` before the verified copy is installed.

In the same settings page, select **Copy Settings.ini**, **Copy Bindings.ini** or **Copy launcher preferences** and choose the original file. Existing INI files need to be backed up and moved aside first. The launcher backs up its existing JSON when copying preferences and preserves the Optimized paths. If custom paths are currently active, select the default paths to use the imported copies.

**Copy compatible cache** is optional. Choose a cache from the same compatible VODKA version, GPU, driver and rendering setup. Import before creating an Optimized cache, or back up and move the Optimized cache aside first. The importer stages a regular-file copy and refuses links. Existing runtime cache checks still apply. If the copied cache causes problems or proves incompatible, move the Optimized copy aside and let it rebuild.

Use a previously verified Actions artifact to roll back the executables. Extract it to its own folder. For data rollback, stop the runner and restore the relevant Optimized backups. Portable builds keep a separate profile per extraction directory unless you explicitly copy it. The built-in updater cannot fetch or install original VODKA releases.

## Optimized Windows updates

Every successful portable Windows build on main (push or a non-diagnostic manual run) publishes its verified ZIP, SHA256SUMS.txt and BUILD-INFO.json as a separate GitHub Release tagged `optimized-<build-id>`. PR builds remain Actions artifacts; no PR or diagnostic package enters the release channel. Publication rechecks the source SHA and archive digest. Existing release tags/assets are not overwritten. Build success is not a guarantee of hardware correctness or of separate CI checks passing.

After manually installing the first updater-enabled ZIP, the Windows launcher checks this repository's stable releases on startup or through Updates → Check for updates. It compares UTC build timestamps rather than upstream semantic versions, so two 0.7.3 builds can update. Installation remains user-confirmed; the runner must be stopped and be the matching Optimized binary beside the launcher. SHA-256, exact release asset URLs and matching executable build stamps are verified before installation. The existing journal restores overwritten files on installation/restart failure. The bundled D3D12 runtime and shader replacements update together. Saves are backed up; data, cache, mods and settings are not replaced. An older published Optimized release can be selected manually. Linux and development builds should continue to use manually verified archives. GitHub HTTPS and repository release permissions are the trust boundary, not an independent code-signing system.
