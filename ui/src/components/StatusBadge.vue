<script setup lang="ts">
import { stClass } from '../util'
defineProps<{ code: number }>()
</script>
<template><span class="st-badge" :class="stClass(code)">{{ code || 'ERR' }}</span></template>