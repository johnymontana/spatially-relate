# 0012. Overture access rules for other vehicle classes are counted, not applied

- **Status:** Proposed
- **Date:** 2026-11-21
- **Implemented:** yes. Chosen during implementation; the owner has not ruled on it

## Context

Overture segments carry `access_restrictions`, each optionally scoped by `when.mode`. The
network contract (0004) has three modes: `foot`, `bike` and `car`. Overture also names
`hgv`, `truck`, `bus`, `motorcycle`, `hov` and `emergency`.

A rule scoped only to those classes has to be mapped to something or ignored. Mapping
"denied for hgv" to `car: false` closes streets that cars may use; mapping "allowed for
bus" to `car: true` opens bus lanes to cars.

## Decision

A rule whose `mode` list names only those classes changes nothing. It is counted in the
run's `details.accessRules.otherModes`. Rules for `foot`, `bicycle`, `vehicle`,
`motor_vehicle` and `car` are applied.

## Consequences

- Car, bike and foot routing are not distorted by rules about other vehicles.
- The graph cannot answer a lorry, bus or motorcycle routing question.
- The count tells a user how many such rules an extract held.
- Rules with `when.during` or `when.vehicle` (time-dependent, or by size or weight) are
  likewise counted, as `conditional`, and not applied.

To reject: add modes to the contract (a convention change, so a major version) or store
the raw rules on the arc for a caller to interpret.
