<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { EyeOff, RefreshCw, Trash2 } from "lucide-vue-next";
import ErrorLine from "@/components/ErrorLine.vue";
import { api, toAppError, type AppError, type Health, type IndexHealth, type TableSize } from "@/lib/api";
import { cn, formatBytes } from "@/lib/utils";

/** Space used by tables and index health of one database (or all). Changes open in the editor, nothing runs here. */
const props = defineProps<{ sessionId: string; active?: boolean }>();
const emit = defineEmits<{ editSql: [sql: string] }>();
const { t, locale } = useI18n();

const SYSTEM = ["mysql", "information_schema", "performance_schema", "sys"];
const schemas = ref<string[]>([]);
/** "" = every user database. */
const schema = ref("");
const view = ref<"sizes" | "indexes">("sizes");
const sizes = ref<TableSize[]>([]);
const health = ref<Health | null>(null);
const problemsOnly = ref(true);
const busy = ref(false);
const error = ref<AppError | null>(null);

async function load() {
  busy.value = true;
  error.value = null;
  try {
    const s = schema.value || null;
    if (view.value === "sizes") sizes.value = await api.storageSizes(props.sessionId, s);
    else health.value = await api.storageHealth(props.sessionId, s);
  } catch (e) {
    error.value = toAppError(e);
  } finally {
    busy.value = false;
  }
}

onMounted(async () => {
  try {
    schemas.value = (await api.listSchemas(props.sessionId)).filter((s) => !SYSTEM.includes(s));
  } catch (e) {
    error.value = toAppError(e);
  }
  load();
});
watch([schema, view], load);

const bytes = (n: number) => formatBytes(n, locale.value);
const num = (n: number) => n.toLocaleString(locale.value);
const total = computed(() => sizes.value.reduce((a, r) => ({ data: a.data + r.data, index: a.index + r.index, free: a.free + r.free }), { data: 0, index: 0, free: 0 }));
const many = computed(() => !schema.value);

const key = (i: { schema: string; table: string; name: string }) => `${i.schema}.${i.table}.${i.name}`;
const byKey = computed(() => new Map((health.value?.indexes ?? []).map((i) => [key(i), i])));
// ponytail: BTREE/HASH only; whether reads through FULLTEXT, SPATIAL or VECTOR indexes are counted is unverified.
const unused = (i: IndexHealth) => i.rowsRead === 0 && !i.unique && !i.fk && !i.ignored && ["BTREE", "HASH"].includes(i.kind);
const removable = (i: IndexHealth) => !i.unique && !i.fk;

/** Short findings for one index, most important first. */
function findings(i: IndexHealth): { text: string; warn: boolean }[] {
  const out: { text: string; warn: boolean }[] = [];
  if (i.coveredBy) {
    const other = byKey.value.get(key({ ...i, name: i.coveredBy }));
    const same = other && other.columns.join() === i.columns.join();
    out.push({ text: t(same ? "storage.duplicateOf" : "storage.coveredBy", { name: i.coveredBy }), warn: true });
  }
  if (unused(i)) out.push({ text: t("storage.neverUsed"), warn: true });
  if (i.ignored) out.push({ text: t("storage.ignored"), warn: false });
  if (i.fk) out.push({ text: t("storage.fk"), warn: false });
  return out;
}

const shown = computed(() => (health.value?.indexes ?? []).filter((i) => !problemsOnly.value || i.coveredBy || unused(i) || i.ignored));

async function openSql(i: IndexHealth, action: "ignore" | "drop") {
  try {
    const sql = await api.storageIndexSql(props.sessionId, i.schema, i.table, i.name, action);
    emit("editSql", `-- ${t(`storage.${action}Header`)}\n${sql}\n`);
  } catch (e) {
    error.value = toAppError(e);
  }
}

const cell = "border-b px-2 py-1 text-left align-top";
const right = "border-b px-2 py-1 text-right align-top tabular-nums";
const btn = "flex h-6 items-center gap-1 rounded-sm px-2 text-muted-foreground hover:bg-secondary hover:text-foreground";
const subtab = "flex items-center border-b-2 px-2 font-medium";
</script>

