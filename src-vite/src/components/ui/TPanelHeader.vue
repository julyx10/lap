<template>
  <div class="my-2 flex h-8 w-full shrink-0 items-center px-3">
    <div class="flex min-w-0 flex-1 items-center gap-1 p-1 text-sm">
      <slot name="title" />
    </div>
    <div class="flex shrink-0 items-center gap-1">
      <slot name="actions" />
    </div>
  </div>
</template>
