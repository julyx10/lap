# Frontend coverage baseline

Captured after the first Vitest migration:

```text
Statements  7.75%  (2,369 / 30,533)
Branches    5.15%  (1,215 / 23,576)
Functions   7.72%    (488 / 6,316)
Lines       7.85%  (2,082 / 26,518)
```

The low total is expected: large SFCs such as `Content.vue`, `Settings.vue`,
`ImageViewer.vue` and the feature dialogs are not mounted yet. The baseline is
tracked to prevent regressions while those flows are added incrementally.

## Policy

- Run `pnpm test:coverage` before merging UI changes.
- Do not lower the baseline for a feature area.
- Do not add a global percentage threshold yet; add per-area thresholds only
  after the corresponding feature tests exist.
- CI uploads `coverage/` as an artifact for trend review.
