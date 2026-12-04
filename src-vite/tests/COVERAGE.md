# Frontend coverage baseline

Captured after the first Vitest migration:

```text
Statements  5.13%  (1,568 / 30,533)
Branches    4.26%  (1,006 / 23,579)
Functions   5.65%    (357 / 6,316)
Lines       5.13%  (1,361 / 26,518)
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
