## Summary

<!-- Describe what this PR changes and why. Link a related issue if one exists. -->

## Verification

<!-- List the tests, builds, or checks you ran. Include screenshots for UI changes. -->

## Pre-Merge CR Checklist

- [ ] Required CI checks pass (`Rust unit and HTTP integration tests`, `Mobile FFI & Platform Sanity`, `CR Hygiene, Secret Scan & Summary`)
- [ ] No private keys, keystores (`.jks`, `.keystore`, `.p12`), or `.env` files are included
- [ ] Multi-hive tenant isolation and scope checks remain intact
- [ ] User-facing changes stay clean across Desktop, Web UI, Android, or iOS as applicable

## Compatibility

<!-- Note any changes to persisted metadata, wire protocol, or peer versions. Remove if N/A. -->
