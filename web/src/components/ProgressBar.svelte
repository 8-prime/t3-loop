<script lang="ts">
  let {
    done,
    in_progress = 0,
    blocked = 0,
    total,
    showLabel = true,
  }: { done: number; in_progress?: number; blocked?: number; total: number; showLabel?: boolean } = $props();

  const pct = (n: number) => (total > 0 ? (n / total) * 100 : 0);
</script>

<div class="wrap">
  <div class="bar" title="{done} done · {in_progress} in progress · {blocked} blocked · {total} total">
    <span class="seg done" style:width="{pct(done)}%"></span>
    <span class="seg progress" style:width="{pct(in_progress)}%"></span>
    <span class="seg blocked" style:width="{pct(blocked)}%"></span>
  </div>
  {#if showLabel}
    <span class="label muted small">{done}/{total}</span>
  {/if}
</div>

<style>
  .wrap {
    display: flex;
    align-items: center;
    gap: 0.6rem;
  }
  .bar {
    flex: 1;
    display: flex;
    height: 0.45rem;
    border-radius: 999px;
    overflow: hidden;
    background: var(--surface-2);
    min-width: 4rem;
  }
  .seg {
    height: 100%;
  }
  .done {
    background: var(--green);
  }
  .progress {
    background: var(--blue);
  }
  .blocked {
    background: var(--red);
  }
  .label {
    min-width: 2.5rem;
    text-align: right;
  }
</style>
