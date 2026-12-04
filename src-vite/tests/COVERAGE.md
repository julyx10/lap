# Frontend coverage baseline

Captured after the first Vitest migration:

```text
Statements  12.99%  (3,967 / 30,533)
Branches     8.33%  (1,966 / 23,576)
Functions   12.52%    (791 / 6,316)
Lines       13.28%  (3,523 / 26,518)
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
