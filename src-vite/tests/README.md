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
pnpm typecheck      # vue-tsc
pnpm check          # typecheck + tests + build
```

## Rules

- Prefer importing the real module and asserting behavior.
- Use source-text slicing only when a behavior cannot be reached through a module boundary.
- Add a case to the smallest matching feature file; avoid one file per function.
- Mock only IPC/browser boundaries, not the module under test.
- Keep fixtures local to a feature group unless truly shared.
