<script setup lang="ts">
defineProps<{ method: string }>()
</script>
<template><span class="m-badge" :class="'m-' + method.toUpperCase()">{{ method.toUpperCase() }}</span></template>