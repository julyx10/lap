# Frontend coverage baseline

Captured after the first Vitest migration:

```text
Statements  8.12%  (2,481 / 30,533)
Branches    5.47%  (1,291 / 23,576)
Functions   8.24%    (521 / 6,316)
Lines       8.21%  (2,179 / 26,518)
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
