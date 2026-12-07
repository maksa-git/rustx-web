## Summary

Describe what changed and why.

## Checklist

- [ ] `cargo test --workspace` passes
- [ ] `RUSTFLAGS="-D warnings" cargo check --workspace --bins` passes with 0 warnings
- [ ] No global key combos or touch-mode handlers were added
- [ ] If `catalog.json` changed, `docs/catalog.json` is byte-identical (`cmp -s catalog.json docs/catalog.json`)
- [ ] Shell scripts pass `bash -n install.sh pve-install.sh rustx-update`
