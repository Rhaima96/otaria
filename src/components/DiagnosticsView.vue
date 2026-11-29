<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Gauge, Pause, Play, RefreshCw } from "lucide-vue-next";
import ErrorLine from "@/components/ErrorLine.vue";
import { api, toAppError, type AppError, type Deadlock, type Events, type ScheduledEvent, type SlowLog, type SlowQuery } from "@/lib/api";
import { cn } from "@/lib/utils";

/** Slow query log, latest deadlock, scheduled events. Switches open their statement in the editor. */
const props = defineProps<{ sessionId: string; active?: boolean }>();
const emit = defineEmits<{ editSql: [sql: string] }>();
const { t, locale } = useI18n();

const view = ref<"slow" | "deadlock" | "events">("slow");
const slow = ref<SlowLog | null>(null);
const deadlock = ref<Deadlock | null | undefined>(undefined);
const events = ref<Events | null>(null);
const filter = ref("");
const busy = ref(false);
const error = ref<AppError | null>(null);

async function load() {
  busy.value = true;
  error.value = null;
  try {
    if (view.value === "slow") slow.value = await api.diagSlowLog(props.sessionId);
    else if (view.value === "deadlock") deadlock.value = await api.diagDeadlock(props.sessionId);
    else events.value = await api.diagEvents(props.sessionId);
  } catch (e) {
    error.value = toAppError(e);
  } finally {
    busy.value = false;
  }
}
onMounted(load);
watch(view, load);

const num = (n: number) => n.toLocaleString(locale.value);
const secs = (n: number) => n.toLocaleString(locale.value, { maximumFractionDigits: 3 });
const shown = computed(() => {
  const f = filter.value.trim().toLowerCase();
  return (slow.value?.queries ?? []).filter((q) => !f || q.sql.toLowerCase().includes(f) || q.db.toLowerCase().includes(f));
});
const fromTable = computed(() => !!slow.value && slow.value.output.toUpperCase().includes("TABLE"));

/** The statement in a new editor tab, on its database, ready for Analyze. */
function analyze(q: SlowQuery) {
  const use = q.db ? `USE \`${q.db.replace(/`/g, "``")}\`;\n` : "";
  emit("editSql", `-- ${t("diagnostics.analyzeHeader", { s: secs(q.queryTime) })}\n${use}${q.sql.trim().replace(/;?$/, ";")}\n`);
}