<template>
  <div class="flex flex-col">
    <div class="flex h-9 shrink-0 items-stretch gap-2 border-b px-3">
      <div class="flex items-stretch gap-1" role="tablist">
        <button
          v-for="v in ['sizes', 'indexes'] as const"
          :key="v"
          role="tab"
          :aria-selected="view === v"
          :class="cn(subtab, view === v ? 'border-primary text-foreground' : 'border-transparent text-muted-foreground hover:text-foreground')"
          @click="view = v"
        >
          {{ t(`storage.${v}`) }}
        </button>
      </div>
      <label class="flex items-center gap-1.5 text-muted-foreground">
        {{ t("storage.database") }}
        <select v-model="schema" class="h-6 rounded-sm border bg-background px-1 text-foreground">
          <option value="">{{ t("storage.allDatabases") }}</option>
          <option v-for="s in schemas" :key="s" :value="s">{{ s }}</option>
        </select>
      </label>
      <label v-if="view === 'indexes'" class="flex items-center gap-1.5 text-muted-foreground">
        <input v-model="problemsOnly" type="checkbox" class="size-3.5" />{{ t("storage.problemsOnly") }}
      </label>
      <button :class="cn(btn, 'ml-auto self-center')" :disabled="busy" @click="load"><RefreshCw :class="cn('size-3.5', busy && 'animate-spin')" />{{ t("admin.refresh") }}</button>
    </div>

    <ErrorLine v-if="error" :error="error" class="m-3" />

    <!-- Sizes -->
    <template v-if="view === 'sizes'">
      <p class="border-b px-3 py-1.5 text-muted-foreground">{{ t("storage.sizesHint") }}</p>
      <div class="min-h-0 flex-1 overflow-auto">
        <table class="w-full border-collapse">
          <thead class="sticky top-0 bg-sidebar text-muted-foreground">
            <tr>
              <th v-if="many" :class="cell">{{ t("storage.database") }}</th>
              <th :class="cell">{{ t("storage.table") }}</th>
              <th :class="cell">{{ t("storage.engine") }}</th>
              <th :class="right">{{ t("storage.rows") }}</th>
              <th :class="right">{{ t("storage.data") }}</th>
              <th :class="right">{{ t("storage.indexSize") }}</th>
              <th :class="right">{{ t("storage.free") }}</th>
              <th :class="right">{{ t("storage.total") }}</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="r in sizes" :key="`${r.schema}.${r.name}`">
              <td v-if="many" :class="cn(cell, 'font-mono text-muted-foreground')">{{ r.schema }}</td>
              <td :class="cn(cell, 'font-mono')">{{ r.name }}</td>
              <td :class="cn(cell, 'text-muted-foreground')">{{ r.engine }}</td>
              <td :class="right">≈ {{ num(r.rows) }}</td>
              <td :class="right">{{ bytes(r.data) }}</td>
              <td :class="right">{{ bytes(r.index) }}</td>
              <td :class="cn(right, 'text-muted-foreground')">{{ bytes(r.free) }}</td>
              <td :class="cn(right, 'font-semibold')">{{ bytes(r.data + r.index) }}</td>
            </tr>
            <tr v-if="!busy && !sizes.length">
              <td :colspan="many ? 8 : 7" :class="cn(cell, 'text-muted-foreground')">{{ t("storage.noTables") }}</td>
            </tr>
          </tbody>
          <tfoot v-if="sizes.length > 1" class="sticky bottom-0 bg-sidebar font-semibold">
            <tr>
              <td :colspan="many ? 4 : 3" :class="cell">{{ t("storage.tablesTotal", { n: sizes.length }) }}</td>
              <td :class="right">{{ bytes(total.data) }}</td>
              <td :class="right">{{ bytes(total.index) }}</td>
              <td :class="right">{{ bytes(total.free) }}</td>
              <td :class="right">{{ bytes(total.data + total.index) }}</td>
            </tr>
          </tfoot>
        </table>
      </div>
    </template>

    <!-- Index health -->
    <template v-else-if="health">
      <div class="flex items-center gap-3 border-b px-3 py-1.5 text-muted-foreground">
        <p class="flex-1">
          {{ health.userstat === null ? t("storage.readsMysql") : health.userstat ? t("storage.readsOn") : t("storage.readsOff") }}
        </p>
        <button v-if="health.userstat === false" :class="cn(btn, 'border')" @click="emit('editSql', `-- ${t('storage.userstatHeader')}\nSET GLOBAL userstat = ON;\n`)">
          {{ t("storage.turnOn") }}
        </button>
      </div>
      <div class="min-h-0 flex-1 overflow-auto">
        <table class="w-full border-collapse">
          <thead class="sticky top-0 bg-sidebar text-muted-foreground">
            <tr>
              <th v-if="many" :class="cell">{{ t("storage.database") }}</th>
              <th :class="cell">{{ t("storage.table") }}</th>
              <th :class="cell">{{ t("storage.index") }}</th>
              <th :class="cell">{{ t("storage.columns") }}</th>
              <th :class="right">{{ t("storage.reads") }}</th>
              <th :class="cell">{{ t("storage.finding") }}</th>
              <th :class="cell"><span class="sr-only">{{ t("storage.actions") }}</span></th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="i in shown" :key="key(i)">
              <td v-if="many" :class="cn(cell, 'font-mono text-muted-foreground')">{{ i.schema }}</td>
              <td :class="cn(cell, 'font-mono')">{{ i.table }}</td>
              <td :class="cn(cell, 'font-mono')">
                {{ i.name }}
                <span v-if="i.unique" class="ml-1 text-xs text-muted-foreground">{{ i.name === "PRIMARY" ? "" : t("storage.unique") }}</span>
                <span v-if="i.kind !== 'BTREE'" class="ml-1 text-xs text-muted-foreground">{{ i.kind }}</span>
              </td>
              <td :class="cn(cell, 'font-mono text-muted-foreground')">{{ i.columns.join(", ") }}</td>
              <td :class="right">{{ i.rowsRead === null ? "—" : num(i.rowsRead) }}</td>
              <td :class="cell">
                <span v-for="f in findings(i)" :key="f.text" :class="cn('mr-2 whitespace-nowrap', f.warn ? 'text-warning' : 'text-muted-foreground')">{{ f.text }}</span>
              </td>
              <td :class="cn(cell, 'whitespace-nowrap')">
                <div v-if="removable(i)" class="flex justify-end gap-1">
                  <button v-if="health.canIgnore && !i.ignored" :class="btn" :title="t('storage.ignoreHint')" @click="openSql(i, 'ignore')"><EyeOff class="size-3.5" />{{ t("storage.ignore") }}</button>
                  <button :class="btn" :title="t('storage.dropHint')" @click="openSql(i, 'drop')"><Trash2 class="size-3.5" />{{ t("storage.drop") }}</button>
                </div>
              </td>
            </tr>
            <tr v-if="!busy && !shown.length">
              <td :colspan="many ? 7 : 6" :class="cn(cell, 'text-muted-foreground')">{{ problemsOnly ? t("storage.noProblems") : t("storage.noIndexes") }}</td>
            </tr>
          </tbody>
        </table>
      </div>
    </template>
  </div>
</template>
