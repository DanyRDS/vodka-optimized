# Optimized 0.7.5 sync

- Exact upstream tag: `v0.7.5`, commit `926b76cb0a931daeb6f8bf04cd99907f4ff2f1cf` (includes 0.7.4).
- Optimized base: `b9bc4aa9baa0034f30a131d2f90dff56dcc1153f` (PR #7 merged). Experimental PR #8 is deliberately excluded. No sparse pressure trim or RT prebuild cache from PR #8.
- Keep V3, fork-only updater, private saves/settings/cache paths, RT switch and the three phase-1 policies. Preserve upstream's updated sendprep thresholds and Auto worker selection. Add Japanese translations for Optimized-only fields.
- Upstream states existing VSH5 and PSO caches remain compatible. Keep the cache; manifest refresh is expected. Existing packaged shader fingerprint warnings are a separate issue, not bypassed here.
- For a fair baseline, use DLSS Performance, RT Hardware, FG Off, Frame Warp Off, Rain Fix Off and the same crowd/traffic/texture settings and routes. Record actual worker settings because 0.7.4 changes the default to Auto. Compare 120-second runs with V3.
- Validation: targeted checks and portable Windows build; no claim of successful compilation or runtime performance before results. No main merge until reviewed.