async function eventSql(e: ScheduledEvent | null, action: "enable" | "disable" | "scheduler") {
  try {
    emit("editSql", `${await api.diagEventSql(e?.schema ?? "", e?.name ?? "", action)}\n`);
  } catch (err) {
    error.value = toAppError(err);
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
          v-for="v in ['slow', 'deadlock', 'events'] as const"
          :key="v"
          role="tab"
          :aria-selected="view === v"
          :class="cn(subtab, view === v ? 'border-primary text-foreground' : 'border-transparent text-muted-foreground hover:text-foreground')"
          @click="view = v"
        >
          {{ t(`diagnostics.${v}`) }}
        </button>
      </div>
      <input v-if="view === 'slow' && fromTable" v-model="filter" :placeholder="t('diagnostics.filter')" :aria-label="t('diagnostics.filter')" class="h-6 w-64 self-center rounded-sm border bg-background px-2" />
      <button :class="cn(btn, 'ml-auto self-center')" :disabled="busy" @click="load"><RefreshCw :class="cn('size-3.5', busy && 'animate-spin')" />{{ t("admin.refresh") }}</button>
    </div>

    <ErrorLine v-if="error" :error="error" class="m-3" />

    <!-- Slow queries -->
    <template v-if="view === 'slow' && slow">
      <div class="flex items-center gap-3 border-b px-3 py-1.5 text-muted-foreground">
        <p class="flex-1">
          {{ !slow.enabled ? t("diagnostics.slowOff") : !fromTable ? t("diagnostics.slowFile", { output: slow.output }) : t("diagnostics.slowOn", { s: secs(slow.longQueryTime) }) }}
        </p>
        <button v-if="!slow.enabled || !fromTable" :class="cn(btn, 'border')" @click="emit('editSql', `-- ${t('diagnostics.slowOnHeader')}\n${slow.turnOnSql}`)">{{ t("diagnostics.turnOn") }}</button>
      </div>
      <div v-if="fromTable" class="min-h-0 flex-1 overflow-auto">
        <table class="w-full border-collapse">
          <thead class="sticky top-0 bg-sidebar text-muted-foreground">
            <tr>
              <th :class="right">{{ t("diagnostics.queryTime") }}</th>
              <th :class="right">{{ t("diagnostics.lockTime") }}</th>
              <th :class="right">{{ t("diagnostics.rowsSent") }}</th>
              <th :class="right">{{ t("diagnostics.rowsExamined") }}</th>
              <th :class="cell">{{ t("diagnostics.database") }}</th>
              <th :class="cell">{{ t("diagnostics.statement") }}</th>
              <th :class="cell">{{ t("diagnostics.started") }}</th>
              <th :class="cell"><span class="sr-only">{{ t("diagnostics.actions") }}</span></th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="(q, i) in shown" :key="i">
              <td :class="cn(right, 'font-semibold')">{{ secs(q.queryTime) }}</td>
              <td :class="cn(right, 'text-muted-foreground')">{{ secs(q.lockTime) }}</td>
              <td :class="right">{{ num(q.rowsSent) }}</td>
              <td :class="cn(right, q.rowsExamined > 100 * Math.max(q.rowsSent, 1) && 'text-warning')">{{ num(q.rowsExamined) }}</td>
              <td :class="cn(cell, 'font-mono text-muted-foreground')">{{ q.db }}</td>
              <td :class="cn(cell, 'max-w-[36rem] truncate font-mono')" :title="q.sql">{{ q.sql }}</td>
              <td :class="cn(cell, 'whitespace-nowrap text-muted-foreground')" :title="q.userHost">{{ q.start }}</td>
              <td :class="cell">
                <button :class="btn" :title="t('diagnostics.analyzeHint')" @click="analyze(q)"><Gauge class="size-3.5" />{{ t("diagnostics.analyze") }}</button>
              </td>
            </tr>
            <tr v-if="!busy && !shown.length">
              <td colspan="8" :class="cn(cell, 'text-muted-foreground')">{{ t("diagnostics.noSlow") }}</td>
            </tr>
          </tbody>
        </table>
      </div>
    </template>

    <!-- Latest deadlock -->
    <template v-else-if="view === 'deadlock' && deadlock !== undefined">
      <p class="border-b px-3 py-1.5 text-muted-foreground">{{ t("diagnostics.deadlockHint") }}</p>
      <p v-if="deadlock === null" class="p-3 text-muted-foreground">{{ t("diagnostics.noDeadlock") }}</p>
      <div v-else class="min-h-0 flex-1 space-y-3 overflow-auto p-3">
        <p>{{ t("diagnostics.deadlockAt", { when: deadlock.when }) }}</p>
        <div class="grid gap-3 md:grid-cols-2">
          <section v-for="x in deadlock.transactions" :key="x.number" class="rounded-sm border bg-card p-3">
            <h3 class="flex items-center gap-2 font-semibold">
              {{ t("diagnostics.transaction", { n: x.number }) }}
              <span v-if="x.threadId !== null" class="font-normal text-muted-foreground">{{ t("diagnostics.thread", { id: x.threadId }) }}</span>
              <span v-if="deadlock.rolledBack === x.number" class="ml-auto rounded-sm bg-destructive/15 px-1.5 text-xs text-destructive">{{ t("diagnostics.rolledBack") }}</span>
            </h3>
            <pre class="mt-2 overflow-auto whitespace-pre-wrap rounded-sm bg-background p-2 font-mono text-xs">{{ x.query || "—" }}</pre>
            <dl class="mt-2 grid grid-cols-[8rem_1fr] gap-x-2 gap-y-1 text-xs">
              <template v-if="x.waitingFor">
                <dt class="text-muted-foreground">{{ t("diagnostics.waitingFor") }}</dt>
                <dd class="font-mono">{{ x.waitingFor }}</dd>
              </template>
              <template v-if="x.holds">
                <dt class="text-muted-foreground">{{ t("diagnostics.holds") }}</dt>
                <dd class="font-mono">{{ x.holds }}</dd>
              </template>
              <template v-if="x.blockedBy">
                <dt class="text-muted-foreground">{{ t("diagnostics.blockedBy") }}</dt>
                <dd class="font-mono">{{ x.blockedBy }}</dd>
              </template>
            </dl>
          </section>
        </div>
        <details>
          <summary class="cursor-pointer text-muted-foreground">{{ t("diagnostics.raw") }}</summary>
          <pre class="mt-2 overflow-auto rounded-sm border bg-card p-2 font-mono text-xs">{{ deadlock.raw }}</pre>
        </details>
      </div>
    </template>

    <!-- Events -->
    <template v-else-if="view === 'events' && events">
      <div class="flex items-center gap-3 border-b px-3 py-1.5">
        <p class="flex-1 text-muted-foreground">
          <span :class="events.scheduler === 'ON' ? 'font-semibold text-success' : 'font-semibold text-warning'">{{ t(`diagnostics.scheduler${events.scheduler === "ON" ? "On" : events.scheduler === "DISABLED" ? "Disabled" : "Off"}`) }}</span>
        </p>
        <button v-if="events.scheduler === 'OFF'" :class="cn(btn, 'border')" @click="eventSql(null, 'scheduler')">{{ t("diagnostics.turnOn") }}</button>
      </div>
      <div class="min-h-0 flex-1 overflow-auto">
        <table class="w-full border-collapse">
          <thead class="sticky top-0 bg-sidebar text-muted-foreground">
            <tr>
              <th :class="cell">{{ t("diagnostics.database") }}</th>
              <th :class="cell">{{ t("diagnostics.event") }}</th>
              <th :class="cell">{{ t("diagnostics.status") }}</th>
              <th :class="cell">{{ t("diagnostics.schedule") }}</th>
              <th :class="cell">{{ t("diagnostics.lastRun") }}</th>
              <th :class="cell"><span class="sr-only">{{ t("diagnostics.actions") }}</span></th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="e in events.events" :key="`${e.schema}.${e.name}`">
              <td :class="cn(cell, 'font-mono text-muted-foreground')">{{ e.schema }}</td>
              <td :class="cn(cell, 'font-mono')">{{ e.name }}</td>
              <td :class="cn(cell, e.status === 'ENABLED' ? 'text-success' : 'text-muted-foreground')">{{ t(`diagnostics.eventStatus.${e.status}`, e.status) }}</td>
              <td :class="cn(cell, 'text-muted-foreground')">
                <template v-if="e.every">
                  {{ t("diagnostics.every", { every: e.every }) }}<template v-if="e.starts">, {{ t("diagnostics.from", { at: e.starts }) }}</template><template v-if="e.ends">, {{ t("diagnostics.until", { at: e.ends }) }}</template>
                </template>
                <template v-else-if="e.executeAt">{{ t("diagnostics.once", { at: e.executeAt }) }}</template>
              </td>
              <td :class="cn(cell, 'whitespace-nowrap text-muted-foreground')">{{ e.lastExecuted ?? t("diagnostics.never") }}</td>
              <td :class="cell">
                <button v-if="e.status === 'ENABLED'" :class="btn" @click="eventSql(e, 'disable')"><Pause class="size-3.5" />{{ t("diagnostics.disable") }}</button>
                <button v-else :class="btn" @click="eventSql(e, 'enable')"><Play class="size-3.5" />{{ t("diagnostics.enable") }}</button>
              </td>
            </tr>
            <tr v-if="!busy && !events.events.length">
              <td colspan="6" :class="cn(cell, 'text-muted-foreground')">{{ t("diagnostics.noEvents") }}</td>
            </tr>
          </tbody>
        </table>
      </div>
    </template>
  </div>
</template>
