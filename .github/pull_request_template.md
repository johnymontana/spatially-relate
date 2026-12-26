## Change and verification

Describe who is affected, the observable result and the test evidence.
For a documentation-only change, record the rendered pages and links checked.

## Contract and release review

Use the relevant checks and explain any unresolved items.

- [ ] Identify changes to stored properties, identity, direction, units, spatial predicates, routing defaults and retry semantics. Record compatibility with existing stores.
- [ ] Review new dependencies, licences, native or WASM capabilities, filesystem access and external requests. Note offline behavior, bounded resources and sensitive data handling.
- [ ] For a decision covered by the repository rules, add a proposed ADR, link source and tests, and record implementation availability separately. Leave acceptance and rejection to a maintainer.
- [ ] Run `python3 tests/check_adr.py --refresh` after changing notes. Review the index diff and run `python3 tests/check_adr.py`.
- [ ] For shared behavior, compare native, MCP and packed browser results. Run `node --test tests/parity/compare.test.mjs` and the [offline parity suite](https://github.com/johnymontana/spatially-relate/tree/main/tests/parity).
- [ ] For stored changes, test a legacy reader, upgrade, idempotent retry, clean rebuild and rollback. Update the [compatibility guide](https://github.com/johnymontana/spatially-relate/blob/main/examples/site/compatibility.qmd).
- [ ] Before release, pin host and artifact versions together, state the supported contract and publish the deprecation window, migration and rollback steps. Verify the exact candidate archives and installed examples before promotion.
