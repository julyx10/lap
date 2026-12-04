# Frontend test suite

Tests are grouped by delivery area and use real modules through Vitest.

```text
tests/
├── app/            app bootstrap and i18n
├── composables/    shared composables
├── stores/         Pinia stores
├── shared/         pure shared library behavior
├── ui/             design-system primitives
└── features/       feature behavior
    ├── content
    ├── tags
    ├── map
    ├── media
    ├── montage
    ├── file-actions
    ├── metadata-sync
    └── drag-drop
```

## Commands

```bash
pnpm test           # all tests
pnpm test:watch     # watch mode
pnpm test:coverage  # V8 coverage
pnpm lint           # ESLint errors only (warnings available via pnpm lint:report)
pnpm format:check   # Prettier for tests/configs
pnpm typecheck      # vue-tsc
pnpm check          # typecheck + lint + format + tests + build
```

## Rules

- Prefer importing the real module and asserting behavior.
- Use source-text slicing only when a behavior cannot be reached through a module boundary.
- Add a case to the smallest matching feature file; avoid one file per function.
- Mock only IPC/browser boundaries, not the module under test.
- Keep fixtures local to a feature group unless truly shared.

## Coverage

See `tests/COVERAGE.md` for the current baseline. Coverage is tracked as a
trend; component and view tests are added incrementally before a global
threshold is introduced.

## Formatting

`format:check` currently covers the test suite and frontend configs only. The
legacy `src/` tree has pre-existing formatting differences; do not run a
repo-wide rewrite as part of a feature change.
