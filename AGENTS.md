# VODKA Optimized contribution requirements

- Prioritize real rendered FPS without Frame Generation. Track frame times, VRAM use and visual correctness alongside average FPS.
- Support performance claims with measurements from a reproducible benchmark. Record the baseline, build, hardware, driver, game scene, resolution, graphics settings and Frame Generation state. Label hypotheses and projections as such.
- Keep experimental changes reversible. Provide a safe way to return to the established behavior.
- Preserve required GPU barriers, synchronization and correctness checks. Verify rendered output when changing GPU behavior.
- Keep image quality changes explicit and opt-in. Avoid hidden reductions in quality.
- Keep original VODKA and its user data untouched. Use Optimized-owned defaults, copy data for imports and keep the original updater outside the distribution path. Optimized updates must only use this repository's verified release channel.
- Keep proprietary game files, assets, saves, caches and proprietary game SDK files out of the repository and build artifacts.
- Preserve GPL-3.0-or-later and upstream author attribution.
- Minimize upstream merge conflicts. Prefer narrow changes and reuse existing infrastructure.
- For small pull requests, run only relevant targeted checks and the necessary portable build. Full Windows/Linux suites are opt-in via workflow_dispatch (or the full-ci PR label); use them for broad, cross-platform or risky changes. Keep release packaging verification enabled.
