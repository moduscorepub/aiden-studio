# RBC Front-Office Desk Alpha Extension Pack (`rbc-desk-alpha`)

Reference signed Luau Desk Extension Pack conforming to `app/aiden-extensions/types/aiden.d.luau`, `plugin.toml` schema v1, and Tier-1 MDM `trusted_signing_keys` (`rbc-provenance.toml` -> `ed25519:rbc-release-2027-prod`).

## Capabilities
- **`solace-watch` Lens (`host.luau`):** Renders piped Solace / LMD Desk checks as native GPU tables with an interactive 1-second kill-switch badge.
- **`desk-pulse` Block (`host.luau`):** Native live RBC Desk morning pulse block showing entity ring-fence and 07:00 circuit breaker status.
- **Aiden Companion Tool & Command (`window.luau`):** Exports `desk_morning_check(entity)` to Aiden Companion (`⌘⌘`) and registers `plugin.rbc-desk-alpha.morning-digest` in the command palette.
- **Zero External Network:** Runs inside the sandboxed Luau VM with zero public network access and strict per-hook CPU budgets.

## Packaging & Distribution
Publish signed tarballs exclusively to `https://artifactory.rbc.com/artifactory/aiden-release/desk-packs/` and verify with `aiden policy --check-url https://artifactory.rbc.com/artifactory/aiden-release/desk-packs/rbc-desk-alpha-0.1.0.tar.gz`.
